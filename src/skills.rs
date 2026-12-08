//! The skill graph from `skills.json`: a forest where each skill may have a parent
//! (e.g. PostgreSQL -> SQL, Next.js -> Node.js -> JavaScript).

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

pub type SkillId = i64;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Skill {
    pub id: SkillId,
    pub name: String,
    pub parent_id: Option<SkillId>,
}

/// Common spellings that do not match a graph name verbatim.
const ALIASES: &[(&str, SkillId)] = &[
    ("go", 52),
    ("react", 9),
    ("reactjs", 9),
    ("node", 33),
    ("nodejs", 33),
    ("vue", 10),
    ("postgres", 14),
    ("k8s", 88),
    ("js", 7),
    ("ts", 26),
    ("gcp", 133),
    ("rest", 377),
    ("csharp", 91),
    ("c sharp", 91),
    ("dotnet", 104),
    ("nextjs", 113),
    ("nestjs", 163),
    ("express", 49),
    ("spring", 80),
    ("llm", 1336),
    ("ml", 385),
];

#[derive(Debug, Clone)]
pub struct SkillGraph {
    skills: Vec<Skill>,
    index: HashMap<SkillId, usize>,
}

impl SkillGraph {
    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        let skills: Vec<Skill> = serde_json::from_str(json)?;
        Ok(Self::new(skills))
    }

    pub fn new(skills: Vec<Skill>) -> Self {
        let index = skills.iter().enumerate().map(|(i, s)| (s.id, i)).collect();
        Self { skills, index }
    }

    /// The graph bundled into the binary at compile time.
    pub fn bundled() -> Self {
        Self::from_json(include_str!("../skills.json")).expect("bundled skills.json is valid")
    }

    pub fn all(&self) -> &[Skill] {
        &self.skills
    }

    pub fn get(&self, id: SkillId) -> Option<&Skill> {
        self.index.get(&id).map(|&i| &self.skills[i])
    }

    pub fn find_by_name(&self, name: &str) -> Option<&Skill> {
        let needle = normalize(name);
        self.skills
            .iter()
            .find(|s| normalize(&s.name) == needle)
            .or_else(|| {
                ALIASES
                    .iter()
                    .find(|(alias, _)| *alias == needle)
                    .and_then(|(_, id)| self.get(*id))
            })
    }

    /// Ancestors of `id`, nearest first. Guards against cycles in bad data.
    pub fn ancestors(&self, id: SkillId) -> Vec<SkillId> {
        let mut out = Vec::new();
        let mut seen = HashSet::from([id]);
        let mut current = self.get(id).and_then(|s| s.parent_id);
        while let Some(pid) = current {
            if !seen.insert(pid) || self.get(pid).is_none() {
                break;
            }
            out.push(pid);
            current = self.get(pid).and_then(|s| s.parent_id);
        }
        out
    }

    /// Distance from the root of the skill's tree (roots are 0).
    pub fn depth(&self, id: SkillId) -> usize {
        self.ancestors(id).len()
    }

    /// Skills sharing the same parent (excluding the skill itself).
    pub fn siblings(&self, id: SkillId) -> impl Iterator<Item = &Skill> {
        let parent = self.get(id).and_then(|s| s.parent_id);
        self.skills
            .iter()
            .filter(move |s| parent.is_some() && s.parent_id == parent && s.id != id)
    }

    /// Skill ids mentioned in free text, matched on word boundaries
    /// (so "Go" matches "learn Go" but not "Google").
    pub fn mentioned_in(&self, text: &str) -> Vec<SkillId> {
        let haystack = format!(" {} ", normalize(text));
        let mut seen = HashSet::new();
        let mut found = Vec::new();
        let names = self
            .skills
            .iter()
            .map(|s| (normalize(&s.name), s.id))
            .chain(ALIASES.iter().map(|(a, id)| (a.to_string(), *id)));
        for (name, id) in names {
            if contains_word(&haystack, &name) && seen.insert(id) {
                found.push(id);
            }
        }
        found
    }
}

fn normalize(s: &str) -> String {
    s.trim().to_lowercase()
}

fn contains_word(haystack: &str, word: &str) -> bool {
    let is_word_char = |c: char| c.is_alphanumeric() || c == '#' || c == '+';
    haystack.match_indices(word).any(|(start, _)| {
        let before = haystack[..start].chars().next_back();
        let after = haystack[start + word.len()..].chars().next();
        !before.is_some_and(is_word_char) && !after.is_some_and(is_word_char)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_graph_loads() {
        let g = SkillGraph::bundled();
        assert_eq!(g.all().len(), 100);
    }

    #[test]
    fn ancestors_walk_to_root() {
        let g = SkillGraph::bundled();
        // Next.js (113) -> Node.js (33) -> JavaScript (7)
        assert_eq!(g.ancestors(113), vec![33, 7]);
        assert_eq!(g.depth(7), 0);
    }

    #[test]
    fn mentions_respect_word_boundaries() {
        let g = SkillGraph::bundled();
        let ids = g.mentioned_in("I want to learn Go and Google Cloud");
        assert!(ids.contains(&52), "Go via alias");
        assert!(ids.contains(&133), "Google Cloud");
        let ids = g.mentioned_in("Google only");
        assert!(!ids.contains(&52));
    }

    #[test]
    fn find_by_name_uses_aliases() {
        let g = SkillGraph::bundled();
        assert_eq!(g.find_by_name("react").map(|s| s.id), Some(9));
        assert_eq!(g.find_by_name("PostgreSQL").map(|s| s.id), Some(14));
        assert!(g.find_by_name("Rust").is_none());
    }
}
