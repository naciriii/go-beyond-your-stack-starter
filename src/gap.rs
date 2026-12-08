//! Gap analysis: which skills stand between the developer and their goal.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::profile::KnownSkill;
use crate::skills::{SkillGraph, SkillId};

/// Why a skill is in the gap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "TEXT", rename_all = "lowercase")]
pub enum GapSource {
    /// Named by the goal.
    Goal,
    /// Parent of a goal skill in the graph, needed first.
    Prerequisite,
    /// Suggested by the AI advisor outside the graph.
    Ai,
    /// Added by hand.
    User,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, sqlx::FromRow)]
pub struct GapItem {
    pub name: String,
    pub skill_id: Option<SkillId>,
    pub source: GapSource,
}

/// Everything the developer effectively knows: their skills plus every ancestor,
/// because knowing TypeScript implies knowing JavaScript.
pub fn known_closure(graph: &SkillGraph, known: &[KnownSkill]) -> HashSet<SkillId> {
    known
        .iter()
        .filter_map(|k| k.skill_id)
        .flat_map(|id| std::iter::once(id).chain(graph.ancestors(id)))
        .collect()
}

/// Targets plus their missing prerequisites, minus what is already known.
/// `extra_names` are skills outside the graph (e.g. "Rust", "Cargo").
pub fn analyze(
    graph: &SkillGraph,
    known: &[KnownSkill],
    targets: &[SkillId],
    extra_names: &[String],
) -> Vec<GapItem> {
    let closure = known_closure(graph, known);
    let target_set: HashSet<SkillId> = targets.iter().copied().collect();
    let mut gap: Vec<GapItem> = Vec::new();

    for &target in targets {
        let Some(_) = graph.get(target) else { continue };
        let mut chain = graph.ancestors(target);
        chain.reverse();
        chain.push(target);
        for id in chain {
            if closure.contains(&id) || gap.iter().any(|g| g.skill_id == Some(id)) {
                continue;
            }
            let Some(skill) = graph.get(id) else {
                continue;
            };
            let source = if target_set.contains(&id) {
                GapSource::Goal
            } else {
                GapSource::Prerequisite
            };
            gap.push(GapItem {
                name: skill.name.clone(),
                skill_id: Some(id),
                source,
            });
        }
    }

    for name in extra_names {
        let name = name.trim();
        let already = |n: &str| n.eq_ignore_ascii_case(name);
        if name.is_empty()
            || known.iter().any(|k| already(&k.name))
            || gap.iter().any(|g| already(&g.name))
        {
            continue;
        }
        // An extra that turns out to be a graph skill is handled like one.
        if let Some(skill) = graph.find_by_name(name) {
            if !closure.contains(&skill.id) && !gap.iter().any(|g| g.skill_id == Some(skill.id)) {
                gap.push(GapItem {
                    name: skill.name.clone(),
                    skill_id: Some(skill.id),
                    source: GapSource::Goal,
                });
            }
            continue;
        }
        gap.push(GapItem {
            name: name.to_string(),
            skill_id: None,
            source: GapSource::Ai,
        });
    }
    gap
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Level;

    fn known(ids: &[SkillId], g: &SkillGraph) -> Vec<KnownSkill> {
        ids.iter()
            .map(|&id| KnownSkill {
                name: g.get(id).unwrap().name.clone(),
                skill_id: Some(id),
                level: Level::Intermediate,
            })
            .collect()
    }

    #[test]
    fn knowing_a_child_covers_its_parent() {
        let g = SkillGraph::bundled();
        // Knows TypeScript (26 -> JavaScript 7). Wants Next.js (113 -> Node.js 33 -> JS 7).
        let gap = analyze(&g, &known(&[26], &g), &[113], &[]);
        let ids: Vec<_> = gap.iter().map(|i| i.skill_id.unwrap()).collect();
        assert_eq!(
            ids,
            vec![33, 113],
            "JavaScript is covered, Node.js comes first"
        );
        assert_eq!(gap[0].source, GapSource::Prerequisite);
        assert_eq!(gap[1].source, GapSource::Goal);
    }

    #[test]
    fn known_targets_are_not_in_the_gap() {
        let g = SkillGraph::bundled();
        let gap = analyze(&g, &known(&[52, 13], &g), &[52, 13, 88], &[]);
        // Kubernetes (88) needs DevOps (177) first.
        let names: Vec<_> = gap.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["DevOps", "Kubernetes"]);
    }

    #[test]
    fn extras_outside_graph_are_kept_once() {
        let g = SkillGraph::bundled();
        let extras = vec!["Rust".to_string(), "rust".to_string(), "Docker".to_string()];
        let gap = analyze(&g, &known(&[13], &g), &[], &extras);
        assert_eq!(gap.len(), 1, "Docker is known, Rust deduplicated");
        assert_eq!(gap[0].skill_id, None);
        assert_eq!(gap[0].source, GapSource::Ai);
    }
}
