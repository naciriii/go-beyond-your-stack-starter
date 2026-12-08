//! Uses the AI advisor when it can, checks what it returns, and falls back to
//! the deterministic planner when it cannot. The caller always gets an answer,
//! plus an `AiStatus` saying which path produced it.

use std::collections::HashSet;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::gap::GapItem;
use crate::llm::{GoalContext, GoalMapping, LearningAdvisor, PathContext, PathDraft, offline};
use crate::path::{self, StepDraft};
use crate::progress::StepSource;
use crate::skills::SkillGraph;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "TEXT", rename_all = "lowercase")]
pub enum AiMode {
    /// The AI produced the answer.
    Ai,
    /// The AI failed, the offline planner answered.
    Fallback,
    /// No AI configured.
    Off,
}

#[derive(Debug, Clone, Serialize)]
pub struct AiStatus {
    pub mode: AiMode,
    /// Shown to the user: the AI's note, or why it was not used.
    pub message: String,
}

impl AiStatus {
    fn ai(message: impl Into<String>) -> Self {
        Self {
            mode: AiMode::Ai,
            message: message.into(),
        }
    }
    fn fallback(reason: impl std::fmt::Display) -> Self {
        Self {
            mode: AiMode::Fallback,
            message: format!("AI unavailable ({reason}). Using the basic planner."),
        }
    }
    fn off() -> Self {
        Self {
            mode: AiMode::Off,
            message: "AI is off (no GEMINI_API_KEY). Using the basic planner.".into(),
        }
    }
}

/// Which AI-assisted feature a status note belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "TEXT", rename_all = "lowercase")]
pub enum AiFeature {
    Gap,
    Path,
}

#[derive(Clone)]
pub struct Planner {
    graph: Arc<SkillGraph>,
    advisor: Option<Arc<dyn LearningAdvisor>>,
}

impl Planner {
    pub fn new(graph: Arc<SkillGraph>, advisor: Option<Arc<dyn LearningAdvisor>>) -> Self {
        Self { graph, advisor }
    }

    pub fn graph(&self) -> &SkillGraph {
        &self.graph
    }

    pub async fn map_goal(&self, ctx: &GoalContext<'_>) -> (GoalMapping, AiStatus) {
        let Some(advisor) = &self.advisor else {
            return (offline::map_goal(&self.graph, ctx), AiStatus::off());
        };
        match advisor.map_goal(ctx).await.map(|m| self.clean_mapping(m)) {
            Ok(m) if !m.target_ids.is_empty() || !m.extra_skills.is_empty() => {
                let note = m.rationale.clone();
                (m, AiStatus::ai(note))
            }
            Ok(_) => {
                tracing::warn!("AI returned no usable skills");
                (
                    offline::map_goal(&self.graph, ctx),
                    AiStatus::fallback("no usable skills in the answer"),
                )
            }
            Err(e) => {
                tracing::warn!(error = %e, "goal mapping fell back to offline");
                (offline::map_goal(&self.graph, ctx), AiStatus::fallback(e))
            }
        }
    }

    /// Drops ids that are not in the graph and duplicates.
    fn clean_mapping(&self, mut m: GoalMapping) -> GoalMapping {
        let mut seen = HashSet::new();
        m.target_ids
            .retain(|id| self.graph.get(*id).is_some() && seen.insert(*id));
        m.extra_skills.retain(|s| !s.trim().is_empty());
        m.extra_skills.truncate(4);
        m
    }

    /// Returns one step per gap item, each tagged with who wrote it.
    pub async fn draft_path(
        &self,
        ctx: &PathContext<'_>,
    ) -> (Vec<(StepDraft, StepSource)>, AiStatus) {
        let ordered = path::order_gap(&self.graph, ctx.gap);
        let offline = || {
            path::offline_path(&self.graph, &ordered, ctx.known, ctx.years_experience)
                .into_iter()
                .map(|s| (s, StepSource::Offline))
                .collect()
        };
        if ordered.is_empty() {
            return (
                Vec::new(),
                AiStatus::ai("Nothing to learn: your gap is empty."),
            );
        }
        let Some(advisor) = &self.advisor else {
            return (offline(), AiStatus::off());
        };
        let ctx = PathContext {
            gap: &ordered,
            ..*ctx
        };
        match advisor.draft_path(&ctx).await {
            Ok(PathDraft { steps, coach_note }) => {
                let (steps, filled) = self.merge_draft(steps, &ordered, &ctx);
                let mut note = coach_note;
                if filled > 0 {
                    note.push_str(&format!(" ({filled} step(s) were missing from the AI answer and were filled in by the basic planner.)"));
                }
                (steps, AiStatus::ai(note.trim().to_string()))
            }
            Err(e) => {
                tracing::warn!(error = %e, "path drafting fell back to offline");
                (offline(), AiStatus::fallback(e))
            }
        }
    }

