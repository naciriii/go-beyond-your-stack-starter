//! Google Gemini API (`generateContent`) over raw HTTP.
//! Answers are requested as JSON matching a schema and parsed into typed structs.
//!
//! If the API rejects the schema with a 400 (schema support varies by model),
//! the call is repeated once in plain JSON mode with the schema in the prompt,
//! and later calls go straight to JSON mode. Either way the planner validates
//! the answer.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::llm::{AdvisorError, GoalContext, GoalMapping, LearningAdvisor, PathContext, PathDraft};
use crate::profile::KnownSkill;

pub const DEFAULT_BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta";
pub const DEFAULT_MODEL: &str = "gemini-flash-latest";
const RETRY_BACKOFF: Duration = Duration::from_millis(800);

/// An API key that never shows up in `Debug` or `Display` output.
#[derive(Clone)]
pub struct ApiKey(String);

impl ApiKey {
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl From<String> for ApiKey {
    fn from(key: String) -> Self {
        Self(key)
    }
}

impl From<&str> for ApiKey {
    fn from(key: &str) -> Self {
        Self(key.to_owned())
    }
}

impl std::fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[redacted]")
    }
}

#[derive(Debug, Clone)]
pub struct GeminiConfig {
    pub api_key: ApiKey,
    pub model: String,
    pub base_url: String,
    pub timeout: Duration,
}

pub struct GeminiAdvisor {
    http: reqwest::Client,
    config: GeminiConfig,
    /// Set once the API rejects `responseJsonSchema`, so later calls skip it.
    schema_unsupported: AtomicBool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GenerateResponse {
    #[serde(default)]
    candidates: Vec<Candidate>,
    prompt_feedback: Option<PromptFeedback>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PromptFeedback {
    block_reason: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Candidate {
    content: Option<Content>,
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct Content {
    #[serde(default)]
    parts: Vec<Part>,
}

#[derive(Deserialize)]
struct Part {
    text: Option<String>,
    /// Thinking models return their reasoning as parts marked `thought`.
    #[serde(default)]
    thought: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum JsonMode {
    Schema,
    Plain,
}

impl GeminiAdvisor {
    pub fn new(config: GeminiConfig) -> Result<Self, reqwest::Error> {
        let http = reqwest::Client::builder().timeout(config.timeout).build()?;
        Ok(Self {
            http,
            config,
            schema_unsupported: AtomicBool::new(false),
        })
    }

    fn body(prompt: &str, schema: &Value, mode: JsonMode) -> Value {
        let (system, generation_config) = match mode {
            JsonMode::Schema => (
                SYSTEM.to_string(),
                json!({ "responseMimeType": "application/json", "responseJsonSchema": schema }),
            ),
            JsonMode::Plain => (
                format!("{SYSTEM}\nThe JSON must match this JSON Schema exactly:\n{schema}"),
                json!({ "responseMimeType": "application/json" }),
            ),
        };
        json!({
            "systemInstruction": { "parts": [{ "text": system }] },
            "contents": [{ "role": "user", "parts": [{ "text": prompt }] }],
            "generationConfig": generation_config
        })
    }

    async fn ask<T: DeserializeOwned>(
        &self,
        prompt: String,
        schema: Value,
    ) -> Result<T, AdvisorError> {
        if !self.schema_unsupported.load(Ordering::Relaxed) {
            let body = Self::body(&prompt, &schema, JsonMode::Schema);
            match self.send_with_retry(&body).await {
                Err(AdvisorError::Status { status: 400, body }) => {
                    tracing::warn!(%body, "Gemini rejected the JSON schema, switching to plain JSON mode");
                    self.schema_unsupported.store(true, Ordering::Relaxed);
                }
                other => return other,
            }
        }
        let body = Self::body(&prompt, &schema, JsonMode::Plain);
        self.send_with_retry(&body).await
    }

    /// One call with a single retry on transient failures (429, 5xx, network).
    async fn send_with_retry<T: DeserializeOwned>(&self, body: &Value) -> Result<T, AdvisorError> {
        match self.send(body).await {
            Err(e) if e.is_retryable() => {
                tracing::warn!(error = %e, "Gemini call failed, retrying once");
                tokio::time::sleep(RETRY_BACKOFF).await;
                self.send(body).await
            }
            other => other,
        }
    }

    async fn send<T: DeserializeOwned>(&self, body: &Value) -> Result<T, AdvisorError> {
        let url = format!(
            "{}/models/{}:generateContent",
            self.config.base_url.trim_end_matches('/'),
            self.config.model
        );
        let response = self
            .http
            .post(url)
            .header("x-goog-api-key", self.config.api_key.expose())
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

        let reply: GenerateResponse = response.json().await?;
        if reply.prompt_feedback.and_then(|f| f.block_reason).is_some() {
            return Err(AdvisorError::Refused);
        }
        let candidate = reply
            .candidates
            .into_iter()
            .next()
            .ok_or_else(|| AdvisorError::InvalidOutput("no candidates".into()))?;
        match candidate.finish_reason.as_deref() {
            Some("SAFETY" | "RECITATION" | "PROHIBITED_CONTENT" | "BLOCKLIST" | "SPII") => {
                return Err(AdvisorError::Refused);
            }
            Some("MAX_TOKENS") => return Err(AdvisorError::Truncated),
            _ => {}
        }
        let text: String = candidate
            .content
            .map(|c| c.parts)
            .unwrap_or_default()
            .into_iter()
            .filter(|p| !p.thought)
            .filter_map(|p| p.text)
            .collect();
        if text.trim().is_empty() {
            return Err(AdvisorError::InvalidOutput("empty answer".into()));
        }
        parse_json(&text)
    }
}

/// Parses a JSON answer, tolerating a Markdown code fence around it.
fn parse_json<T: DeserializeOwned>(text: &str) -> Result<T, AdvisorError> {
    let trimmed = text.trim();
    let body = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .and_then(|s| s.strip_suffix("```"))
        .unwrap_or(trimmed);
    serde_json::from_str(body.trim()).map_err(|e| AdvisorError::InvalidOutput(e.to_string()))
}

fn truncate(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

fn known_list(known: &[KnownSkill]) -> String {
    if known.is_empty() {
        return "(none)".into();
    }
    known
        .iter()
        .map(|k| {
            let level = serde_json::to_value(k.level).unwrap_or_default();
            format!("- {} ({})", k.name, level.as_str().unwrap_or(""))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

const SYSTEM: &str = "You are Pathwise, a senior engineer who mentors developers moving to a new stack. \
You are practical and honest about effort. You reuse what the developer already knows to skip material, \
and you say so explicitly. Answer only with JSON that matches the given schema.";

#[async_trait]
impl LearningAdvisor for GeminiAdvisor {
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
        self.ask(prompt, schema).await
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
        self.ask(prompt, schema).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_key_is_redacted_in_debug_output() {
        let config = GeminiConfig {
            api_key: "secret-key-123".into(),
            model: "m".into(),
            base_url: "u".into(),
            timeout: Duration::from_secs(1),
        };
        let printed = format!("{config:?}");
        assert!(!printed.contains("secret-key-123"));
        assert!(printed.contains("[redacted]"));
    }

    #[test]
    fn parses_fenced_json() {
        let m: GoalMapping = parse_json(
            "```json\n{\"target_ids\":[52],\"extra_skills\":[],\"rationale\":\"x\"}\n```",
        )
        .unwrap();
        assert_eq!(m.target_ids, vec![52]);
        assert!(parse_json::<GoalMapping>("not json").is_err());
    }
}
