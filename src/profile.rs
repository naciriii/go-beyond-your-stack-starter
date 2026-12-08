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

/// Database id of a profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, sqlx::Type)]
#[serde(transparent)]
#[sqlx(transparent)]
pub struct ProfileId(pub i64);

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Profile {
    pub id: ProfileId,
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

/// A profile that passed validation, with names trimmed. Only constructed
/// through `TryFrom<NewProfile>`, so holding one proves the input was checked.
#[derive(Debug, Clone)]
pub struct ValidProfile {
    name: String,
    years_experience: u32,
    goal: String,
    skills: Vec<NewSkill>,
}

impl TryFrom<NewProfile> for ValidProfile {
    type Error = ProfileError;

    fn try_from(input: NewProfile) -> Result<Self, Self::Error> {
        let name = input.name.trim();
        let goal = input.goal.trim();
        if name.is_empty() {
            return Err(ProfileError::EmptyName);
        }
        if goal.is_empty() {
            return Err(ProfileError::EmptyGoal);
        }
        if input.years_experience > 60 {
            return Err(ProfileError::Experience);
        }
        Ok(Self {
            name: name.to_owned(),
            years_experience: input.years_experience,
            goal: goal.to_owned(),
            skills: input.skills,
        })
    }
}

impl ValidProfile {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn years_experience(&self) -> u32 {
        self.years_experience
    }

    pub fn goal(&self) -> &str {
        &self.goal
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
        let known = ValidProfile::try_from(p).unwrap().resolve_skills(&g);
        assert_eq!(known.len(), 2);
        assert_eq!(known[0].name, "React.js");
        assert_eq!(known[0].skill_id, Some(9));
        assert_eq!(known[1].skill_id, None);
    }

    #[test]
    fn valid_profile_is_trimmed() {
        let mut p = input(&[]);
        p.name = "  Sam ".into();
        p.goal = " learn Go\n".into();
        let valid = ValidProfile::try_from(p).unwrap();
        assert_eq!(valid.name(), "Sam");
        assert_eq!(valid.goal(), "learn Go");
    }

    #[test]
    fn rejects_empty_goal() {
        let mut p = input(&[]);
        p.goal = " ".into();
        assert_eq!(
            ValidProfile::try_from(p).err(),
            Some(ProfileError::EmptyGoal)
        );
    }
}
