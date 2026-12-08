//! HTTP layer: JSON API under /api and the single-page UI at /.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::SqlitePool;

use crate::db::{self, AiNote};
use crate::gap::{self, GapItem, GapSource};
use crate::llm::{GoalContext, PathContext};
use crate::planner::{AiFeature, AiStatus, Planner};
use crate::profile::{KnownSkill, NewProfile, Profile, ProfileError, ProfileId, ValidProfile};
use crate::progress::{self, Progress, ReplanDiff, Step, StepId};
use crate::skills::Skill;

#[derive(Clone)]
pub struct AppState {
    pub pool: SqlitePool,
    pub planner: Planner,
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/api/skills", get(list_skills))
        .route("/api/profiles", post(create_profile))
        .route("/api/profiles/{id}", get(get_profile))
        .route("/api/profiles/{id}/gap", post(add_gap_item))
        .route("/api/profiles/{id}/gap/{name}", delete(remove_gap_item))
        .route("/api/profiles/{id}/path", post(build_path))
        .route("/api/profiles/{id}/next", get(next_step))
        .route("/api/steps/{id}/done", post(mark_done))
        .route("/api/steps/{id}/undo", post(mark_undone))
        .with_state(state)
}

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("not found")]
    NotFound,
    #[error(transparent)]
    Invalid(#[from] ProfileError),
    #[error("{0}")]
    BadRequest(String),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let status = match &self {
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::Invalid(_) | Self::BadRequest(_) => StatusCode::UNPROCESSABLE_ENTITY,
            Self::Db(e) => {
                tracing::error!(error = %e, "database error");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        let message = match &self {
            Self::Db(_) => "internal error".to_string(),
            other => other.to_string(),
        };
        (status, Json(json!({ "error": message }))).into_response()
    }
}

type ApiResult<T> = Result<Json<T>, AppError>;

#[derive(Serialize)]
pub struct ProfileView {
    profile: Profile,
    skills: Vec<KnownSkill>,
    gap: Vec<GapItem>,
    steps: Vec<Step>,
    progress: Progress,
    /// Latest AI note per feature ("gap", "path").
    ai: Vec<AiNote>,
    /// Set right after a re-plan.
    #[serde(skip_serializing_if = "Option::is_none")]
    diff: Option<ReplanDiff>,
}

async fn load_view(pool: &SqlitePool, id: ProfileId) -> Result<ProfileView, AppError> {
    let profile = db::profile(pool, id).await?.ok_or(AppError::NotFound)?;
    let steps = db::steps(pool, id).await?;
    Ok(ProfileView {
        profile,
        skills: db::known_skills(pool, id).await?,
        gap: db::gap(pool, id).await?,
        progress: progress::summarize(&steps),
        steps,
        ai: db::ai_notes(pool, id).await?,
        diff: None,
    })
}

async fn index() -> Html<&'static str> {
    Html(include_str!("../static/index.html"))
}

async fn list_skills(State(state): State<AppState>) -> Json<Vec<Skill>> {
    Json(state.planner.graph().all().to_vec())
}

async fn create_profile(
    State(state): State<AppState>,
    Json(input): Json<NewProfile>,
) -> Result<(StatusCode, Json<ProfileView>), AppError> {
    let input = ValidProfile::try_from(input)?;
    let graph = state.planner.graph();
    let known = input.resolve_skills(graph);
    let id = db::create_profile(&state.pool, &input, &known).await?;

    let ctx = GoalContext {
        goal: input.goal(),
        years_experience: i64::from(input.years_experience()),
        known: &known,
        catalog: graph.all(),
    };
    let (mapping, status) = state.planner.map_goal(&ctx).await;
    let gap = gap::analyze(graph, &known, &mapping.target_ids, &mapping.extra_skills);
    db::replace_gap(&state.pool, id, &gap).await?;
    db::save_ai_note(&state.pool, id, AiFeature::Gap, &status).await?;

    Ok((StatusCode::CREATED, Json(load_view(&state.pool, id).await?)))
}

