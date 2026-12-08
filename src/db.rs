//! SQLite persistence. Plain functions over a pool; each multi-row write runs
//! in one transaction.

use std::str::FromStr;

use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

use crate::gap::GapItem;
use crate::path::StepDraft;
use crate::planner::{AiFeature, AiMode, AiStatus};
use crate::profile::{KnownSkill, Profile, ProfileId, ValidProfile};
use crate::progress::{Step, StepId, StepSource};

pub async fn connect(url: &str) -> Result<SqlitePool, sqlx::Error> {
    let options = SqliteConnectOptions::from_str(url)?
        .create_if_missing(true)
        .foreign_keys(true);
    // In-memory databases exist per connection, so use exactly one.
    let max = if url.contains(":memory:") { 1 } else { 5 };
    let pool = SqlitePoolOptions::new()
        .max_connections(max)
        .connect_with(options)
        .await?;
    sqlx::migrate!("./migrations").run(&pool).await?;
    Ok(pool)
}

pub async fn create_profile(
    pool: &SqlitePool,
    input: &ValidProfile,
    skills: &[KnownSkill],
) -> Result<ProfileId, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let id = sqlx::query_scalar::<_, ProfileId>(
        "INSERT INTO profiles (name, years_experience, goal) VALUES (?, ?, ?) RETURNING id",
    )
    .bind(input.name())
    .bind(i64::from(input.years_experience()))
    .bind(input.goal())
    .fetch_one(&mut *tx)
    .await?;
    for s in skills {
        sqlx::query(
            "INSERT INTO profile_skills (profile_id, name, skill_id, level) VALUES (?, ?, ?, ?)",
        )
        .bind(id)
        .bind(&s.name)
        .bind(s.skill_id)
        .bind(s.level)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(id)
}

pub async fn profile(pool: &SqlitePool, id: ProfileId) -> Result<Option<Profile>, sqlx::Error> {
    sqlx::query_as("SELECT id, name, years_experience, goal, created_at FROM profiles WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await
}

pub async fn known_skills(
    pool: &SqlitePool,
    profile_id: ProfileId,
) -> Result<Vec<KnownSkill>, sqlx::Error> {
    sqlx::query_as(
        "SELECT name, skill_id, level FROM profile_skills WHERE profile_id = ? ORDER BY rowid",
    )
    .bind(profile_id)
    .fetch_all(pool)
    .await
}

pub async fn gap(pool: &SqlitePool, profile_id: ProfileId) -> Result<Vec<GapItem>, sqlx::Error> {
    sqlx::query_as(
        "SELECT name, skill_id, source FROM gap_items WHERE profile_id = ? ORDER BY position",
    )
    .bind(profile_id)
    .fetch_all(pool)
    .await
}

pub async fn replace_gap(
    pool: &SqlitePool,
    profile_id: ProfileId,
    items: &[GapItem],
) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM gap_items WHERE profile_id = ?")
        .bind(profile_id)
        .execute(&mut *tx)
        .await?;
    for (position, item) in (0_i64..).zip(items) {
        sqlx::query(
            "INSERT INTO gap_items (profile_id, position, name, skill_id, source) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(profile_id)
        .bind(position)
        .bind(&item.name)
        .bind(item.skill_id)
        .bind(item.source)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

/// Adds one item at the end. Returns false if it was already there.
pub async fn add_gap_item(
    pool: &SqlitePool,
    profile_id: ProfileId,
    item: &GapItem,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query(
        "INSERT OR IGNORE INTO gap_items (profile_id, position, name, skill_id, source)
         VALUES (?, (SELECT COALESCE(MAX(position), -1) + 1 FROM gap_items WHERE profile_id = ?), ?, ?, ?)",
    )
    .bind(profile_id)
    .bind(profile_id)
    .bind(&item.name)
    .bind(item.skill_id)
    .bind(item.source)
    .execute(pool)
    .await?;
    Ok(result.rows_affected() > 0)
}

pub async fn remove_gap_item(
    pool: &SqlitePool,
    profile_id: ProfileId,
    name: &str,
) -> Result<bool, sqlx::Error> {
    let result = sqlx::query("DELETE FROM gap_items WHERE profile_id = ? AND name = ?")
        .bind(profile_id)
        .bind(name)
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}

const STEP_COLUMNS: &str =
    "id, position, skill_name, title, description, est_hours, transfer_hint, done, done_at, source";

pub async fn steps(pool: &SqlitePool, profile_id: ProfileId) -> Result<Vec<Step>, sqlx::Error> {
    sqlx::query_as(&format!(
        "SELECT {STEP_COLUMNS} FROM steps WHERE profile_id = ? ORDER BY position"
    ))
    .bind(profile_id)
    .fetch_all(pool)
    .await
}

/// Replaces every pending step with `drafts`, keeping completed steps first.
pub async fn replace_pending_steps(
    pool: &SqlitePool,
    profile_id: ProfileId,
    drafts: &[(StepDraft, StepSource)],
) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM steps WHERE profile_id = ? AND done = 0")
        .bind(profile_id)
        .execute(&mut *tx)
        .await?;
    // Re-number completed steps 0..n so new ones follow them.
    let done_ids: Vec<StepId> =
        sqlx::query_scalar("SELECT id FROM steps WHERE profile_id = ? ORDER BY position")
            .bind(profile_id)
            .fetch_all(&mut *tx)
            .await?;
    let mut positions = 0_i64..;
    for (position, id) in positions.by_ref().zip(&done_ids) {
        sqlx::query("UPDATE steps SET position = ? WHERE id = ?")
            .bind(position)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    for (position, (draft, source)) in positions.zip(drafts) {
        sqlx::query(
            "INSERT INTO steps (profile_id, position, skill_name, title, description, est_hours, transfer_hint, source)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(profile_id)
        .bind(position)
        .bind(&draft.skill_name)
        .bind(&draft.title)
        .bind(&draft.description)
        .bind(draft.est_hours)
        .bind(&draft.transfer_hint)
        .bind(source)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

/// Marks a step done or not done. Returns its profile id, or None if there is no such step.
pub async fn set_step_done(
    pool: &SqlitePool,
    step_id: StepId,
    done: bool,
) -> Result<Option<ProfileId>, sqlx::Error> {
    sqlx::query_scalar(
        "UPDATE steps SET done = ?, done_at = CASE WHEN ? THEN datetime('now') END
         WHERE id = ? RETURNING profile_id",
    )
    .bind(done)
    .bind(done)
    .bind(step_id)
    .fetch_optional(pool)
    .await
}

pub async fn save_ai_note(
    pool: &SqlitePool,
    profile_id: ProfileId,
    feature: AiFeature,
    status: &AiStatus,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO ai_notes (profile_id, kind, mode, message) VALUES (?, ?, ?, ?)
         ON CONFLICT (profile_id, kind) DO UPDATE SET mode = excluded.mode, message = excluded.message, created_at = datetime('now')",
    )
    .bind(profile_id)
    .bind(feature)
    .bind(status.mode)
    .bind(&status.message)
    .execute(pool)
    .await?;
    Ok(())
}

#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct AiNote {
    pub kind: AiFeature,
    pub mode: AiMode,
    pub message: String,
    pub created_at: String,
}

pub async fn ai_notes(
    pool: &SqlitePool,
    profile_id: ProfileId,
) -> Result<Vec<AiNote>, sqlx::Error> {
    sqlx::query_as(
        "SELECT kind, mode, message, created_at FROM ai_notes WHERE profile_id = ? ORDER BY kind",
    )
    .bind(profile_id)
    .fetch_all(pool)
    .await
}