    /// Keeps the AI's steps that match a gap skill, fills the rest offline.
    /// The AI's order is used only if it still respects prerequisites.
    fn merge_draft(
        &self,
        drafts: Vec<StepDraft>,
        ordered: &[GapItem],
        ctx: &PathContext<'_>,
    ) -> (Vec<(StepDraft, StepSource)>, usize) {
        let mut ai_steps: Vec<(GapItem, StepDraft)> = Vec::new();
        for mut step in drafts {
            let Some(item) = ordered
                .iter()
                .find(|g| g.name.eq_ignore_ascii_case(step.skill_name.trim()))
            else {
                continue;
            };
            if ai_steps.iter().any(|(g, _)| g.name == item.name) {
                continue;
            }
            step.skill_name = item.name.clone();
            step.est_hours = if step.est_hours.is_finite() {
                step.est_hours.clamp(0.5, 200.0)
            } else {
                10.0
            };
            step.transfer_hint = step.transfer_hint.filter(|h| !h.trim().is_empty());
            ai_steps.push((item.clone(), step));
        }

        // AI order first, then anything it skipped. If that breaks a prerequisite,
        // use the safe order instead.
        let mut order: Vec<GapItem> = ai_steps.iter().map(|(g, _)| g.clone()).collect();
        order.extend(
            ordered
                .iter()
                .filter(|g| !ai_steps.iter().any(|(a, _)| a == *g))
                .cloned(),
        );
        if !path::respects_prerequisites(&self.graph, &order) {
            order = ordered.to_vec();
        }

        let mut filled = 0;
        let mut out: Vec<(StepDraft, StepSource)> = Vec::with_capacity(order.len());
        for item in &order {
            match ai_steps.iter().find(|(g, _)| g.name == item.name) {
                Some((_, step)) => out.push((step.clone(), StepSource::Ai)),
                None => {
                    filled += 1;
                    out.push((
                        path::offline_step(&self.graph, item, ctx.known, ctx.years_experience),
                        StepSource::Offline,
                    ));
                }
            }
        }
        (out, filled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gap::GapSource;
    use crate::llm::AdvisorError;
    use async_trait::async_trait;

    struct Broken;
    #[async_trait]
    impl LearningAdvisor for Broken {
        async fn map_goal(&self, _: &GoalContext<'_>) -> Result<GoalMapping, AdvisorError> {
            Err(AdvisorError::Status {
                status: 503,
                body: "overloaded".into(),
            })
        }
        async fn draft_path(&self, _: &PathContext<'_>) -> Result<PathDraft, AdvisorError> {
            Err(AdvisorError::InvalidOutput("garbage".into()))
        }
    }

    /// Returns one bogus id, one valid id, and a path that skips a skill and
    /// puts a child before its parent.
    struct Sloppy;
    #[async_trait]
    impl LearningAdvisor for Sloppy {
        async fn map_goal(&self, _: &GoalContext<'_>) -> Result<GoalMapping, AdvisorError> {
            Ok(GoalMapping {
                target_ids: vec![99999, 52, 52],
                extra_skills: vec![" ".into()],
                rationale: "Go it is.".into(),
            })
        }
        async fn draft_path(&self, _: &PathContext<'_>) -> Result<PathDraft, AdvisorError> {
            let step = |n: &str| StepDraft {
                skill_name: n.into(),
                title: format!("AI {n}"),
                description: "Build a thing".into(),
                est_hours: 1e9,
                transfer_hint: Some(String::new()),
            };
            Ok(PathDraft {
                steps: vec![step("next.js"), step("JavaScript"), step("Cobol")],
                coach_note: "Trust me.".into(),
            })
        }
    }

    fn planner(advisor: impl LearningAdvisor + 'static) -> Planner {
        Planner::new(Arc::new(SkillGraph::bundled()), Some(Arc::new(advisor)))
    }

    fn gap_items(g: &SkillGraph, ids: &[i64]) -> Vec<GapItem> {
        ids.iter()
            .map(|&id| GapItem {
                name: g.get(id).unwrap().name.clone(),
                skill_id: Some(id),
                source: GapSource::Goal,
            })
            .collect()
    }

    #[tokio::test]
    async fn failure_falls_back_with_a_reason() {
        let p = planner(Broken);
        let ctx = GoalContext {
            goal: "learn Go",
            years_experience: 2,
            known: &[],
            catalog: p.graph().all(),
        };
        let (mapping, status) = p.map_goal(&ctx).await;
        assert_eq!(status.mode, AiMode::Fallback);
        assert!(status.message.contains("503"));
        assert_eq!(mapping.target_ids, vec![52]);

        let gap = gap_items(p.graph(), &[7, 33]);
        let ctx = PathContext {
            goal: "x",
            years_experience: 2,
            known: &[],
            gap: &gap,
        };
        let (steps, status) = p.draft_path(&ctx).await;
        assert_eq!(status.mode, AiMode::Fallback);
        assert_eq!(steps.len(), 2);
        assert!(steps.iter().all(|(_, src)| *src == StepSource::Offline));
    }

    #[tokio::test]
    async fn sloppy_answers_are_cleaned() {
        let p = planner(Sloppy);
        let ctx = GoalContext {
            goal: "x",
            years_experience: 2,
            known: &[],
            catalog: p.graph().all(),
        };
        let (mapping, status) = p.map_goal(&ctx).await;
        assert_eq!(status.mode, AiMode::Ai);
        assert_eq!(mapping.target_ids, vec![52]);
        assert!(mapping.extra_skills.is_empty());

        // JavaScript -> Node.js -> Next.js; AI skipped Node.js and put Next.js first.
        let gap = gap_items(p.graph(), &[7, 33, 113]);
        let ctx = PathContext {
            goal: "x",
            years_experience: 2,
            known: &[],
            gap: &gap,
        };
        let (steps, status) = p.draft_path(&ctx).await;
        let names: Vec<_> = steps.iter().map(|(s, _)| s.skill_name.as_str()).collect();
        assert_eq!(names, vec!["JavaScript", "Node.js", "Next.js"]);
        assert_eq!(
            steps[1].1,
            StepSource::Offline,
            "missing step filled offline"
        );
        assert_eq!(steps[0].0.est_hours, 200.0, "absurd estimate clamped");
        assert!(steps[0].0.transfer_hint.is_none());
        assert!(status.message.contains("filled in"));
    }
}