async fn get_profile(
    State(state): State<AppState>,
    Path(id): Path<ProfileId>,
) -> ApiResult<ProfileView> {
    Ok(Json(load_view(&state.pool, id).await?))
}

#[derive(Deserialize)]
pub struct AddGapItem {
    name: String,
}

async fn add_gap_item(
    State(state): State<AppState>,
    Path(id): Path<ProfileId>,
    Json(body): Json<AddGapItem>,
) -> ApiResult<ProfileView> {
    db::profile(&state.pool, id)
        .await?
        .ok_or(AppError::NotFound)?;
    let raw = body.name.trim();
    if raw.is_empty() || raw.len() > 60 {
        return Err(AppError::BadRequest(
            "skill name must be 1 to 60 characters".into(),
        ));
    }
    let item = match state.planner.graph().find_by_name(raw) {
        Some(s) => GapItem {
            name: s.name.clone(),
            skill_id: Some(s.id),
            source: GapSource::User,
        },
        None => GapItem {
            name: raw.to_string(),
            skill_id: None,
            source: GapSource::User,
        },
    };
    db::add_gap_item(&state.pool, id, &item).await?;
    Ok(Json(load_view(&state.pool, id).await?))
}

async fn remove_gap_item(
    State(state): State<AppState>,
    Path((id, name)): Path<(ProfileId, String)>,
) -> ApiResult<ProfileView> {
    db::profile(&state.pool, id)
        .await?
        .ok_or(AppError::NotFound)?;
    if !db::remove_gap_item(&state.pool, id, &name).await? {
        return Err(AppError::NotFound);
    }
    Ok(Json(load_view(&state.pool, id).await?))
}

/// Builds the path, or re-plans it if one exists: completed steps are kept,
/// pending steps are rewritten for whatever the gap holds now.
async fn build_path(
    State(state): State<AppState>,
    Path(id): Path<ProfileId>,
) -> ApiResult<ProfileView> {
    let profile = db::profile(&state.pool, id)
        .await?
        .ok_or(AppError::NotFound)?;
    let known = db::known_skills(&state.pool, id).await?;
    let gap = db::gap(&state.pool, id).await?;
    let existing = db::steps(&state.pool, id).await?;

    let diff = (!existing.is_empty()).then(|| progress::replan_diff(&existing, &gap));
    let remaining: Vec<GapItem> = gap
        .into_iter()
        .filter(|g| {
            !existing
                .iter()
                .any(|s| s.done && s.skill_name.eq_ignore_ascii_case(&g.name))
        })
        .collect();

    let ctx = PathContext {
        goal: &profile.goal,
        years_experience: profile.years_experience,
        known: &known,
        gap: &remaining,
    };
    let (drafts, status): (_, AiStatus) = state.planner.draft_path(&ctx).await;
    db::replace_pending_steps(&state.pool, id, &drafts).await?;
    db::save_ai_note(&state.pool, id, AiFeature::Path, &status).await?;

    let mut view = load_view(&state.pool, id).await?;
    view.diff = diff;
    Ok(Json(view))
}

async fn next_step(
    State(state): State<AppState>,
    Path(id): Path<ProfileId>,
) -> ApiResult<Progress> {
    db::profile(&state.pool, id)
        .await?
        .ok_or(AppError::NotFound)?;
    let steps = db::steps(&state.pool, id).await?;
    Ok(Json(progress::summarize(&steps)))
}

async fn set_done(state: &AppState, step_id: StepId, done: bool) -> ApiResult<ProfileView> {
    let profile_id = db::set_step_done(&state.pool, step_id, done)
        .await?
        .ok_or(AppError::NotFound)?;
    Ok(Json(load_view(&state.pool, profile_id).await?))
}

async fn mark_done(
    State(state): State<AppState>,
    Path(id): Path<StepId>,
) -> ApiResult<ProfileView> {
    set_done(&state, id, true).await
}

async fn mark_undone(
    State(state): State<AppState>,
    Path(id): Path<StepId>,
) -> ApiResult<ProfileView> {
    set_done(&state, id, false).await
}
