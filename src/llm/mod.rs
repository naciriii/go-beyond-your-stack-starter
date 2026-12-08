//! The AI advisor. A trait so the real Gemini client, the offline fallback
//! and test doubles are interchangeable.

pub mod gemini;
pub mod offline;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::gap::GapItem;
use crate::path::StepDraft;
use crate::profile::KnownSkill;
use crate::skills::{Skill, SkillId};

pub struct GoalContext<'a> {
    pub goal: &'a str,
    pub years_experience: i64,
    pub known: &'a [KnownSkill],
    pub catalog: &'a [Skill],
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GoalMapping {
    /// Graph skills the goal needs.
    pub target_ids: Vec<SkillId>,
    /// Needed skills that are not in the graph, e.g. "Rust" or "Cargo".
    #[serde(default)]
    pub extra_skills: Vec<String>,
    /// One or two sentences shown to the user.
    #[serde(default)]
    pub rationale: String,
}

pub struct PathContext<'a> {
    pub goal: &'a str,
    pub years_experience: i64,
    pub known: &'a [KnownSkill],
    /// Already in prerequisite order.
    pub gap: &'a [GapItem],
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PathDraft {
    pub steps: Vec<StepDraft>,
    /// Short note from the coach, e.g. why the order is what it is.
    #[serde(default)]
    pub coach_note: String,
}

#[derive(Debug, thiserror::Error)]
pub enum AdvisorError {
    #[error("network error: {0}")]
    Network(#[from] reqwest::Error),
    #[error("API returned {status}: {body}")]
    Status { status: u16, body: String },
    #[error("the model declined the request")]
    Refused,
    #[error("the answer was cut off")]
    Truncated,
    #[error("the answer did not match the expected format: {0}")]
    InvalidOutput(String),
}

impl AdvisorError {
    /// Worth one more try: rate limits, overload, server errors, network blips.
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Network(e) => e.is_timeout() || e.is_connect() || e.is_request(),
            Self::Status { status, .. } => *status == 429 || *status >= 500,
            _ => false,
        }
    }
}

/// `async_trait` rather than native `async fn` in traits (rule `async-fn-in-trait`):
/// the advisor is picked at runtime and stored as `Arc<dyn LearningAdvisor>`, and
/// native async trait methods are not dyn-compatible. One boxed future per LLM
/// call is negligible next to the network round trip.
#[async_trait]
pub trait LearningAdvisor: Send + Sync {
    async fn map_goal(&self, ctx: &GoalContext<'_>) -> Result<GoalMapping, AdvisorError>;
    async fn draft_path(&self, ctx: &PathContext<'_>) -> Result<PathDraft, AdvisorError>;
}
