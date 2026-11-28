mod chat;
mod config;
mod grounded;
mod mcp;
mod ollama;
mod sessions;
mod tools;

#[cfg(test)]
mod integration_tests;

use axum::{
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Json, Response},
    routing::{get, post},
    Router,
};
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::Arc;
use tower_http::cors::CorsLayer;

#[derive(Clone)]
struct AppState {
    config: config::Config,
}

fn auth_ok(header: Option<&str>, token: &str) -> bool {
    match header {
        Some(h) => h == format!("Bearer {}", token),
        None => false,
    }
}

async fn health(State(state): State<Arc<AppState>>) -> Json<Value> {
    let models = match ollama::OllamaClient::new(&state.config) {
        Ok(client) => client.list_models().await,
        Err(err) => Err(err),
    };
    let ollama = match models {
        Ok(models) => json!({
            "ok": models.contains(&state.config.ollama_model),
            "model": state.config.ollama_model,
            "models": models,
        }),
        Err(err) => json!({ "ok": false, "model": state.config.ollama_model, "error": err.to_string() }),
    };
    Json(json!({
        "ok": true,
        "useLlm": state.config.use_llm,
        "modelm8": state.config.modelm8_url,
        "ollama": ollama,
    }))
}

async fn chat_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let auth = headers.get("authorization").and_then(|v| v.to_str().ok());
    if !auth_ok(auth, &state.config.agent_token) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Unauthorized" }))).into_response();
    }

    let value: Value = match serde_json::from_slice(&body) {
        Ok(p) => p,
        Err(e) => {
            return (StatusCode::BAD_REQUEST, Json(json!({
                "sessionId": "",
                "reply": "",
                "toolsUsed": [],
                "error": format!("Invalid JSON: {}", e),
            }))).into_response();
        }
    };

    let session_id = value.get("sessionId").and_then(Value::as_str).unwrap_or("").to_string();
    let parsed: chat::ChatRequest = match serde_json::from_value(value) {
        Ok(p) => p,
        Err(e) => {
            return (StatusCode::BAD_REQUEST, Json(json!({
                "sessionId": session_id,
                "reply": "",
                "toolsUsed": [],
                "error": format!("Invalid request: {}", e),
            }))).into_response();
        }
    };

    let result = chat::handle_chat(&state.config, &parsed).await;

    // Validation failures map to 400 (same as the Node agent's zod path).
    if let Some(err) = &result.error
        && let Some(msg) = err.strip_prefix("__VALIDATION__:")
    {
        return (StatusCode::BAD_REQUEST, Json(json!({
            "sessionId": result.session_id,
            "reply": "",
            "toolsUsed": [],
            "error": msg,
        }))).into_response();
    }

    let body = json!({
        "sessionId": result.session_id,
        "reply": result.reply,
        "toolsUsed": result.tools_used,
        "error": result.error,
    });

    if result.error.is_some() {
        return (StatusCode::SERVICE_UNAVAILABLE, Json(body)).into_response();
    }

    Json(body).into_response()
}

fn router(config: config::Config) -> Router {
    let state = Arc::new(AppState { config });
    Router::new()
        .route("/health", get(health))
        .route("/v1/chat", post(chat_handler))
        .layer(DefaultBodyLimit::max(32 * 1024))
        .layer(CorsLayer::permissive())
        .with_state(state)
}

#[tokio::main]
async fn main() {
    let config = config::load().unwrap_or_else(|e| {
        eprintln!("jaine-agent: config error: {}", e);
        std::process::exit(1);
    });

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::builder()
                .with_default_directive(tracing::level_filters::LevelFilter::INFO.into())
                .from_env_lossy(),
        )
        .init();

    let app = router(config.clone());

    let addr = SocketAddr::from(([127, 0, 0, 1], config.port));
    let listener = tokio::net::TcpListener::bind(addr).await.expect("bind");
    let bound_addr = listener.local_addr().expect("listener address");
    tracing::info!("JAIne agent on http://{}", bound_addr);
    tracing::info!("modelM8 → {}", config.modelm8_url);
    tracing::info!("ollama → {} model={} useLlm={}", config.ollama_base_url, config.ollama_model, config.use_llm);

    axum::serve(listener, app).await.expect("serve");
}
