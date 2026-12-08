//! Progress check: what is done, what comes next, and what a re-plan changes.

use serde::{Deserialize, Serialize};

use crate::gap::GapItem;

/// Database id of a step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, sqlx::Type)]
#[serde(transparent)]
#[sqlx(transparent)]
pub struct StepId(pub i64);

/// Which planner wrote a step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "TEXT", rename_all = "lowercase")]
pub enum StepSource {
    Ai,
    Offline,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Step {
    pub id: StepId,
    pub position: i64,
    pub skill_name: String,
    pub title: String,
    pub description: String,
    pub est_hours: f64,
    pub transfer_hint: Option<String>,
    pub done: bool,
    pub done_at: Option<String>,
    pub source: StepSource,
}

#[derive(Debug, Clone, Serialize)]
pub struct Progress {
    pub total_steps: usize,
    pub done_steps: usize,
    pub total_hours: f64,
    pub remaining_hours: f64,
    pub percent: u8,
    pub next: Option<Step>,
}

pub fn summarize(steps: &[Step]) -> Progress {
    let total_hours: f64 = steps.iter().map(|s| s.est_hours).sum();
    let remaining_hours: f64 = steps.iter().filter(|s| !s.done).map(|s| s.est_hours).sum();
    let done_steps = steps.iter().filter(|s| s.done).count();
    let percent = if total_hours > 0.0 {
        let ratio = ((total_hours - remaining_hours) / total_hours).clamp(0.0, 1.0);
        // `as` is fine here: the value is clamped to 0..=100 above.
        (ratio * 100.0).round() as u8
    } else {
        0
    };
    let next = steps
        .iter()
        .filter(|s| !s.done)
        .min_by_key(|s| s.position)
        .cloned();
    Progress {
        total_steps: steps.len(),
        done_steps,
        total_hours,
        remaining_hours,
        percent,
        next,
    }
}

/// What a re-plan does to an existing path.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ReplanDiff {
    /// Completed steps are always kept.
    pub kept_done: Vec<String>,
    /// Pending steps whose skill is still in the gap.
    pub kept_pending: Vec<String>,
    /// Pending steps whose skill left the gap.
    pub removed: Vec<String>,
    /// Gap skills that had no step yet.
    pub added: Vec<String>,
}

impl ReplanDiff {
    pub fn is_empty(&self) -> bool {
        self.removed.is_empty() && self.added.is_empty()
    }
}

pub fn replan_diff(steps: &[Step], gap: &[GapItem]) -> ReplanDiff {
    let in_gap = |name: &str| gap.iter().any(|g| g.name.eq_ignore_ascii_case(name));
    let has_step = |name: &str| {
        steps
            .iter()
            .any(|s| s.skill_name.eq_ignore_ascii_case(name))
    };
    let mut diff = ReplanDiff::default();
    for s in steps {
        let bucket = match (s.done, in_gap(&s.skill_name)) {
            (true, _) => &mut diff.kept_done,
            (false, true) => &mut diff.kept_pending,
            (false, false) => &mut diff.removed,
        };
        bucket.push(s.skill_name.clone());
    }
    diff.added = gap
        .iter()
        .filter(|g| !has_step(&g.name))
        .map(|g| g.name.clone())
        .collect();
    diff
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gap::GapSource;

    fn step(id: i64, name: &str, hours: f64, done: bool) -> Step {
        Step {
            id: StepId(id),
            position: id,
            skill_name: name.into(),
            title: format!("Learn {name}"),
            description: String::new(),
            est_hours: hours,
            transfer_hint: None,
            done,
            done_at: None,
            source: StepSource::Offline,
        }
    }

    fn gap(names: &[&str]) -> Vec<GapItem> {
        names
            .iter()
            .map(|n| GapItem {
                name: n.to_string(),
                skill_id: None,
                source: GapSource::User,
            })
            .collect()
    }

    #[test]
    fn next_is_first_unfinished_step() {
        let steps = vec![
            step(1, "Go", 10.0, true),
            step(2, "Docker", 5.0, false),
            step(3, "K8s", 5.0, false),
        ];
        let p = summarize(&steps);
        assert_eq!(p.done_steps, 1);
        assert_eq!(p.percent, 50);
        assert_eq!(p.next.unwrap().skill_name, "Docker");
    }

    #[test]
    fn replan_keeps_done_steps_and_reports_changes() {
        let steps = vec![
            step(1, "Go", 10.0, true),
            step(2, "Docker", 5.0, false),
            step(3, "Redis", 5.0, false),
        ];
        // Go was removed from the gap, Redis too, Kubernetes added.
        let diff = replan_diff(&steps, &gap(&["Docker", "Kubernetes"]));
        assert_eq!(diff.kept_done, vec!["Go"]);
        assert_eq!(diff.kept_pending, vec!["Docker"]);
        assert_eq!(diff.removed, vec!["Redis"]);
        assert_eq!(diff.added, vec!["Kubernetes"]);
    }
}
