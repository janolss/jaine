mod chat;
mod compatibility;
mod config;
mod grounded;
mod mcp;
mod ollama;
mod paths;
mod provider;
mod session_disk;
mod sessions;
mod setup;
mod tools;

#[cfg(test)]
mod integration_tests;

use crate::provider::LlmProvider;
use axum::{
    Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Json, Response},
    routing::{get, post},
};
use serde_json::{Value, json};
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
    let models = match provider::ollama(&state.config) {
        Ok(client) => client.list_models().await,
        Err(err) => Err(err),
    };
    let ollama = match models {
        Ok(models) => json!({
            "ok": models.contains(&state.config.ollama_model),
            "model": state.config.ollama_model,
            "models": models,
        }),
        Err(err) => {
            json!({ "ok": false, "model": state.config.ollama_model, "error": err.to_string() })
        }
    };
    let process = state
        .config
        .modelm8_process
        .as_ref()
        .map(|process| process.status());
    Json(json!({
        "ok": true,
        "useLlm": state.config.use_llm,
        "modelm8": state.config.modelm8_command.as_ref().map_or_else(
            || state.config.modelm8_url.clone(),
            |path| format!("stdio: {}", path.display()),
        ),
        "modelm8ProcessConnected": process.as_ref().map(|status| status.connected()),
        "modelm8Process": process,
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
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Unauthorized" })),
        )
            .into_response();
    }

    let value: Value = match serde_json::from_slice(&body) {
        Ok(p) => p,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "sessionId": "",
                    "reply": "",
                    "toolsUsed": [],
                    "error": format!("Invalid JSON: {}", e),
                })),
            )
                .into_response();
        }
    };

    let session_id = value
        .get("sessionId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let parsed: chat::ChatRequest = match serde_json::from_value(value) {
        Ok(p) => p,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "sessionId": session_id,
                    "reply": "",
                    "toolsUsed": [],
                    "error": format!("Invalid request: {}", e),
                })),
            )
                .into_response();
        }
    };

    let result = chat::handle_chat(&state.config, &parsed).await;

    if let Some(err) = &result.error
        && let Some(msg) = err.strip_prefix("__VALIDATION__:")
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "sessionId": result.session_id,
                "reply": "",
                "toolsUsed": [],
                "error": msg,
            })),
        )
            .into_response();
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

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SelectModelRequest {
    session_id: String,
    provider: String,
    model: String,
}

async fn select_model(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !auth_ok(
        headers.get("authorization").and_then(|v| v.to_str().ok()),
        &state.config.agent_token,
    ) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error": "Unauthorized"})),
        )
            .into_response();
    }
    let request: SelectModelRequest = match serde_json::from_slice(&body) {
        Ok(request) => request,
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "Invalid request"})),
            )
                .into_response();
        }
    };
    if request.session_id.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "Invalid sessionId"})),
        )
            .into_response();
    }
    let selection = sessions::ModelSelection {
        provider: request.provider,
        model: request.model,
    };
    if let Err(error) = selection.validate() {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": error}))).into_response();
    }
    let models = match provider::ollama(&state.config) {
        Ok(client) => client.list_models().await,
        Err(error) => Err(error),
    };
    match models {
        Ok(models) if !models.contains(&selection.model) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "Ollama model not available"})),
            )
                .into_response();
        }
        Err(error) => {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({"error": error.to_string()})),
            )
                .into_response();
        }
        _ => {}
    }
    if let Err(error) = sessions::set_model_selection(&request.session_id, selection.clone()) {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"error": error})),
        )
            .into_response();
    }
    Json(json!({"sessionId": request.session_id, "provider": selection.provider, "model": selection.model})).into_response()
}

fn router(config: config::Config) -> Router {
    let state = Arc::new(AppState { config });
    Router::new()
        .route("/health", get(health))
        .route("/v1/chat", post(chat_handler))
        .route("/v1/session/model", post(select_model))
        .layer(DefaultBodyLimit::max(32 * 1024))
        .layer(CorsLayer::permissive())
        .with_state(state)
}

#[tokio::main]
async fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if !args.is_empty() {
        match args.as_slice() {
            [arg] if arg == "setup" => {
                if let Err(error) = setup::run() {
                    eprintln!("jaine-agent: setup: {error}");
                    std::process::exit(1);
                }
            }
            [arg] if arg == "--help" || arg == "-h" => {
                println!(
                    "Usage: jaine-agent [setup]\n\nWithout arguments, start the agent. Use setup to create user configuration."
                );
            }
            _ => {
                eprintln!("Usage: jaine-agent [setup]");
                std::process::exit(2);
            }
        }
        return;
    }
    let mut config = config::load().unwrap_or_else(|e| {
        eprintln!("jaine-agent: config error: {}", e);
        std::process::exit(1);
    });

    match std::env::var("JAINE_PERSIST_SESSIONS").as_deref() {
        Err(std::env::VarError::NotPresent) | Ok("false") => {}
        Ok("true") => {
            let data = paths::user_directories().data.unwrap_or_else(|| {
                eprintln!("jaine-agent: session storage: OS data directory unavailable");
                std::process::exit(1);
            });
            sessions::enable_persistence(&data).unwrap_or_else(|e| {
                eprintln!("jaine-agent: session storage: {e}");
                std::process::exit(1);
            });
        }
        _ => {
            eprintln!("jaine-agent: invalid JAINE_PERSIST_SESSIONS (expected true or false)");
            std::process::exit(1);
        }
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::builder()
                .with_default_directive(tracing::level_filters::LevelFilter::INFO.into())
                .from_env_lossy(),
        )
        .init();

    if let Some(command) = &config.modelm8_command {
        let executable = std::env::current_exe().unwrap_or_else(|e| {
            eprintln!("jaine-agent: cannot locate executable: {e}");
            std::process::exit(1);
        });
        compatibility::validate_bundled(command, &executable).unwrap_or_else(|e| {
            eprintln!("jaine-agent: modelM8 compatibility error: {e}");
            std::process::exit(1);
        });
        let process = mcp::StdioManager::start(command, config.mcp_timeout_ms)
            .await
            .unwrap_or_else(|e| {
                eprintln!("jaine-agent: modelM8 startup error: {e}");
                std::process::exit(1);
            });
        config.modelm8_process = Some(Arc::new(process));
    }

    let app = router(config.clone());

    let addr = SocketAddr::from(([127, 0, 0, 1], config.port));
    let listener = tokio::net::TcpListener::bind(addr).await.expect("bind");
    let bound_addr = listener.local_addr().expect("listener address");
    tracing::info!("JAIne agent on http://{}", bound_addr);
    if let Some(command) = &config.modelm8_command {
        tracing::info!("modelM8 → stdio: {}", command.display());
    } else {
        tracing::info!("modelM8 → {}", config.modelm8_url);
    }
    tracing::info!(
        "ollama → {} model={} useLlm={}",
        config.ollama_base_url,
        config.ollama_model,
        config.use_llm
    );

    let result = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await;
    if let Some(process) = &config.modelm8_process
        && let Err(error) = process.close().await
    {
        tracing::error!("{error}");
    }
    result.expect("serve");
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .expect("install SIGTERM handler");
        tokio::select! {
            result = tokio::signal::ctrl_c() => result.expect("install Ctrl-C handler"),
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c()
        .await
        .expect("install Ctrl-C handler");
}
