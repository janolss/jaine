//! Synthetic feasibility probe, not a production provider or a real CLI test.

use super::{fixture, run, sessions};
use crate::provider::{LlmProvider, Message, ProviderError, ProviderErrorKind};
use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[derive(Debug)]
struct ProbeError;

impl std::fmt::Display for ProbeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("synthetic probe failed")
    }
}

impl ProviderError for ProbeError {
    fn kind(&self) -> ProviderErrorKind {
        ProviderErrorKind::Other
    }
}

struct TextPlanner(super::Config);

impl LlmProvider for TextPlanner {
    type Error = ProbeError;

    async fn list_models(&self) -> Result<Vec<String>, Self::Error> {
        Ok(vec!["synthetic-model".into()])
    }

    async fn send(&self, messages: &[Message], tools: &Value) -> Result<Message, Self::Error> {
        if let Some(result) = messages.last().filter(|message| message.role == "tool") {
            let user = messages
                .iter()
                .find(|message| message.role == "user")
                .unwrap();
            if user.content == "synthetic allowed" {
                assert!(result.content.contains("synthetic repository"));
            } else {
                assert!(result.content.contains("Unknown tool"));
            }
        }
        let prompt = format!(
            "synthetic-host-loop:{}",
            json!({"messages": messages, "tools": tools})
        );
        let response = run(&self.0, &prompt, vec![])
            .await
            .map_err(|_| ProbeError)?;
        serde_json::from_str(&response).map_err(|_| ProbeError)
    }
}

async fn mcp(State(calls): State<Arc<AtomicUsize>>, Json(body): Json<Value>) -> Response {
    if body["method"] == "notifications/initialized" {
        return StatusCode::ACCEPTED.into_response();
    }
    let result = match body["method"].as_str().unwrap_or_default() {
        "initialize" => json!({
            "protocolVersion": "2025-11-25",
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "synthetic-modelm8", "version": "1"}
        }),
        "tools/call" => {
            calls.fetch_add(1, Ordering::SeqCst);
            assert_eq!(body["params"]["name"], "list_repositories");
            json!({"content": [{"type": "text", "text": "synthetic repository"}]})
        }
        _ => json!({}),
    };
    Json(json!({"jsonrpc": "2.0", "id": body["id"], "result": result})).into_response()
}

