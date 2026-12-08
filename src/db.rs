//! SQLite persistence. Plain functions over a pool; each multi-row write runs
//! in one transaction.

use std::str::FromStr;

use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

use crate::gap::GapItem;
use crate::path::StepDraft;
use crate::planner::AiStatus;
use crate::profile::{KnownSkill, NewProfile, Profile};
use crate::progress::Step;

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
    input: &NewProfile,
    skills: &[KnownSkill],
) -> Result<i64, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let id = sqlx::query_scalar::<_, i64>(
        "INSERT INTO profiles (name, years_experience, goal) VALUES (?, ?, ?) RETURNING id",
    )
    .bind(input.name.trim())
    .bind(i64::from(input.years_experience))
    .bind(input.goal.trim())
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

pub async fn profile(pool: &SqlitePool, id: i64) -> Result<Option<Profile>, sqlx::Error> {
    sqlx::query_as("SELECT id, name, years_experience, goal, created_at FROM profiles WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await
}

pub async fn known_skills(
    pool: &SqlitePool,
    profile_id: i64,
) -> Result<Vec<KnownSkill>, sqlx::Error> {
    sqlx::query_as(
        "SELECT name, skill_id, level FROM profile_skills WHERE profile_id = ? ORDER BY rowid",
    )
    .bind(profile_id)
    .fetch_all(pool)
    .await
}

pub async fn gap(pool: &SqlitePool, profile_id: i64) -> Result<Vec<GapItem>, sqlx::Error> {
    sqlx::query_as(
        "SELECT name, skill_id, source FROM gap_items WHERE profile_id = ? ORDER BY position",
    )
    .bind(profile_id)
    .fetch_all(pool)
    .await
}

pub async fn replace_gap(
    pool: &SqlitePool,
    profile_id: i64,
    items: &[GapItem],
) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM gap_items WHERE profile_id = ?")
        .bind(profile_id)
        .execute(&mut *tx)
        .await?;
    for (position, item) in items.iter().enumerate() {
        sqlx::query(
            "INSERT INTO gap_items (profile_id, position, name, skill_id, source) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(profile_id)
        .bind(position as i64)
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
    profile_id: i64,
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
    profile_id: i64,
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

pub async fn steps(pool: &SqlitePool, profile_id: i64) -> Result<Vec<Step>, sqlx::Error> {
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
    profile_id: i64,
    drafts: &[(StepDraft, &str)],
) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM steps WHERE profile_id = ? AND done = 0")
        .bind(profile_id)
        .execute(&mut *tx)
        .await?;
    // Re-number completed steps 0..n so new ones follow them.
    let done_ids: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM steps WHERE profile_id = ? ORDER BY position")
            .bind(profile_id)
            .fetch_all(&mut *tx)
            .await?;
    for (position, id) in done_ids.iter().enumerate() {
        sqlx::query("UPDATE steps SET position = ? WHERE id = ?")
            .bind(position as i64)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    for (offset, (draft, source)) in drafts.iter().enumerate() {
        sqlx::query(
            "INSERT INTO steps (profile_id, position, skill_name, title, description, est_hours, transfer_hint, source)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(profile_id)
        .bind((done_ids.len() + offset) as i64)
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
    step_id: i64,
    done: bool,
) -> Result<Option<i64>, sqlx::Error> {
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
    profile_id: i64,
    kind: &str,
    status: &AiStatus,
) -> Result<(), sqlx::Error> {
    let mode = serde_json::to_value(status.mode)
        .ok()
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_default();
    sqlx::query(
        "INSERT INTO ai_notes (profile_id, kind, mode, message) VALUES (?, ?, ?, ?)
         ON CONFLICT (profile_id, kind) DO UPDATE SET mode = excluded.mode, message = excluded.message, created_at = datetime('now')",
    )
    .bind(profile_id)
    .bind(kind)
    .bind(mode)
    .bind(&status.message)
    .execute(pool)
    .await?;
    Ok(())
}

#[derive(Debug, Clone, serde::Serialize, sqlx::FromRow)]
pub struct AiNote {
    pub kind: String,
    pub mode: String,
    pub message: String,
    pub created_at: String,
}

pub async fn ai_notes(pool: &SqlitePool, profile_id: i64) -> Result<Vec<AiNote>, sqlx::Error> {
    sqlx::query_as(
        "SELECT kind, mode, message, created_at FROM ai_notes WHERE profile_id = ? ORDER BY kind",
    )
    .bind(profile_id)
    .fetch_all(pool)
    .await
}
