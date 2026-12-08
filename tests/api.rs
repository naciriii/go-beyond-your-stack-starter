//! End-to-end through the HTTP router, with a fake Gemini server on a local port.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::body::Body;
use axum::extract::Path;
use axum::http::{HeaderMap, Request, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use http_body_util::BodyExt;
use pathwise::llm::LearningAdvisor;
use pathwise::llm::gemini::{GeminiAdvisor, GeminiConfig};
use pathwise::planner::Planner;
use pathwise::routes::{AppState, router};
use pathwise::skills::SkillGraph;
use serde_json::{Value, json};
use tower::ServiceExt;

/// Answers like `generateContent`: a thought part, then the JSON answer.
/// The first call fails with 503 to exercise the retry.
async fn fake_gemini() -> (String, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let app = Router::new().route(
        "/v1beta/models/{*rest}",
        post(move |Path(rest): Path<String>, headers: HeaderMap, Json(body): Json<Value>| {
            let counter = counter.clone();
            async move {
                assert_eq!(rest, "gemini-test:generateContent");
                assert_eq!(headers["x-goog-api-key"], "test");
                if counter.fetch_add(1, Ordering::SeqCst) == 0 {
                    return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"error": {"code": 503}})));
                }
                assert!(body["generationConfig"]["responseJsonSchema"].is_object());
                let prompt = body["contents"][0]["parts"][0]["text"].as_str().unwrap_or_default();
                let answer = if prompt.contains("Skill catalog") {
                    json!({"target_ids": [52, 13], "extra_skills": ["Go modules"], "rationale": "Go plus Docker for backend work."})
                } else {
                    json!({"steps": [
                        {"skill_name": "Golang", "title": "Go for TypeScript devs", "description": "Port a small TS CLI to Go.", "est_hours": 14, "transfer_hint": "Skip programming basics."},
                        {"skill_name": "Docker", "title": "Ship it in a container", "description": "Write a multi-stage Dockerfile.", "est_hours": 4, "transfer_hint": ""},
                        {"skill_name": "Go modules", "title": "Modules and deps", "description": "Publish a module.", "est_hours": 2, "transfer_hint": ""}
                    ], "coach_note": "Language first, then packaging."})
                };
                (StatusCode::OK, Json(json!({
                    "candidates": [{
                        "content": {"role": "model", "parts": [
                            {"text": "thinking about it", "thought": true},
                            {"text": answer.to_string()}
                        ]},
                        "finishReason": "STOP"
                    }]
                })))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}/v1beta"), calls)
}

fn gemini(base_url: String) -> Arc<dyn LearningAdvisor> {
    Arc::new(
        GeminiAdvisor::new(GeminiConfig {
            api_key: "test".into(),
            model: "gemini-test".into(),
            base_url,
            timeout: Duration::from_secs(2),
        })
        .unwrap(),
    )
}

async fn app(advisor: Option<Arc<dyn LearningAdvisor>>) -> Router {
    let pool = pathwise::db::connect("sqlite::memory:").await.unwrap();
    router(AppState {
        pool,
        planner: Planner::new(Arc::new(SkillGraph::bundled()), advisor),
    })
}

async fn call(app: &Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn new_profile() -> Value {
    json!({
        "name": "Sam",
        "years_experience": 6,
        "goal": "I want to build backend services in Go",
        "skills": [{"name": "TypeScript", "level": "expert"}, {"name": "React", "level": "intermediate"}]
    })
}

fn names(v: &Value, key: &str, field: &str) -> Vec<String> {
    v[key]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i[field].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn full_flow_with_ai() {
    let (url, calls) = fake_gemini().await;
    let app = app(Some(gemini(url))).await;

    let (status, view) = call(&app, "POST", "/api/profiles", Some(new_profile())).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(view["ai"][0]["mode"], "ai", "AI answered after one retry");
    assert_eq!(
        names(&view, "gap", "name"),
        vec!["Golang", "Docker", "Go modules"]
    );
    let id = view["profile"]["id"].as_i64().unwrap();

    let (_, view) = call(&app, "POST", &format!("/api/profiles/{id}/path"), None).await;
    assert_eq!(view["steps"].as_array().unwrap().len(), 3);
    assert_eq!(view["steps"][0]["source"], "ai");
    assert_eq!(view["progress"]["next"]["skill_name"], "Golang");
    assert!(calls.load(Ordering::SeqCst) >= 3);

    // Finish step 1, swap Docker for Kubernetes, re-plan.
    let step1 = view["steps"][0]["id"].as_i64().unwrap();
    let (_, view) = call(&app, "POST", &format!("/api/steps/{step1}/done"), None).await;
    assert_eq!(view["progress"]["done_steps"], 1);
    assert_eq!(view["progress"]["next"]["skill_name"], "Docker");

    call(
        &app,
        "DELETE",
        &format!("/api/profiles/{id}/gap/Docker"),
        None,
    )
    .await;
    let (_, view) = call(
        &app,
        "POST",
        &format!("/api/profiles/{id}/gap"),
        Some(json!({"name": "k8s"})),
    )
    .await;
    assert!(names(&view, "gap", "name").contains(&"Kubernetes".to_string()));

    let (_, view) = call(&app, "POST", &format!("/api/profiles/{id}/path"), None).await;
    assert_eq!(view["diff"]["kept_done"], json!(["Golang"]));
    assert_eq!(view["diff"]["removed"], json!(["Docker"]));
    assert_eq!(view["diff"]["added"], json!(["Kubernetes"]));
    let steps = names(&view, "steps", "skill_name");
    assert_eq!(steps[0], "Golang", "completed step kept first");
    assert!(!steps.contains(&"Docker".to_string()));
    assert!(
        steps.contains(&"Kubernetes".to_string()),
        "filled offline, AI did not mention it"
    );
}

#[tokio::test]
async fn unreachable_ai_still_gives_a_path() {
    let app = app(Some(gemini("http://127.0.0.1:9".into()))).await;
    let (status, view) = call(&app, "POST", "/api/profiles", Some(new_profile())).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(view["ai"][0]["mode"], "fallback");
    assert!(names(&view, "gap", "name").contains(&"Golang".to_string()));
    let id = view["profile"]["id"].as_i64().unwrap();

    let (_, view) = call(&app, "POST", &format!("/api/profiles/{id}/path"), None).await;
    assert!(!view["steps"].as_array().unwrap().is_empty());
    assert!(
        view["ai"]
            .as_array()
            .unwrap()
            .iter()
            .all(|n| n["mode"] == "fallback")
    );
}

#[tokio::test]
async fn bad_input_is_rejected() {
    let app = app(None).await;
    let mut p = new_profile();
    p["goal"] = json!("  ");
    let (status, body) = call(&app, "POST", "/api/profiles", Some(p)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"], "goal must not be empty");
    let (status, _) = call(&app, "GET", "/api/profiles/999", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
