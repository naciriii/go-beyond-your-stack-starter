//! Learning path: turning gap skills into ordered steps with time estimates.
//! Everything here is deterministic. It is used on its own when the AI is
//! unavailable, and to check and fill in what the AI returns.

use serde::{Deserialize, Serialize};

use crate::gap::GapItem;
use crate::profile::{KnownSkill, Level};
use crate::skills::SkillGraph;

/// A step before it is stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepDraft {
    pub skill_name: String,
    pub title: String,
    pub description: String,
    pub est_hours: f64,
    /// "Skip X, you already know it from Y."
    pub transfer_hint: Option<String>,
}

/// Parents before children: stable sort by depth in the graph.
/// Skills outside the graph are treated as roots.
pub fn order_gap(graph: &SkillGraph, gap: &[GapItem]) -> Vec<GapItem> {
    let mut ordered = gap.to_vec();
    ordered.sort_by_key(|item| item.skill_id.map_or(0, |id| graph.depth(id)));
    ordered
}

/// True if no skill appears before one of its ancestors.
pub fn respects_prerequisites(graph: &SkillGraph, order: &[GapItem]) -> bool {
    order.iter().enumerate().all(|(i, item)| {
        let Some(id) = item.skill_id else { return true };
        let ancestors = graph.ancestors(id);
        order[i + 1..]
            .iter()
            .all(|later| later.skill_id.is_none_or(|l| !ancestors.contains(&l)))
    })
}

/// Experience shortens everything a little.
fn experience_factor(years: i64) -> f64 {
    match years {
        y if y >= 5 => 0.7,
        y if y >= 2 => 0.85,
        _ => 1.0,
    }
}

/// What the developer already knows that makes this skill easier.
pub fn transfer_hint(graph: &SkillGraph, item: &GapItem, known: &[KnownSkill]) -> Option<String> {
    let id = item.skill_id?;
    let ancestors = graph.ancestors(id);
    let usable = |k: &&KnownSkill| k.level != Level::Beginner;

    if let Some(k) = known.iter().filter(usable).find(|k| {
        k.skill_id
            .is_some_and(|kid| graph.siblings(id).any(|s| s.id == kid))
    }) {
        let parent = ancestors
            .first()
            .and_then(|p| graph.get(*p))
            .map(|s| s.name.as_str());
        return Some(match parent {
            Some(parent) => format!(
                "You already know {}, which is also built on {parent}. Skip the {parent} basics and focus on what {} does differently.",
                k.name, item.name
            ),
            None => format!("Your {} experience carries over. Skim the basics.", k.name),
        });
    }

    known
        .iter()
        .filter(usable)
        .find(|k| k.skill_id.is_some_and(|kid| ancestors.contains(&kid)))
        .map(|k| {
            format!(
                "{} builds on {}, which you know. Skip the intro chapters.",
                item.name, k.name
            )
        })
}

/// A sensible step without any AI help.
pub fn offline_step(
    graph: &SkillGraph,
    item: &GapItem,
    known: &[KnownSkill],
    years: i64,
) -> StepDraft {
    let depth = item.skill_id.map(|id| graph.depth(id));
    let base_hours = match depth {
        Some(0) => 20.0,
        Some(1) => 12.0,
        Some(_) => 8.0,
        None => 15.0,
    };
    let hint = transfer_hint(graph, item, known);
    let hint_factor = if hint.is_some() { 0.75 } else { 1.0 };
    let est_hours = (base_hours * experience_factor(years) * hint_factor * 2.0_f64).round() / 2.0;

    let (title, description) = if matches!(depth, Some(0) | None) {
        (
            format!("Learn {} fundamentals", item.name),
            format!(
                "Work through the official {0} getting-started guide, then rebuild a small tool you already know in {0}.",
                item.name
            ),
        )
    } else {
        (
            format!("Get productive with {}", item.name),
            format!(
                "Follow a {0} tutorial end to end, then add one real feature with {0} to your practice project.",
                item.name
            ),
        )
    };

    StepDraft {
        skill_name: item.name.clone(),
        title,
        description,
        est_hours,
        transfer_hint: hint,
    }
}

pub fn offline_path(
    graph: &SkillGraph,
    gap: &[GapItem],
    known: &[KnownSkill],
    years: i64,
) -> Vec<StepDraft> {
    order_gap(graph, gap)
        .iter()
        .map(|item| offline_step(graph, item, known, years))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gap::GapSource;

    fn item(g: &SkillGraph, id: i64) -> GapItem {
        GapItem {
            name: g.get(id).unwrap().name.clone(),
            skill_id: Some(id),
            source: GapSource::Goal,
        }
    }

    #[test]
    fn orders_parents_first() {
        let g = SkillGraph::bundled();
        // Next.js, Node.js, JavaScript given in reverse.
        let gap = vec![item(&g, 113), item(&g, 33), item(&g, 7)];
        assert!(!respects_prerequisites(&g, &gap));
        let ordered = order_gap(&g, &gap);
        let ids: Vec<_> = ordered.iter().map(|i| i.skill_id.unwrap()).collect();
        assert_eq!(ids, vec![7, 33, 113]);
        assert!(respects_prerequisites(&g, &ordered));
    }

    #[test]
    fn sibling_knowledge_gives_a_hint_and_less_time() {
        let g = SkillGraph::bundled();
        let vue = KnownSkill {
            name: "Vue.js".into(),
            skill_id: Some(10),
            level: Level::Expert,
        };
        let react = item(&g, 9);
        let with = offline_step(&g, &react, &[vue], 0);
        let without = offline_step(&g, &react, &[], 0);
        assert!(with.transfer_hint.unwrap().contains("Vue.js"));
        assert!(with.est_hours < without.est_hours);
    }

    #[test]
    fn beginners_get_no_shortcut() {
        let g = SkillGraph::bundled();
        let vue = KnownSkill {
            name: "Vue.js".into(),
            skill_id: Some(10),
            level: Level::Beginner,
        };
        assert!(transfer_hint(&g, &item(&g, 9), &[vue]).is_none());
    }
}
