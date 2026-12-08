//! Skill profile: who the developer is, what they know and where they want to go.

use serde::{Deserialize, Serialize};

use crate::skills::{SkillGraph, SkillId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "TEXT", rename_all = "lowercase")]
pub enum Level {
    Beginner,
    Intermediate,
    Expert,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct KnownSkill {
    pub name: String,
    pub skill_id: Option<SkillId>,
    pub level: Level,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Profile {
    pub id: i64,
    pub name: String,
    pub years_experience: i64,
    pub goal: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewSkill {
    pub name: String,
    pub level: Level,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewProfile {
    pub name: String,
    pub years_experience: u32,
    /// Free text answer to "Which stack or role do you want to learn?"
    pub goal: String,
    pub skills: Vec<NewSkill>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ProfileError {
    #[error("name must not be empty")]
    EmptyName,
    #[error("goal must not be empty")]
    EmptyGoal,
    #[error("years_experience looks wrong (max 60)")]
    Experience,
}

impl NewProfile {
    pub fn validate(&self) -> Result<(), ProfileError> {
        if self.name.trim().is_empty() {
            return Err(ProfileError::EmptyName);
        }
        if self.goal.trim().is_empty() {
            return Err(ProfileError::EmptyGoal);
        }
        if self.years_experience > 60 {
            return Err(ProfileError::Experience);
        }
        Ok(())
    }

    /// Links each skill to the graph where possible and drops blank or duplicate entries.
    /// Skills outside the graph (e.g. "Rust") are kept with no id.
    pub fn resolve_skills(&self, graph: &SkillGraph) -> Vec<KnownSkill> {
        let mut out: Vec<KnownSkill> = Vec::new();
        for s in &self.skills {
            let raw = s.name.trim();
            if raw.is_empty() {
                continue;
            }
            let (name, skill_id) = match graph.find_by_name(raw) {
                Some(skill) => (skill.name.clone(), Some(skill.id)),
                None => (raw.to_string(), None),
            };
            if !out.iter().any(|k| k.name.eq_ignore_ascii_case(&name)) {
                out.push(KnownSkill {
                    name,
                    skill_id,
                    level: s.level,
                });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(skills: &[(&str, Level)]) -> NewProfile {
        NewProfile {
            name: "Sam".into(),
            years_experience: 4,
            goal: "Go backend".into(),
            skills: skills
                .iter()
                .map(|(n, l)| NewSkill {
                    name: n.to_string(),
                    level: *l,
                })
                .collect(),
        }
    }

    #[test]
    fn resolves_graph_names_and_keeps_custom_skills() {
        let g = SkillGraph::bundled();
        let p = input(&[
            ("react", Level::Expert),
            ("React.js", Level::Beginner),
            ("Rust", Level::Beginner),
            ("  ", Level::Beginner),
        ]);
        let known = p.resolve_skills(&g);
        assert_eq!(known.len(), 2);
        assert_eq!(known[0].name, "React.js");
        assert_eq!(known[0].skill_id, Some(9));
        assert_eq!(known[1].skill_id, None);
    }

    #[test]
    fn rejects_empty_goal() {
        let mut p = input(&[]);
        p.goal = " ".into();
        assert_eq!(p.validate(), Err(ProfileError::EmptyGoal));
    }
}
