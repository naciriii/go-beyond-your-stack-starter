use std::env;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use pathwise::llm::LearningAdvisor;
use pathwise::llm::gemini::{self, GeminiAdvisor, GeminiConfig};
use pathwise::planner::Planner;
use pathwise::routes::{AppState, router};
use pathwise::skills::SkillGraph;
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;

/// `LLM_MODE=fail` points the client at an address where nothing listens, so the
/// real failure path (timeout, retry, fallback) can be shown on demand.
const UNREACHABLE: &str = "http://127.0.0.1:9";

fn var_or(name: &str, default: &str) -> String {
    env::var(name)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| default.to_string())
}

fn advisor_from_env() -> anyhow::Result<Option<Arc<dyn LearningAdvisor>>> {
    let mode = env::var("LLM_MODE").unwrap_or_default();
    if mode == "off" {
        return Ok(None);
    }
    let api_key = env::var("GEMINI_API_KEY").unwrap_or_default();
    if api_key.is_empty() && mode != "fail" {
        tracing::warn!("GEMINI_API_KEY not set: AI features are off");
        return Ok(None);
    }
    let base_url = if mode == "fail" {
        UNREACHABLE.to_string()
    } else {
        var_or("GEMINI_BASE_URL", gemini::DEFAULT_BASE_URL)
    };
    let config = GeminiConfig {
        api_key: api_key.into(),
        model: var_or("GEMINI_MODEL", gemini::DEFAULT_MODEL),
        base_url,
        timeout: Duration::from_secs(
            env::var("LLM_TIMEOUT_SECS")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(60),
        ),
    };
    tracing::info!(model = %config.model, base_url = %config.base_url, "AI advisor enabled");
    Ok(Some(Arc::new(GeminiAdvisor::new(config)?)))
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "pathwise=info,tower_http=info".into()),
        )
        .init();

    let db_url = env::var("DATABASE_URL").unwrap_or_else(|_| "sqlite://pathwise.db".into());
    let pool = pathwise::db::connect(&db_url)
        .await
        .context("opening database")?;
    let planner = Planner::new(Arc::new(SkillGraph::bundled()), advisor_from_env()?);
    let app = router(AppState { pool, planner }).layer(TraceLayer::new_for_http());

    let addr = env::var("BIND").unwrap_or_else(|_| "127.0.0.1:3000".into());
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .with_context(|| format!("binding {addr}"))?;
    tracing::info!(%addr, "Pathwise listening");
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            if let Err(error) = tokio::signal::ctrl_c().await {
                tracing::error!(%error, "cannot listen for Ctrl-C, shutting down");
            }
        })
        .await?;
    Ok(())
}