#[tokio::test]
async fn synthetic_sdk_text_plan_uses_existing_host_tool_gate() {
    let calls = Arc::new(AtomicUsize::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = Router::new()
        .route("/mcp", post(mcp))
        .with_state(calls.clone());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let copilot = fixture();
    let mut config = super::api_state(copilot.clone()).config.clone();
    config.modelm8_url = format!("http://{address}/mcp");
    config.mcp_timeout_ms = 5000;
    config.modelm8_process = None;
    config.ollama_model = "synthetic-model".into();
    config.max_tool_rounds = 2;
    let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let provider = TextPlanner(copilot.clone());

    for (prompt, expected_calls) in [("synthetic allowed", 1), ("synthetic forbidden", 1)] {
        let id = uuid::Uuid::new_v4().to_string();
        let lease = sessions::bind_chat(&id, repo).unwrap();
        let request: crate::chat::ChatRequest = serde_json::from_value(json!({
            "sessionId": id, "message": prompt, "context": {"repositoryId": repo}
        }))
        .unwrap();
        let response =
            crate::chat::handle_chat_with_provider(&config, &request, &id, &provider, None)
                .await
                .unwrap();
        assert_eq!(response.reply, "synthetic final answer");
        assert_eq!(calls.load(Ordering::SeqCst), expected_calls);
        let receipt: Value =
            serde_json::from_slice(&std::fs::read(copilot.state.join("receipt.json")).unwrap())
                .unwrap();
        let create = receipt
            .as_array()
            .unwrap()
            .iter()
            .find(|request| request["method"] == "session.create")
            .unwrap();
        assert_eq!(create["params"]["tools"]["availableTools"], json!([]));
        assert!(create["params"]["tools"]["definitions"].is_null());
        assert!(!receipt.to_string().contains("synthetic-token"));
        assert_eq!(
            response.tools_used,
            vec![if prompt == "synthetic allowed" {
                "list_repositories"
            } else {
                "delete_model"
            }]
        );
        drop(lease);
        sessions::clear_session(&id).unwrap();
    }
    for prompt in ["synthetic foreign repo", "synthetic malformed"] {
        let id = uuid::Uuid::new_v4().to_string();
        let lease = sessions::bind_chat(&id, repo).unwrap();
        let request: crate::chat::ChatRequest = serde_json::from_value(json!({
            "sessionId": id, "message": prompt, "context": {"repositoryId": repo}
        }))
        .unwrap();
        assert!(
            crate::chat::handle_chat_with_provider(&config, &request, &id, &provider, None)
                .await
                .is_err()
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        drop(lease);
        sessions::clear_session(&id).unwrap();
    }
    server.abort();
    std::fs::remove_dir_all(copilot.state).unwrap();
}

#[tokio::test]
async fn experimental_grounded_web_flow_uses_modelm8_and_fails_closed() {
    let calls = Arc::new(AtomicUsize::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = Router::new()
        .route("/mcp", post(mcp))
        .with_state(calls.clone());
    let mcp_server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let mut copilot = fixture();
    let mut config = super::api_state(copilot.clone()).config.clone();
    config.modelm8_url = format!("http://{address}/mcp");
    config.mcp_timeout_ms = 5000;
    config.source_grounded = false;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = crate::router(config.clone());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let create = json!({"repositoryId": repo, "model": "synthetic-model",
        "authMode": "server", "provider": "copilot-2c8-grounded"});
    let response = client
        .post(format!("{base}/v1/copilot/sessions"))
        .bearer_auth("agent-secret")
        .json(&create)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
    server.abort();

    copilot.grounded_2c8 = true;
    config.copilot = Some(copilot.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = crate::router(config.clone());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let response = client
        .post(format!("{base}/v1/copilot/sessions"))
        .bearer_auth("agent-secret")
        .json(&create)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::CREATED);
    let session: Value = response.json().await.unwrap();
    assert_eq!(session["provider"], "copilot-2c8-grounded");
    let id = session["sessionId"].as_str().unwrap();
    let send = |message: &str, provider: &str| {
        json!({"sessionId": id, "message": message,
        "expectedProvider": provider, "context": {"repositoryId": repo}})
    };
    for (message, provider, success) in [
        ("synthetic list", "copilot-2c8-grounded", true),
        ("synthetic forbidden plan", "copilot-2c8-grounded", false),
        ("synthetic malformed plan", "copilot-2c8-grounded", false),
        ("synthetic-token", "copilot-2c8-grounded", false),
        ("agent-secret", "copilot-2c8-grounded", false),
        ("synthetic list", "copilot-chat-only", false),
    ] {
        let response = client
            .post(format!("{base}/v1/chat"))
            .bearer_auth("agent-secret")
            .json(&send(message, provider))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().is_success(), success);
        if success {
            let body: Value = response.json().await.unwrap();
            assert!(
                body["reply"]
                    .as_str()
                    .unwrap()
                    .contains("synthetic repository")
            );
            assert_eq!(body["toolsUsed"], json!(["list_repositories"]));
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
    let mut gated_config = config;
    gated_config.modelm8_process = Some(Arc::new(crate::mcp::StdioManager::pending_web_key()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gated_base = format!("http://{}", listener.local_addr().unwrap());
    let gated_server = tokio::spawn(async move {
        axum::serve(listener, crate::router(gated_config))
            .await
            .unwrap()
    });
    let response = client
        .post(format!("{gated_base}/v1/chat"))
        .bearer_auth("agent-secret")
        .json(&send("synthetic list", "copilot-2c8-grounded"))
        .send()
        .await
        .unwrap();
    assert!(!response.status().is_success());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    gated_server.abort();
    let receipt: Value =
        serde_json::from_slice(&std::fs::read(copilot.state.join("receipt.json")).unwrap())
            .unwrap();
    assert!(!receipt.to_string().contains("synthetic-token"));
    sessions::clear_session(id).unwrap();
    server.abort();
    mcp_server.abort();
    std::fs::remove_dir_all(copilot.state).unwrap();
}
