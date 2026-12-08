//! Claude Messages API over raw HTTP (there is no official Rust SDK).
//! Every answer is constrained to a JSON schema and parsed into typed structs.

use std::time::Duration;

use async_trait::async_trait;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::llm::{AdvisorError, GoalContext, GoalMapping, LearningAdvisor, PathContext, PathDraft};

const API_VERSION: &str = "2026-10-21";
const RETRY_BACKOFF: Duration = Duration::from_millis(800);

#[derive(Debug, Clone)]
pub struct ClaudeConfig {
    pub api_key: String,
    pub model: String,
    pub base_url: String,
    pub timeout: Duration,
}

pub struct ClaudeAdvisor {
    http: reqwest::Client,
    config: ClaudeConfig,
}

#[derive(Deserialize)]
struct MessagesResponse {
    content: Vec<ContentBlock>,
    stop_reason: Option<String>,
}

#[derive(Deserialize)]
struct ContentBlock {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    text: String,
}

impl ClaudeAdvisor {
    pub fn new(config: ClaudeConfig) -> Result<Self, reqwest::Error> {
        let http = reqwest::Client::builder().timeout(config.timeout).build()?;
        Ok(Self { http, config })
    }

    /// One call with a single retry on transient failures.
    async fn ask<T: DeserializeOwned>(
        &self,
        system: &str,
        prompt: String,
        schema: Value,
        effort: &str,
    ) -> Result<T, AdvisorError> {
        let body = json!({
            "model": self.config.model,
            "max_tokens": 16000,
            "system": system,
            "messages": [{ "role": "user", "content": prompt }],
            "output_config": {
                "effort": effort,
                "format": { "type": "json_schema", "schema": schema }
            }
        });
        match self.send::<T>(&body).await {
            Err(e) if e.is_retryable() => {
                tracing::warn!(error = %e, "Claude call failed, retrying once");
                tokio::time::sleep(RETRY_BACKOFF).await;
                self.send(&body).await
            }
            other => other,
        }
    }

    async fn send<T: DeserializeOwned>(&self, body: &Value) -> Result<T, AdvisorError> {
        let url = format!("{}/v1/messages", self.config.base_url.trim_end_matches('/'));
        let response = self
            .http
            .post(url)
            .header("x-api-key", &self.config.api_key)
            .header("anthropic-version", API_VERSION)
            .json(body)
            .send()
            .await?;

        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(AdvisorError::Status {
                status: status.as_u16(),
                body: truncate(&body, 300),
            });
        }

        let message: MessagesResponse = response.json().await?;
        match message.stop_reason.as_deref() {
            Some("refusal") => return Err(AdvisorError::Refused),
            Some("max_tokens") => return Err(AdvisorError::Truncated),
            _ => {}
        }
        let text = message
            .content
            .iter()
            .find(|b| b.kind == "text")
            .map(|b| b.text.as_str())
            .ok_or_else(|| AdvisorError::InvalidOutput("no text block".into()))?;
        serde_json::from_str(text).map_err(|e| AdvisorError::InvalidOutput(e.to_string()))
    }
}

fn truncate(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

fn known_list(known: &[crate::profile::KnownSkill]) -> String {
    if known.is_empty() {
        return "(none)".into();
    }
    known
        .iter()
        .map(|k| {
            format!(
                "- {} ({})",
                k.name,
                serde_json::to_value(k.level)
                    .unwrap_or_default()
                    .as_str()
                    .unwrap_or("")
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

const SYSTEM: &str = "You are Pathwise, a senior engineer who mentors developers moving to a new stack. \
You are practical and honest about effort. You reuse what the developer already knows to skip material, \
and you say so explicitly. Answer only with JSON that matches the given schema.";

#[async_trait]
impl LearningAdvisor for ClaudeAdvisor {
    async fn map_goal(&self, ctx: &GoalContext<'_>) -> Result<GoalMapping, AdvisorError> {
        let catalog = ctx
            .catalog
            .iter()
            .map(|s| format!("{}: {}", s.id, s.name))
            .collect::<Vec<_>>()
            .join("\n");
        let prompt = format!(
            "A developer with {years} years of experience knows:\n{known}\n\n\
             Their goal, in their own words: \"{goal}\"\n\n\
             Skill catalog (id: name):\n{catalog}\n\n\
             Pick the catalog skills this goal really needs (target_ids, most important first, at most 8). \
             Do not include skills they already know. \
             If the goal needs important skills that are missing from the catalog (for example the target language itself, \
             or its core tooling), list them in extra_skills (at most 4, short names). \
             In rationale, explain your choice to the developer in at most two sentences.",
            years = ctx.years_experience,
            known = known_list(ctx.known),
            goal = ctx.goal,
        );
        let schema = json!({
            "type": "object",
            "properties": {
                "target_ids": { "type": "array", "items": { "type": "integer" } },
                "extra_skills": { "type": "array", "items": { "type": "string" } },
                "rationale": { "type": "string" }
            },
            "required": ["target_ids", "extra_skills", "rationale"],
            "additionalProperties": false
        });
        self.ask(SYSTEM, prompt, schema, "low").await
    }

    async fn draft_path(&self, ctx: &PathContext<'_>) -> Result<PathDraft, AdvisorError> {
        let gap = ctx
            .gap
            .iter()
            .map(|g| format!("- {}", g.name))
            .collect::<Vec<_>>()
            .join("\n");
        let prompt = format!(
            "A developer with {years} years of experience knows:\n{known}\n\n\
             Goal: \"{goal}\"\n\n\
             Skills to learn, in prerequisite order:\n{gap}\n\n\
             Write exactly one step per skill. Use the skill name exactly as given in skill_name. \
             You may reorder steps only if a prerequisite still comes before what depends on it. \
             For each step give a concrete title, a description of what to do in 1–3 sentences (a small hands-on task, not \"read docs\"), \
             a realistic est_hours for this developer, and a transfer_hint naming what they can skip because of a skill they already know \
             (empty string if nothing transfers). \
             In coach_note, explain in at most two sentences why this order makes sense for them.",
            years = ctx.years_experience,
            known = known_list(ctx.known),
            goal = ctx.goal,
        );
        let schema = json!({
            "type": "object",
            "properties": {
                "steps": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "skill_name": { "type": "string" },
                            "title": { "type": "string" },
                            "description": { "type": "string" },
                            "est_hours": { "type": "number" },
                            "transfer_hint": { "type": "string" }
                        },
                        "required": ["skill_name", "title", "description", "est_hours", "transfer_hint"],
                        "additionalProperties": false
                    }
                },
                "coach_note": { "type": "string" }
            },
            "required": ["steps", "coach_note"],
            "additionalProperties": false
        });
        self.ask(SYSTEM, prompt, schema, "medium").await
    }
}
