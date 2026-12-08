//! Deterministic goal mapping used when the AI is off or failing.

use crate::llm::{GoalContext, GoalMapping};
use crate::skills::{SkillGraph, SkillId};

/// Typical skills for common roles, by graph id.
const ROLE_TEMPLATES: &[(&[&str], &[SkillId])] = &[
    // API, REST API, SQL, Docker, Git
    (
        &["backend", "back-end", "back end", "api"],
        &[221, 377, 92, 13, 233],
    ),
    // HTML, CSS, JavaScript, React.js
    (
        &["frontend", "front-end", "front end", "web ui"],
        &[21, 22, 7, 9],
    ),
    (
        &["fullstack", "full-stack", "full stack"],
        &[21, 22, 7, 33, 92, 377],
    ),
    // Linux, Docker, Kubernetes, Terraform, GitHub Actions
    (
        &["devops", "sre", "platform", "infrastructure"],
        &[204, 13, 88, 152, 1183],
    ),
    // Mobile, React Native, Flutter
    (&["mobile", "app developer"], &[388, 41, 42]),
    // Python, Pandas, NumPy, SQL, Machine Learning
    (
        &["data scien", "machine learning"],
        &[75, 173, 167, 92, 385],
    ),
    (&["data engineer"], &[179, 75, 92, 13]),
    // AI Engineering, Prompt Engineering, RAG, LangChain
    (&["ai engineer", "llm", "agent"], &[1574, 559, 1319, 612]),
    (&["qa", "tester", "testing"], &[386, 414, 521]),
];

pub fn map_goal(graph: &SkillGraph, ctx: &GoalContext<'_>) -> GoalMapping {
    let goal = ctx.goal.to_lowercase();
    let mut target_ids = graph.mentioned_in(&goal);
    let mut roles = Vec::new();
    for (keywords, ids) in ROLE_TEMPLATES {
        if let Some(k) = keywords.iter().find(|k| goal.contains(*k)) {
            roles.push(*k);
            for id in *ids {
                if !target_ids.contains(id) {
                    target_ids.push(*id);
                }
            }
        }
    }
    let rationale = match (target_ids.is_empty(), roles.is_empty()) {
        (true, _) => {
            "No known skills found in your goal. Add the skills you want to learn by hand."
                .to_string()
        }
        (false, true) => "Matched the skills named in your goal.".to_string(),
        (false, false) => format!(
            "Matched the skills named in your goal plus a standard {} skill set.",
            roles.join(" / ")
        ),
    };
    GoalMapping {
        target_ids,
        extra_skills: Vec::new(),
        rationale,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_words_pull_in_a_template() {
        let g = SkillGraph::bundled();
        let ctx = GoalContext {
            goal: "Become a Go backend developer",
            years_experience: 3,
            known: &[],
            catalog: g.all(),
        };
        let m = map_goal(&g, &ctx);
        assert_eq!(m.target_ids[0], 52, "Golang first, as named");
        assert!(
            m.target_ids.contains(&13),
            "Docker from the backend template"
        );
    }
}
