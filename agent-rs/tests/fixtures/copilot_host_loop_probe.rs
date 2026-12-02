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
            if user.content.ends_with("synthetic allowed") {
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
        "tools/list" => {
            let mut catalog: Vec<Value> = (0..120)
                .map(|index| json!({"name": format!("synthetic_tool_{index}"),
                    "description": "synthetic schema description ".repeat(30),
                    "inputSchema": {"type": "object", "properties": {"repositoryId": {"type": "string"}}}}))
                .collect();
            for name in [
                "list_repositories",
                "lock_write_repository",
                "create_process_model",
                "delete_model",
            ] {
                catalog.push(json!({"name": name, "description": "synthetic",
                    "inputSchema": {"type": "object", "properties": {"repositoryId": {"type": "string"}}}}));
            }
            json!({"tools": catalog})
        }
        "tools/call" => {
            let count = calls.fetch_add(1, Ordering::SeqCst);
            if count >= 100 {
                return Json(json!({"jsonrpc": "2.0", "id": body["id"],
                    "error": {"code": -32000, "message": "synthetic-private-modelm8-error"}}))
                .into_response();
            }
            let name = body["params"]["name"].as_str().unwrap();
            let text = match name {
                "list_repositories" => "synthetic repository",
                "lock_write_repository" => {
                    assert_eq!(
                        body["params"]["arguments"]["repositoryId"],
                        "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"
                    );
                    "synthetic locked"
                }
                "create_process_model" => {
                    assert_eq!(
                        body["params"]["arguments"]["repositoryId"],
                        "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"
                    );
                    calls.fetch_add(10, Ordering::SeqCst);
                    "synthetic created"
                }
                _ => panic!("unexpected synthetic tool"),
            };
            json!({"content": [{"type": "text", "text": text}]})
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
        let response = crate::chat::handle_chat_with_provider(
            &config,
            &request,
            &id,
            "synthetic-model",
            &provider,
            None,
        )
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
            crate::chat::handle_chat_with_provider(
                &config,
                &request,
                &id,
                "synthetic-model",
                &provider,
                None,
            )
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
async fn grounded_copilot_source_turn_uses_bound_project_without_tools() {
    let mut copilot = fixture();
    copilot.grounded_2c8 = true;
    let config = super::api_state(copilot.clone()).config.clone();
    let root = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("jaine-copilot-source-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    let data = root.join("Data");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = crate::router_with_project_data(config, Some(data.clone()));
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let response = client
        .post(format!("{base}/v1/projects"))
        .bearer_auth("agent-secret")
        .json(&json!({"name": "Synthetic"}))
        .send()
        .await
        .unwrap();
    let status = response.status();
    let project: Value = response.json().await.unwrap();
    assert_eq!(status, StatusCode::CREATED, "{project}");
    let project_id = project["id"].as_str().unwrap();
    let source_id = uuid::Uuid::new_v4().to_string();
    assert_eq!(
        client
            .put(format!(
                "{base}/v1/projects/{project_id}/sources/{source_id}"
            ))
            .bearer_auth("agent-secret")
            .body("synthetic private source")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let id = sessions::create_copilot_session_with_provider(
        repo,
        "synthetic-model",
        sessions::ProviderBinding::Server(copilot.identity()),
        "copilot-2c8-grounded",
    )
    .unwrap();
    assert_eq!(
        client
            .post(format!("{base}/v1/session/project"))
            .bearer_auth("agent-secret")
            .json(&json!({"sessionId": id, "projectId": project_id}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let request = json!({"sessionId": id, "message": "summarize", "expectedProvider": "copilot-2c8-grounded",
        "context": {"repositoryId": repo}, "projectSource": {"projectId": project_id, "sourceId": source_id}});
    let response = client
        .post(format!("{base}/v1/chat"))
        .bearer_auth("agent-secret")
        .json(&request)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["reply"], "synthetic source answer");
    assert_eq!(body["toolsUsed"], json!([]));
    let receipt = std::fs::read_to_string(copilot.state.join("receipt.json")).unwrap();
    assert!(receipt.contains("synthetic private source"));
    assert!(
        !sessions::get_session_turns(&id)
            .unwrap()
            .iter()
            .any(|turn| turn.content.contains("synthetic private source"))
    );

    let mut wrong = request.clone();
    wrong["projectSource"]["projectId"] = json!(uuid::Uuid::new_v4().to_string());
    assert_eq!(
        client
            .post(format!("{base}/v1/chat"))
            .bearer_auth("agent-secret")
            .json(&wrong)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    sessions::clear_session(&id).unwrap();
    server.abort();
    std::fs::remove_dir_all(root).unwrap();
    std::fs::remove_dir_all(copilot.state).unwrap();
}

#[tokio::test]
async fn grounded_copilot_uses_normal_tool_policy_and_fails_closed() {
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
    config.max_tool_rounds = 6;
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
    copilot.timeout = std::time::Duration::from_secs(15);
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
    for (message, provider, expected) in [
        ("synthetic list", "copilot-2c8-grounded", None),
        (
            "synthetic forbidden plan",
            "copilot-2c8-grounded",
            Some("planner_invalid"),
        ),
        (
            "synthetic malformed plan",
            "copilot-2c8-grounded",
            Some("planner_invalid"),
        ),
        (
            "synthetic-token",
            "copilot-2c8-grounded",
            Some("safety_blocked"),
        ),
        (
            "agent-secret",
            "copilot-2c8-grounded",
            Some("safety_blocked"),
        ),
        (
            "synthetic response secret",
            "copilot-2c8-grounded",
            Some("safety_blocked"),
        ),
        (
            "synthetic planner failure",
            "copilot-2c8-grounded",
            Some("planner_failed"),
        ),
        (
            "synthetic planner timeout",
            "copilot-2c8-grounded",
            Some("planner_timeout"),
        ),
    ] {
        let response = client
            .post(format!("{base}/v1/chat"))
            .bearer_auth("agent-secret")
            .json(&send(message, provider))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().is_success(), expected.is_none());
        let body: Value = response.json().await.unwrap();
        if let Some(expected) = expected {
            assert_eq!(body["errorCode"], expected);
            let serialized = body.to_string();
            for secret in [
                "synthetic-token",
                "agent-secret",
                "synthetic-private-sdk-error",
            ] {
                assert!(!serialized.contains(secret));
            }
        } else {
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
    let response = client
        .post(format!("{base}/v1/chat"))
        .bearer_auth("agent-secret")
        .json(&send("synthetic list", "copilot-chat-only"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::CONFLICT);
    let response = client
        .post(format!("{base}/v1/chat"))
        .bearer_auth("agent-secret")
        .json(&send("synthetic write", "copilot-2c8-grounded"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["errorCode"], "planner_invalid");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    calls.store(100, Ordering::SeqCst);
    let response = client
        .post(format!("{base}/v1/chat"))
        .bearer_auth("agent-secret")
        .json(&send("synthetic list", "copilot-2c8-grounded"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
    let body: Value = response.json().await.unwrap();
    assert!(!body.to_string().contains("synthetic-private-modelm8-error"));
    assert_eq!(body["errorCode"], "modelm8");
    assert_eq!(calls.load(Ordering::SeqCst), 101);
    let mut missing_runtime = config.clone();
    missing_runtime.copilot.as_mut().unwrap().cli = copilot.state.join("missing-cli");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let missing_base = format!("http://{}", listener.local_addr().unwrap());
    let missing_server = tokio::spawn(async move {
        axum::serve(listener, crate::router(missing_runtime))
            .await
            .unwrap()
    });
    let response = client
        .post(format!("{missing_base}/v1/chat"))
        .bearer_auth("agent-secret")
        .json(&send("synthetic list", "copilot-2c8-grounded"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["errorCode"], "planner_unavailable");
    assert!(!body.to_string().contains("missing-cli"));
    missing_server.abort();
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
    assert_eq!(calls.load(Ordering::SeqCst), 101);
    gated_server.abort();
    calls.store(0, Ordering::SeqCst);
    let mut source_config = super::api_state(copilot.clone()).config.clone();
    source_config.modelm8_url = format!("http://{address}/mcp");
    source_config.mcp_timeout_ms = 5000;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let source_base = format!("http://{}", listener.local_addr().unwrap());
    let source_server = tokio::spawn(async move {
        axum::serve(listener, crate::router(source_config))
            .await
            .unwrap()
    });
    let response = client
        .post(format!("{source_base}/v1/chat"))
        .bearer_auth("agent-secret")
        .json(&send("synthetic list", "copilot-2c8-grounded"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["toolsUsed"], json!(["list_repositories"]));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    source_server.abort();
    let receipt: Value =
        serde_json::from_slice(&std::fs::read(copilot.state.join("receipt.json")).unwrap())
            .unwrap();
    assert!(!receipt.to_string().contains("synthetic-token"));
    assert!(receipt.to_string().contains("Choose a plan, run no tools"));
    sessions::clear_session(id).unwrap();
    server.abort();
    mcp_server.abort();
    std::fs::remove_dir_all(copilot.state).unwrap();
}

#[tokio::test]
async fn experimental_tool_policy_retains_discovered_write_tools() {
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
    // Too few for two changes and a reply; each approval adds a round.
    config.max_tool_rounds = 1;
    let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let id = uuid::Uuid::new_v4().to_string();
    let lease = sessions::bind_chat(&id, repo).unwrap();
    let request: crate::chat::ChatRequest = serde_json::from_value(json!({
        "sessionId": id, "message": "synthetic write", "context": {"repositoryId": repo}
    }))
    .unwrap();
    let planner = crate::copilot::ToolLoopPlanner::new(copilot.clone(), &config).unwrap();
    let timeout = std::time::Duration::from_secs(30);
    let journal = crate::journal::Journal::discard();
    let turn = crate::approvals::Turn::start(id.clone(), timeout, journal, {
        let (config, id) = (config.clone(), id.clone());
        move |approver| async move {
            let mut request = request;
            request.approver = Some(approver);
            crate::chat::handle_agent_tool_loop(
                &config,
                &request,
                "synthetic-model",
                &planner,
                crate::chat::AgentToolLoopContext {
                    session_id: &id,
                    source_context: None,
                    experimental: true,
                    project_data: None,
                },
            )
            .await
            .map_err(|error| error.to_string())
        }
    });
    let suspended = crate::approvals::Suspended::default();
    let mut step = suspended.advance(turn).await;
    let mut asked = Vec::new();
    let result = loop {
        match step {
            crate::approvals::Step::Ask { call, .. } => {
                // Both calls change 2c8, so each waits for its own approval.
                asked.push(call.tool.clone());
                let resumed = suspended.answer(call.id, &id, true).unwrap();
                step = suspended.advance(resumed).await;
            }
            crate::approvals::Step::Done { result, .. } => break result.unwrap().unwrap(),
        }
    };
    assert_eq!(asked, ["lock_write_repository", "create_process_model"]);
    assert_eq!(result.tools_used, asked);
    assert_eq!(result.reply, "synthetic write complete");
    assert_eq!(calls.load(Ordering::SeqCst), 12);
    drop(lease);
    sessions::clear_session(&id).unwrap();
    server.abort();
    std::fs::remove_dir_all(copilot.state).unwrap();
}

#[tokio::test]
async fn experimental_grounded_storage_failure_is_safe() {
    if std::env::var_os("JAINE_TEST_GROUNDED_STORAGE_FAILURE").is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "copilot::tests::host_loop_probe::experimental_grounded_storage_failure_is_safe",
            ])
            .env("JAINE_TEST_GROUNDED_STORAGE_FAILURE", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "isolated storage test failed: {output:?}"
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        return;
    }

    let copilot = fixture();
    let config = super::api_state(copilot.clone()).config.clone();
    let request: crate::chat::ChatRequest = serde_json::from_value(json!({
        "sessionId": uuid::Uuid::new_v4().to_string(), "message": "synthetic",
        "expectedProvider": "copilot-2c8-grounded",
        "context": {"repositoryId": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"}
    }))
    .unwrap();
    sessions::fail_storage_for_test();
    let result = crate::chat::handle_chat(&config, &request, None, None).await;
    assert_eq!(
        super::grounded_failure_code(result.error.as_deref().unwrap()),
        Some("session_storage")
    );
    let error = crate::grounded::handle_chat_with_planner::<crate::ollama::OllamaClient>(
        &config,
        &request,
        request.session_id.as_deref().unwrap(),
        &config.ollama_model,
        None,
        false,
    )
    .await
    .unwrap_err();
    assert_eq!(
        super::classify_grounded_error(&error).code(),
        "session_storage"
    );
    std::fs::remove_dir_all(copilot.state).unwrap();
}

#[test]
fn experimental_tool_payload_blocks_json_escaped_credentials() {
    let mut copilot = fixture();
    copilot.token = Some("synthetic\"secret".into());
    let config = super::api_state(copilot.clone()).config.clone();
    let planner = super::GroundedPlanner::new(copilot.clone(), &config).unwrap();
    assert!(planner.contains_secret_value(&json!({
        "result": ["synthetic\"secret"]
    })));
    std::fs::remove_dir_all(copilot.state).unwrap();
}
