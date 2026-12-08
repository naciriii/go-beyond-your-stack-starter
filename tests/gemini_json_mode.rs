//! When Gemini rejects `responseJsonSchema` with a 400, the client switches to
//! plain JSON mode (schema in the prompt) and stays there.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use pathwise::llm::gemini::{GeminiAdvisor, GeminiConfig};
use pathwise::llm::{GoalContext, LearningAdvisor};
use pathwise::skills::SkillGraph;
use serde_json::{Value, json};

#[tokio::test]
async fn schema_rejection_switches_to_plain_json() {
    let log: Arc<Mutex<Vec<bool>>> = Arc::default();
    let seen = log.clone();
    let app = Router::new().route(
        "/v1beta/models/{*rest}",
        post(move |Json(body): Json<Value>| {
            let seen = seen.clone();
            async move {
                let with_schema = body["generationConfig"]["responseJsonSchema"].is_object();
                seen.lock().unwrap().push(with_schema);
                if with_schema {
                    return (StatusCode::BAD_REQUEST, Json(json!({"error": {"message": "unsupported"}})));
                }
                let system = body["systemInstruction"]["parts"][0]["text"].as_str().unwrap_or_default();
                assert!(system.contains("JSON Schema"), "schema moved into the prompt");
                let answer = r#"```json
{"target_ids": [52], "extra_skills": [], "rationale": "Go first."}
```"#;
                (StatusCode::OK, Json(json!({
                    "candidates": [{"content": {"parts": [{"text": answer}]}, "finishReason": "STOP"}]
                })))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let advisor = GeminiAdvisor::new(GeminiConfig {
        api_key: "test".into(),
        model: "gemini-test".into(),
        base_url: format!("http://{addr}/v1beta"),
        timeout: Duration::from_secs(2),
    })
    .unwrap();
    let graph = SkillGraph::bundled();
    let ctx = GoalContext {
        goal: "learn Go",
        years_experience: 3,
        known: &[],
        catalog: graph.all(),
    };

    assert_eq!(advisor.map_goal(&ctx).await.unwrap().target_ids, vec![52]);
    assert_eq!(advisor.map_goal(&ctx).await.unwrap().target_ids, vec![52]);
    // Schema tried once (400, not retried), then plain JSON for both calls.
    assert_eq!(*log.lock().unwrap(), vec![true, false, false]);
}
