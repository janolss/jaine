use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use axum::{
    Json, Router,
    extract::State,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde_json::{Value, json};
use tokio::task::JoinHandle;

use crate::config::Config;
use crate::provider::{self, LlmProvider, Message};

const REPO_ID: &str = "12345678-1234-1234-1234-123456789abc";

#[derive(Default)]
struct MockState {
    replies: VecDeque<Value>,
    chats: Vec<Value>,
    tools: Vec<Value>,
    write_blocked: bool,
    missing_model: bool,
    extra_model: bool,
    sse_tools: bool,
    malformed_tool: bool,
    tool_delay_ms: u64,
    mcp_methods: Vec<String>,
    source_results: HashMap<String, Value>,
}

type Shared = Arc<Mutex<MockState>>;

async fn tags(State(state): State<Shared>) -> Json<Value> {
    let state = state.lock().unwrap();
    Json(if state.missing_model {
        json!({"models": []})
    } else if state.extra_model {
        json!({"models": [{"name": "test-model"}, {"name": "other-model"}]})
    } else {
        json!({"models": [{"name": "test-model"}]})
    })
}

async fn chat(State(state): State<Shared>, Json(body): Json<Value>) -> (StatusCode, Json<Value>) {
    let mut state = state.lock().unwrap();
    state.chats.push(body);
    match state.replies.pop_front() {
        Some(message) => (StatusCode::OK, Json(json!({"message": message}))),
        None => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": "No mock reply"})),
        ),
    }
}

async fn mcp(State(state): State<Shared>, Json(body): Json<Value>) -> Response {
    let method = body["method"].as_str().unwrap();
    state.lock().unwrap().mcp_methods.push(method.to_string());
    if body["method"] == "notifications/initialized" {
        return StatusCode::ACCEPTED.into_response();
    }
    if method == "tools/call" {
        let delay = state.lock().unwrap().tool_delay_ms;
        if delay > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
        }
        if state.lock().unwrap().malformed_tool {
            return ([(header::CONTENT_TYPE, "application/json")], "{invalid").into_response();
        }
    }
    let result = if body["method"] == "initialize" {
        json!({
            "protocolVersion": "2025-11-25",
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "mock-modelm8", "version": "1.0"}
        })
    } else if body["method"] == "tools/call" {
        let mut state = state.lock().unwrap();
        let params = body["params"].clone();
        state.tools.push(params.clone());
        if let Some(result) = state.source_results.get(params["name"].as_str().unwrap()) {
            let response = json!({"jsonrpc": "2.0", "id": body["id"], "result": result});
            return Json(response).into_response();
        }
        match params["name"].as_str().unwrap() {
            "list_repositories" => json!({
                "content": [{"type": "text", "text": "repos"}],
                "structuredContent": [{"name": "Test Repo", "uuid": REPO_ID}]
            }),
            "search_documents" if state.write_blocked => json!({
                "isError": true,
                "content": [{"type": "text", "text": "Write blocked"}]
            }),
            "search_documents" => json!({"content": [{"type": "text", "text": "Dokument A"}]}),
            "review_process_model" => json!({"content": [{"type": "text", "text": "Metodfel"}]}),
            name => panic!("Unexpected tool {name}"),
        }
    } else {
        json!({})
    };
    let response = json!({"jsonrpc": "2.0", "id": body["id"], "result": result});
    if method == "tools/call" && state.lock().unwrap().sse_tools {
        let json = serde_json::to_string_pretty(&response).unwrap();
        let data = json
            .lines()
            .map(|line| format!("data: {line}\n"))
            .collect::<String>();
        return (
            [(header::CONTENT_TYPE, "text/event-stream")],
            format!(": keep-alive\n{data}\n"),
        )
            .into_response();
    }
    Json(response).into_response()
}

struct TestServer {
    url: String,
    task: JoinHandle<()>,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn serve(router: Router) -> TestServer {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    TestServer { url, task }
}

async fn setup(state: Shared, max_tool_rounds: usize) -> (TestServer, TestServer) {
    setup_with_llm(state, max_tool_rounds, true).await
}

async fn setup_with_llm(
    state: Shared,
    max_tool_rounds: usize,
    use_llm: bool,
) -> (TestServer, TestServer) {
    let mock = Router::new()
        .route("/api/tags", get(tags))
        .route("/api/chat", post(chat))
        .route("/mcp", post(mcp))
        .with_state(state);
    let mock = serve(mock).await;
    let config = test_config(&mock.url, 5000, use_llm, max_tool_rounds);
    let agent = serve(crate::router(config)).await;
    (mock, agent)
}

async fn setup_source(state: Shared) -> (TestServer, TestServer) {
    let mock = Router::new()
        .route("/api/tags", get(tags))
        .route("/api/chat", post(chat))
        .route("/mcp", post(mcp))
        .with_state(state);
    let mock = serve(mock).await;
    let mut config = test_config(&mock.url, 5000, true, 6);
    config.source_grounded = true;
    let agent = serve(crate::router(config)).await;
    (mock, agent)
}

fn test_config(url: &str, mcp_timeout_ms: u64, use_llm: bool, max_tool_rounds: usize) -> Config {
    Config {
        port: 0,
        agent_token: "test-token".into(),
        modelm8_url: format!("{url}/mcp"),
        modelm8_command: None,
        modelm8_process: None,
        mcp_timeout_ms,
        ollama_base_url: url.to_string(),
        ollama_model: "test-model".into(),
        ollama_timeout_ms: 5000,
        use_llm,
        max_tool_rounds,
        source_grounded: false,
    }
}

#[tokio::test]
async fn rule_based_and_http_errors_remain_supported() {
    let state = Arc::new(Mutex::new(MockState::default()));
    let (_mock, agent) = setup_with_llm(state.clone(), 6, false).await;
    let client = reqwest::Client::new();
    let unauthorized = client
        .post(format!("{}/v1/chat", agent.url))
        .json(&request("test"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    let (status, invalid) = send(&client, &agent, request("")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(invalid["error"].as_str().unwrap().contains("message"));
    let (status, response) = send(&client, &agent, request("Lista repon")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(response["toolsUsed"], json!(["list_repositories"]));
    assert!(response["reply"].as_str().unwrap().contains("Test Repo"));
    let state = state.lock().unwrap();
    assert_eq!(state.tools.len(), 1);
    assert!(state.chats.is_empty());
}

fn call(name: &str, arguments: Value) -> Value {
    json!({"role": "assistant", "content": "", "tool_calls": [
        {"function": {"name": name, "arguments": arguments}}
    ]})
}

fn request(message: &str) -> Value {
    json!({
        "sessionId": "integration-test",
        "message": message,
        "context": {"repositoryId": REPO_ID, "modelId": "model-1"}
    })
}

async fn send(client: &reqwest::Client, agent: &TestServer, body: Value) -> (StatusCode, Value) {
    let response = client
        .post(format!("{}/v1/chat", agent.url))
        .bearer_auth("test-token")
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status();
    (status, response.json().await.unwrap())
}

async fn select(client: &reqwest::Client, agent: &TestServer, body: Value) -> (StatusCode, Value) {
    let response = client
        .post(format!("{}/v1/session/model", agent.url))
        .bearer_auth("test-token")
        .json(&body)
        .send()
        .await
        .unwrap();
    (response.status(), response.json().await.unwrap())
}

#[tokio::test]
async fn session_model_selection_isolated_switchable_and_preserves_history_and_policy() {
    let state = Arc::new(Mutex::new(MockState {
        extra_model: true,
        replies: VecDeque::from([
            json!({"role":"assistant","content":"one"}),
            json!({"role":"assistant","content":"two"}),
            json!({"role":"assistant","content":"three"}),
            call("not_allowed", json!({})),
            call("search_documents", json!({"query":"hej"})),
            json!({"role":"assistant","content":"four"}),
            json!({"role":"assistant","content":"five"}),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let client = reqwest::Client::new();
    let a = "selection-a";
    let b = "selection-b";
    assert_eq!(
        send(&client, &agent, source_request(a, "first")).await.0,
        StatusCode::OK
    );
    let choice = json!({"sessionId":a,"provider":"ollama","model":"other-model"});
    let unauthorized = client
        .post(format!("{}/v1/session/model", agent.url))
        .json(&choice)
        .send()
        .await
        .unwrap();
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(select(&client, &agent, choice).await.0, StatusCode::OK);
    assert_eq!(
        send(&client, &agent, source_request(a, "second")).await.0,
        StatusCode::OK
    );
    assert_eq!(
        send(&client, &agent, source_request(b, "isolated")).await.0,
        StatusCode::OK
    );
    let (status, response) = send(&client, &agent, source_request(a, "tools")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        response["toolsUsed"],
        json!(["not_allowed", "search_documents"])
    );
    assert_eq!(
        select(
            &client,
            &agent,
            json!({"sessionId":a,"provider":"ollama","model":"test-model"})
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        send(&client, &agent, source_request(a, "after switch"))
            .await
            .0,
        StatusCode::OK
    );
    let state = state.lock().unwrap();
    assert_eq!(
        state
            .chats
            .iter()
            .map(|c| c["model"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "test-model",
            "other-model",
            "test-model",
            "other-model",
            "other-model",
            "other-model",
            "test-model"
        ]
    );
    assert!(
        state.chats[1]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["content"] == "first")
    );
    assert!(
        state.chats[6]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["content"] == "four")
    );
    assert_eq!(state.tools.len(), 1);
    assert_eq!(state.tools[0]["name"], "search_documents");
    drop(state);
    crate::sessions::clear_session(a).unwrap();
    crate::sessions::clear_session(b).unwrap();
}

#[tokio::test]
async fn selection_errors_do_not_change_existing_choice() {
    let state = Arc::new(Mutex::new(MockState {
        extra_model: true,
        replies: VecDeque::from([json!({"role":"assistant","content":"ok"})]),
        ..Default::default()
    }));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let client = reqwest::Client::new();
    let id = "selection-errors";
    assert_eq!(
        select(
            &client,
            &agent,
            json!({"sessionId":id,"provider":"ollama","model":"other-model"})
        )
        .await
        .0,
        StatusCode::OK
    );
    for body in [
        json!({"sessionId":id,"provider":"copilot","model":"other-model"}),
        json!({"sessionId":id,"provider":"ollama","model":""}),
        json!({"sessionId":id,"provider":"ollama","model":" missing "}),
        json!({"sessionId":id,"provider":"ollama","model":"missing"}),
        json!({"sessionId":"","provider":"ollama","model":"test-model"}),
        json!({"sessionId":id,"provider":"ollama","model":null}),
    ] {
        let (status, response) = select(&client, &agent, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(response["error"].as_str().is_some_and(|s| !s.is_empty()));
    }
    state.lock().unwrap().missing_model = true;
    assert_eq!(
        select(
            &client,
            &agent,
            json!({"sessionId":id,"provider":"ollama","model":"test-model"})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (status, response) = send(&client, &agent, source_request(id, "unavailable")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(response["error"].as_str().unwrap().contains("other-model"));
    state.lock().unwrap().missing_model = false;
    assert_eq!(
        send(&client, &agent, source_request(id, "check")).await.0,
        StatusCode::OK
    );
    assert_eq!(state.lock().unwrap().chats[0]["model"], "other-model");
    crate::sessions::clear_session(id).unwrap();
}

#[tokio::test]
async fn selection_applies_to_grounded_planner() {
    let state = Arc::new(Mutex::new(MockState {
        extra_model: true,
        replies: VecDeque::from([json!({"role":"assistant","content":"no tool"})]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state.clone()).await;
    let client = reqwest::Client::new();
    let id = "selection-grounded";
    assert_eq!(
        select(
            &client,
            &agent,
            json!({"sessionId":id,"provider":"ollama","model":"other-model"})
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        send(&client, &agent, source_request(id, "question"))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(state.lock().unwrap().chats[0]["model"], "other-model");
    crate::sessions::clear_session(id).unwrap();
}

#[tokio::test]
async fn selection_reports_ollama_unavailable_without_changing_choice() {
    let state = Arc::new(Mutex::new(MockState {
        extra_model: true,
        ..Default::default()
    }));
    let (mock, agent) = setup(state, 6).await;
    let client = reqwest::Client::new();
    let id = "selection-offline";
    assert_eq!(
        select(
            &client,
            &agent,
            json!({"sessionId":id,"provider":"ollama","model":"other-model"})
        )
        .await
        .0,
        StatusCode::OK
    );
    drop(mock);
    let (status, error) = select(
        &client,
        &agent,
        json!({"sessionId":id,"provider":"ollama","model":"test-model"}),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(error["error"].as_str().is_some_and(|s| !s.is_empty()));
    assert_eq!(
        crate::sessions::get_model_selection(id)
            .unwrap()
            .unwrap()
            .model,
        "other-model"
    );
    crate::sessions::clear_session(id).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn selection_restart_child() {
    let Some(data) = std::env::var_os("JAINE_SELECTION_TEST_DATA") else {
        return;
    };
    crate::sessions::enable_persistence(std::path::Path::new(&data)).unwrap();
    let url = std::env::var("JAINE_SELECTION_TEST_URL").unwrap();
    let mode = std::env::var("JAINE_SELECTION_TEST_MODE").unwrap();
    let agent = serve(crate::router(test_config(&url, 5000, true, 6))).await;
    let client = reqwest::Client::new();
    let session = "selection-restart";
    if mode == "write" {
        assert_eq!(
            send(&client, &agent, source_request(session, "before restart"))
                .await
                .0,
            StatusCode::OK
        );
        assert_eq!(
            select(
                &client,
                &agent,
                json!({"sessionId":session,"provider":"ollama","model":"other-model"})
            )
            .await
            .0,
            StatusCode::OK
        );
    } else {
        assert_eq!(
            send(&client, &agent, source_request(session, "after restart"))
                .await
                .0,
            StatusCode::OK
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn selected_model_and_history_survive_process_restart() {
    let state = Arc::new(Mutex::new(MockState {
        extra_model: true,
        replies: VecDeque::from([
            json!({"role":"assistant","content":"before reply"}),
            json!({"role":"assistant","content":"after reply"}),
        ]),
        ..Default::default()
    }));
    let mock = serve(
        Router::new()
            .route("/api/tags", get(tags))
            .route("/api/chat", post(chat))
            .with_state(state.clone()),
    )
    .await;
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("selection-test-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    for mode in ["write", "read"] {
        let output = tokio::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "integration_tests::selection_restart_child"])
            .env("JAINE_SELECTION_TEST_DATA", root.join("Data"))
            .env("JAINE_SELECTION_TEST_URL", &mock.url)
            .env("JAINE_SELECTION_TEST_MODE", mode)
            .output()
            .await
            .unwrap();
        assert!(
            output.status.success(),
            "child failed: {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let guard = state.lock().unwrap();
    assert_eq!(guard.chats[0]["model"], "test-model");
    assert_eq!(guard.chats[1]["model"], "other-model");
    assert!(
        guard.chats[1]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["content"] == "before restart")
    );
    drop(guard);
    std::fs::remove_dir_all(root).unwrap();
}

fn source_result(value: Value) -> Value {
    json!({"content": [{"type": "text", "text": value.to_string()}]})
}

fn source_request(session: &str, message: &str) -> Value {
    let mut body = request(message);
    body["sessionId"] = json!(session);
    body["context"]["repositoryName"] = json!("Test Repo");
    body
}

#[tokio::test]
async fn ollama_provider_contract_preserves_request_response_and_error() {
    async fn exercise<P: LlmProvider>(provider: &P)
    where
        P::Error: std::fmt::Debug,
    {
        assert_eq!(provider.list_models().await.unwrap(), ["test-model"]);
        let messages = vec![Message::new("user", "Hej")];
        let tools = json!([{"type": "function", "function": {"name": "find_models"}}]);
        let response = provider.send(&messages, &tools).await.unwrap();
        assert_eq!(response.content, "Svar");
        assert_eq!(response.thinking.as_deref(), Some("tanke"));
        assert_eq!(response.tool_calls[0].arguments().unwrap()["query"], "hej");
        let error = provider.send(&messages, &tools).await.unwrap_err();
        assert_eq!(
            error.to_string(),
            "Ollama /api/chat HTTP 500: {\"error\":\"No mock reply\"}"
        );
    }

    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([json!({
            "role": "assistant", "content": "Svar", "thinking": "tanke",
            "tool_calls": [{"function": {"name": "find_models", "arguments": "{\"query\":\"hej\"}"}}]
        })]),
        ..Default::default()
    }));
    let mock = serve(
        Router::new()
            .route("/api/tags", get(tags))
            .route("/api/chat", post(chat))
            .with_state(state.clone()),
    )
    .await;
    let config = test_config(&mock.url, 5000, true, 6);
    let provider = provider::ollama(&config).unwrap();
    exercise(&provider).await;
    let state = state.lock().unwrap();
    assert_eq!(
        state.chats[0],
        json!({
            "model": "test-model",
            "stream": false,
            "messages": [{"role": "user", "content": "Hej"}],
            "tools": [{"type": "function", "function": {"name": "find_models"}}]
        })
    );
    assert_eq!(state.chats[1], state.chats[0]);
}

#[tokio::test]
async fn provider_double_runs_tool_cycle_under_jaine_policy() {
    struct FakeProvider {
        replies: Mutex<VecDeque<Message>>,
        requests: Mutex<Vec<Vec<Message>>>,
    }

    impl LlmProvider for FakeProvider {
        type Error = String;

        async fn list_models(&self) -> Result<Vec<String>, Self::Error> {
            Ok(vec!["test-model".into()])
        }

        async fn send(&self, messages: &[Message], _tools: &Value) -> Result<Message, Self::Error> {
            self.requests.lock().unwrap().push(messages.to_vec());
            self.replies
                .lock()
                .unwrap()
                .pop_front()
                .ok_or_else(|| "No reply".into())
        }
    }

    let state = Arc::new(Mutex::new(MockState::default()));
    let mock = serve(
        Router::new()
            .route("/mcp", post(mcp))
            .with_state(state.clone()),
    )
    .await;
    let config = test_config(&mock.url, 5000, true, 6);
    let provider = FakeProvider {
        replies: Mutex::new(VecDeque::from([
            serde_json::from_value(call("not_allowed", json!({}))).unwrap(),
            serde_json::from_value(call("search_documents", json!({"query": "hej"}))).unwrap(),
            Message::new("assistant", "Klart"),
        ])),
        requests: Mutex::new(Vec::new()),
    };
    let request = serde_json::from_value(request("Visa dokument")).unwrap();
    let session = "fake-provider-cycle";
    let result = crate::chat::handle_chat_with_provider(&config, &request, session, &provider)
        .await
        .unwrap();
    assert_eq!(result.reply, "Klart");
    assert_eq!(result.tools_used, ["not_allowed", "search_documents"]);
    let requests = provider.requests.lock().unwrap();
    let rejected: Value = serde_json::from_str(&requests[1][3].content).unwrap();
    assert_eq!(rejected["error"], "Unknown tool: not_allowed");
    assert_eq!(requests[2][5].role, "tool");
    assert_eq!(
        requests[2][5].tool_name.as_deref(),
        Some("search_documents")
    );
    assert_eq!(requests[2][5].content, "Dokument A");
    let state = state.lock().unwrap();
    assert_eq!(state.tools.len(), 1);
    assert_eq!(state.tools[0]["name"], "search_documents");
    drop(state);
    drop(requests);
    crate::sessions::clear_session(session).unwrap();
}

#[tokio::test]
async fn source_role_uses_selected_symbol_and_renders_evidence() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([call("source_role", json!({"query": "Handläggare"}))]),
        source_results: HashMap::from([
            (
                "search_symbols".into(),
                source_result(json!({"symbols": [
                    {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"}
                ]})),
            ),
            (
                "find_symbol_usage".into(),
                source_result(json!({
                    "symbol": {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"},
                    "scannedModels": 1, "truncated": false,
                    "usages": [{"modelId": "33333333-3333-3333-3333-333333333333", "modelTitle": "Ärendeprocess",
                        "responsibleForActivities": [{"title": "Registrera ärende"}]}]
                })),
            ),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state.clone()).await;
    let (status, result) = send(
        &reqwest::Client::new(),
        &agent,
        source_request("source-role", "Vad ansvarar Handläggare för?"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let reply = result["reply"].as_str().unwrap();
    for evidence in ["Handläggare", "Ärendeprocess", "Registrera ärende"] {
        assert!(reply.contains(evidence), "missing {evidence}: {reply}");
    }
    assert!(
        reply.contains("Test Repo") || reply.contains(REPO_ID),
        "{reply}"
    );
    assert!(
        reply.contains("11111111-1111-1111-1111-111111111111"),
        "{reply}"
    );
    let state = state.lock().unwrap();
    assert_eq!(
        state.chats.len(),
        1,
        "source evidence must not be handed back to the LLM"
    );
    assert_eq!(
        state
            .tools
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["search_symbols", "find_symbol_usage"]
    );
    assert_eq!(state.tools[0]["arguments"]["repositoryId"], REPO_ID);
    assert_eq!(state.tools[0]["arguments"]["query"], "Handläggare");
    assert_eq!(state.tools[0]["arguments"]["objectType"], "role");
    assert_eq!(state.tools[0]["arguments"]["maxResults"], "500");
    assert_eq!(state.tools[1]["arguments"]["repositoryId"], REPO_ID);
    assert_eq!(
        state.tools[1]["arguments"]["symbolId"],
        "11111111-1111-1111-1111-111111111111"
    );
    assert_eq!(state.tools[1]["arguments"]["maxModels"], 200);
    drop(state);
    crate::sessions::clear_session("source-role").unwrap();
}

#[tokio::test]
async fn source_role_accepts_older_usage_results_and_reports_unknown_scope() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([call("source_role", json!({"query": "Handläggare"}))]),
        source_results: HashMap::from([
            (
                "search_symbols".into(),
                source_result(json!({"symbols": [
                    {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"}
                ]})),
            ),
            (
                "find_symbol_usage".into(),
                source_result(json!({
                    "symbol": {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"},
                    "usages": [{"modelId": "33333333-3333-3333-3333-333333333333", "modelTitle": "Ärendeprocess",
                        "responsibleForActivities": [{"title": "Registrera ärende"}]}]
                })),
            ),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state).await;
    let (status, result) = send(
        &reqwest::Client::new(),
        &agent,
        source_request("source-role-legacy", "Vad ansvarar Handläggare för?"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let reply = result["reply"].as_str().unwrap();
    assert!(reply.contains("Registrera ärende"));
    assert!(reply.contains("Antal genomsökta modeller: okänt"));
    assert!(reply.contains("Sökningens omfattning är okänd"));
    assert!(reply.contains("Källa: 2c8"));
    crate::sessions::clear_session("source-role-legacy").unwrap();
}

#[tokio::test]
async fn source_role_rejects_invalid_usage_scope_fields() {
    for (session, scope) in [
        ("source-invalid-scanned", json!({"scannedModels": "10"})),
        ("source-invalid-truncated", json!({"truncated": null})),
    ] {
        let mut usage = json!({
            "symbol": {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"},
            "usages": []
        });
        usage
            .as_object_mut()
            .unwrap()
            .extend(scope.as_object().unwrap().clone());
        let state = Arc::new(Mutex::new(MockState {
            replies: VecDeque::from([call("source_role", json!({"query": "Handläggare"}))]),
            source_results: HashMap::from([
                (
                    "search_symbols".into(),
                    source_result(json!({"symbols": [
                        {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"}
                    ]})),
                ),
                ("find_symbol_usage".into(), source_result(usage)),
            ]),
            ..Default::default()
        }));
        let (_mock, agent) = setup_source(state).await;
        let (status, result) = send(
            &reqwest::Client::new(),
            &agent,
            source_request(session, "Vad ansvarar Handläggare för?"),
        )
        .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(result["error"].as_str().unwrap().contains("ogiltig"));
        crate::sessions::clear_session(session).unwrap();
    }
}

#[tokio::test]
async fn source_process_uses_selected_model_and_renders_evidence() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([call("source_process", json!({"query": "Ärendeprocess"}))]),
        source_results: HashMap::from([
            (
                "find_models".into(),
                source_result(json!({"models": [
                    {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Ärendeprocess"}
                ]})),
            ),
            (
                "describe_process".into(),
                source_result(json!({
                    "overview": {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Ärendeprocess", "modelType": "PROCESS"},
                    "summaryText": "Ärendet registreras och kontrolleras.", "kind": "process"
                })),
            ),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state.clone()).await;
    let (status, result) = send(
        &reqwest::Client::new(),
        &agent,
        source_request("source-process", "Beskriv Ärendeprocess"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let reply = result["reply"].as_str().unwrap();
    for evidence in [
        "Ärendeprocess",
        "Ärendet registreras och kontrolleras.",
        "33333333-3333-3333-3333-333333333333",
    ] {
        assert!(reply.contains(evidence), "missing {evidence}: {reply}");
    }
    assert!(
        reply.contains("Test Repo") || reply.contains(REPO_ID),
        "{reply}"
    );
    let state = state.lock().unwrap();
    assert_eq!(state.chats.len(), 1);
    assert_eq!(
        state
            .tools
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["find_models", "describe_process"]
    );
    assert_eq!(state.tools[0]["arguments"]["repositoryId"], REPO_ID);
    assert_eq!(state.tools[0]["arguments"]["query"], "Ärendeprocess");
    assert_eq!(state.tools[1]["arguments"]["repositoryId"], REPO_ID);
    assert_eq!(
        state.tools[1]["arguments"]["modelId"],
        "33333333-3333-3333-3333-333333333333"
    );
    drop(state);
    crate::sessions::clear_session("source-process").unwrap();
}

#[tokio::test]
async fn source_model_list_and_role_followup_use_model_context() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("source_process", json!({"query": "ledningens genomgång"})),
            call(
                "source_role",
                json!({"query": "Vilka roller finns i denna modell?"}),
            ),
        ]),
        source_results: HashMap::from([
            (
                "find_models".into(),
                source_result(json!({"models": [{
                    "uuid": "33333333-3333-3333-3333-333333333333",
                    "title": "Genomföra ledningens genomgång"
                }]})),
            ),
            (
                "describe_process".into(),
                source_result(json!({
                    "overview": {"uuid": "33333333-3333-3333-3333-333333333333",
                        "title": "Genomföra ledningens genomgång", "modelType": "PROCESS"},
                    "summaryText": "Beskrivning som inte ska ersätta en lista."
                })),
            ),
            (
                "get_roles_and_responsibilities".into(),
                source_result(json!({"performers": [
                    {"title": "Koncern-VD", "objectType": "ROLE", "symbolId": "11111111-1111-1111-1111-111111111111"},
                    {"title": "Koncern-VD", "objectType": "ROLE", "symbolId": "11111111-1111-1111-1111-111111111111"},
                    {"title": "Kvalitetschef", "objectType": "ROLE", "symbolId": "22222222-2222-2222-2222-222222222222"},
                    {"title": "Position", "objectType": "POSITION", "symbolId": "44444444-4444-4444-4444-444444444444"}
                ]})),
            ),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state.clone()).await;
    let client = reqwest::Client::new();
    let session = "source-model-list-roles";
    let (status, list) = send(
        &client,
        &agent,
        source_request(
            session,
            "Lista alla modeller som heter ledningens genomgång",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["toolsUsed"], json!(["find_models"]));
    assert!(
        list["reply"]
            .as_str()
            .unwrap()
            .contains("Genomföra ledningens genomgång")
    );
    let (status, roles) = send(
        &client,
        &agent,
        source_request(session, "Vilka roller finns i denna modell?"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{roles}");
    let reply = roles["reply"].as_str().unwrap();
    assert_eq!(reply.matches("Koncern-VD").count(), 1);
    assert!(reply.contains("Kvalitetschef"));
    assert!(!reply.contains("Position"));
    assert!(!reply.contains("Beskrivning som inte ska ersätta en lista."));
    assert_eq!(
        roles["toolsUsed"],
        json!(["describe_process", "get_roles_and_responsibilities"])
    );
    crate::sessions::clear_session(session).unwrap();
}

#[tokio::test]
async fn source_roles_in_named_model_does_not_search_model_name_as_role() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([call(
            "source_role",
            json!({"query": "ledningens genomgång"}),
        )]),
        source_results: HashMap::from([
            (
                "find_models".into(),
                source_result(json!({"models": [{
                    "uuid": "33333333-3333-3333-3333-333333333333",
                    "title": "Genomföra ledningens genomgång"
                }]})),
            ),
            (
                "describe_process".into(),
                source_result(json!({
                    "overview": {"uuid": "33333333-3333-3333-3333-333333333333",
                        "title": "Genomföra ledningens genomgång", "modelType": "PROCESS"}
                })),
            ),
            (
                "get_roles_and_responsibilities".into(),
                source_result(json!({"performers": [
                    {"title": "Koncern-VD", "objectType": "ROLE", "symbolId": "11111111-1111-1111-1111-111111111111"}
                ]})),
            ),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state.clone()).await;
    let session = "source-named-model-roles";
    let (status, result) = send(
        &reqwest::Client::new(),
        &agent,
        source_request(
            session,
            "Lista alla roller i modellen ledningens genomgång?",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(result["reply"].as_str().unwrap().contains("Koncern-VD"));
    assert_eq!(
        result["toolsUsed"],
        json!([
            "find_models",
            "describe_process",
            "get_roles_and_responsibilities"
        ])
    );
    assert!(
        state
            .lock()
            .unwrap()
            .tools
            .iter()
            .all(|tool| tool["name"] != "search_symbols")
    );
    crate::sessions::clear_session(session).unwrap();
}

#[tokio::test]
async fn source_model_list_with_multiple_matches_does_not_choose_for_followup() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("source_models", json!({"query": "ledningens genomgång"})),
            call("source_model_roles", json!({"query": ""})),
        ]),
        source_results: HashMap::from([(
            "find_models".into(),
            source_result(json!({"models": [
                {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Ledningens genomgång"},
                {"uuid": "44444444-4444-4444-4444-444444444444", "title": "Planera ledningens genomgång"}
            ]})),
        )]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state.clone()).await;
    let client = reqwest::Client::new();
    let session = "source-model-list-ambiguous";
    let (status, list) = send(
        &client,
        &agent,
        source_request(
            session,
            "Lista alla modeller som heter ledningens genomgång",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert!(
        list["reply"]
            .as_str()
            .unwrap()
            .contains("Planera ledningens genomgång")
    );
    let (status, roles) = send(
        &client,
        &agent,
        source_request(session, "Vilka roller finns i denna modell?"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{roles}");
    assert!(roles["reply"].as_str().unwrap().contains("Ange namnet"));
    assert_eq!(roles["toolsUsed"], json!([]));
    assert_eq!(state.lock().unwrap().tools.len(), 1);
    crate::sessions::clear_session(session).unwrap();
}

#[tokio::test]
async fn source_named_role_in_model_uses_exact_model_underlay() {
    for (session, performers, expected) in [
        (
            "role-in-model-found",
            json!([
                {"title": "Koncern-VD", "objectType": "ROLE", "symbolId": "11111111-1111-1111-1111-111111111111"}
            ]),
            "Rollen \"Koncern-VD\" finns",
        ),
        (
            "role-in-model-absent",
            json!([
                {"title": "VD", "objectType": "ROLE", "symbolId": "22222222-2222-2222-2222-222222222222"}
            ]),
            "Ingen roll med namnet \"Koncern-VD\"",
        ),
    ] {
        let state = Arc::new(Mutex::new(MockState {
            replies: VecDeque::from([call(
                "source_role_in_model",
                json!({
                    "query": "ledningens genomgång", "role_query": "Koncern-VD"
                }),
            )]),
            source_results: HashMap::from([
                (
                    "find_models".into(),
                    source_result(json!({"models": [{
                        "uuid": "33333333-3333-3333-3333-333333333333",
                        "title": "Genomföra ledningens genomgång"
                    }]})),
                ),
                (
                    "describe_process".into(),
                    source_result(json!({
                        "overview": {"uuid": "33333333-3333-3333-3333-333333333333",
                            "title": "Genomföra ledningens genomgång", "modelType": "PROCESS"}
                    })),
                ),
                (
                    "get_roles_and_responsibilities".into(),
                    source_result(json!({"performers": performers})),
                ),
            ]),
            ..Default::default()
        }));
        let (_mock, agent) = setup_source(state).await;
        let (status, result) = send(
            &reqwest::Client::new(),
            &agent,
            source_request(
                session,
                "Finns ingen Koncern-VD i modellen ledningens genomgång?",
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{result}");
        assert!(
            result["reply"].as_str().unwrap().contains(expected),
            "{result}"
        );
        assert_eq!(
            result["toolsUsed"],
            json!([
                "find_models",
                "describe_process",
                "get_roles_and_responsibilities"
            ])
        );
        if session == "role-in-model-absent" {
            assert!(result["reply"].as_str().unwrap().contains("annan version"));
        }
        crate::sessions::clear_session(session).unwrap();
    }
}

#[tokio::test]
async fn source_named_role_in_model_rejects_unsafe_planner_selection() {
    for (session, reply) in [
        (
            "role-in-model-shortened",
            call(
                "source_role_in_model",
                json!({
                    "query": "ledningens genomgång", "role_query": "VD"
                }),
            ),
        ),
        (
            "role-in-model-wrong-tool",
            call(
                "source_models",
                json!({
                    "query": "ledningens genomgång"
                }),
            ),
        ),
    ] {
        let state = Arc::new(Mutex::new(MockState {
            replies: VecDeque::from([reply]),
            ..Default::default()
        }));
        let (_mock, agent) = setup_source(state).await;
        let (status, result) = send(
            &reqwest::Client::new(),
            &agent,
            source_request(
                session,
                "Finns ingen Koncern-VD i modellen ledningens genomgång?",
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{result}");
        assert!(
            result["reply"]
                .as_str()
                .unwrap()
                .contains("identifiera både rollen och modellen säkert")
        );
        assert_eq!(result["toolsUsed"], json!([]));
        crate::sessions::clear_session(session).unwrap();
    }
}

#[tokio::test]
async fn source_mode_rejects_free_text_and_query_not_in_question() {
    for (session, planner_reply) in [
        (
            "source-free-text",
            json!({"role": "assistant", "content": "PÅHITTAD GENERISK FAKTA"}),
        ),
        (
            "source-invented-query",
            call("source_role", json!({"query": "PåhittadRoll"})),
        ),
    ] {
        let state = Arc::new(Mutex::new(MockState {
            replies: VecDeque::from([planner_reply]),
            ..Default::default()
        }));
        let (_mock, agent) = setup_source(state.clone()).await;
        let (_, result) = send(
            &reqwest::Client::new(),
            &agent,
            source_request(session, "Vad ansvarar Handläggare för?"),
        )
        .await;
        assert!(
            !result.to_string().contains("PÅHITTAD GENERISK FAKTA"),
            "{result}"
        );
        let state = state.lock().unwrap();
        assert!(
            state.tools.iter().all(|tool| {
                tool["arguments"]["query"] != "PåhittadRoll"
                    && tool["arguments"]["titleQuery"] != "PåhittadRoll"
            }),
            "{:?}",
            state.tools
        );
        drop(state);
        crate::sessions::clear_session(session).unwrap();
    }
}

#[tokio::test]
async fn source_role_empty_ambiguous_and_tool_errors_do_not_invent_facts() {
    let cases = [
        ("source-empty", source_result(json!({"symbols": []}))),
        (
            "source-ambiguous",
            source_result(json!({"symbols": [
                {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"},
                {"uuid": "22222222-2222-2222-2222-222222222222", "title": "Handläggare", "objectType": "ROLE"}
            ]})),
        ),
        (
            "source-error",
            json!({"isError": true,
            "content": [{"type": "text", "text": "Källan är inte tillgänglig"}]}),
        ),
    ];
    for (session, search_result) in cases {
        let state = Arc::new(Mutex::new(MockState {
            replies: VecDeque::from([
                call("source_role", json!({"query": "Handläggare"})),
                json!({"role": "assistant", "content": "PÅHITTAD GENERISK FAKTA"}),
            ]),
            source_results: HashMap::from([("search_symbols".into(), search_result)]),
            ..Default::default()
        }));
        let (_mock, agent) = setup_source(state.clone()).await;
        let (_, result) = send(
            &reqwest::Client::new(),
            &agent,
            source_request(session, "Vad ansvarar Handläggare för?"),
        )
        .await;
        assert!(
            !result.to_string().contains("PÅHITTAD GENERISK FAKTA"),
            "{result}"
        );
        let state = state.lock().unwrap();
        assert_eq!(state.chats.len(), 1, "must not ask LLM to fill gaps");
        assert!(
            state.tools.iter().all(|t| t["name"] != "find_symbol_usage"),
            "{:?}",
            state.tools
        );
        drop(state);
        crate::sessions::clear_session(session).unwrap();
    }
}

#[tokio::test]
async fn source_process_empty_and_ambiguous_do_not_describe_a_model() {
    for (session, models) in [
        ("source-process-empty", json!([])),
        (
            "source-process-ambiguous",
            json!([
                {"uuid": "44444444-4444-4444-4444-444444444444", "title": "Ärendeprocess"},
                {"uuid": "55555555-5555-5555-5555-555555555555", "title": "Ärendeprocess"}
            ]),
        ),
    ] {
        let state = Arc::new(Mutex::new(MockState {
            replies: VecDeque::from([
                call("source_process", json!({"query": "Ärendeprocess"})),
                json!({"role": "assistant", "content": "PÅHITTAD GENERISK FAKTA"}),
            ]),
            source_results: HashMap::from([(
                "find_models".into(),
                source_result(json!({"models": models})),
            )]),
            ..Default::default()
        }));
        let (_mock, agent) = setup_source(state.clone()).await;
        let (_, result) = send(
            &reqwest::Client::new(),
            &agent,
            source_request(session, "Beskriv Ärendeprocess"),
        )
        .await;
        assert!(
            !result.to_string().contains("PÅHITTAD GENERISK FAKTA"),
            "{result}"
        );
        let state = state.lock().unwrap();
        assert_eq!(state.chats.len(), 1);
        assert!(state.tools.iter().all(|t| t["name"] != "describe_process"));
        drop(state);
        crate::sessions::clear_session(session).unwrap();
    }
}

#[tokio::test]
async fn source_mode_rejects_truncated_or_mismatched_results() {
    let cases = [
        (
            "source-truncated",
            HashMap::from([(
                "find_models".into(),
                source_result(json!({
                    "truncated": true, "preview": "{\"models\":"
                })),
            )]),
        ),
        (
            "source-mismatch",
            HashMap::from([
                (
                    "find_models".into(),
                    source_result(json!({"models": [{
                        "uuid": "33333333-3333-3333-3333-333333333333", "title": "Ärendeprocess"
                    }]})),
                ),
                (
                    "describe_process".into(),
                    source_result(json!({
                        "overview": {"uuid": "44444444-4444-4444-4444-444444444444", "title": "Annan process", "modelType": "PROCESS"},
                        "summaryText": "Fel källa", "kind": "process"
                    })),
                ),
            ]),
        ),
        (
            "source-not-process",
            HashMap::from([
                (
                    "find_models".into(),
                    source_result(json!({"models": [{
                        "uuid": "33333333-3333-3333-3333-333333333333", "title": "Ärendeprocess"
                    }]})),
                ),
                (
                    "describe_process".into(),
                    source_result(json!({
                        "overview": {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Ärendeprocess", "modelType": "OTHER"},
                        "summaryText": "Fel modelltyp", "kind": "process"
                    })),
                ),
            ]),
        ),
    ];
    for (session, source_results) in cases {
        let state = Arc::new(Mutex::new(MockState {
            replies: VecDeque::from([call("source_process", json!({"query": "Ärendeprocess"}))]),
            source_results,
            ..Default::default()
        }));
        let (_mock, agent) = setup_source(state).await;
        let (status, result) = send(
            &reqwest::Client::new(),
            &agent,
            source_request(session, "Beskriv Ärendeprocess"),
        )
        .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(result["reply"], "");
        assert!(result["error"].as_str().is_some_and(|s| !s.is_empty()));
        crate::sessions::clear_session(session).unwrap();
    }
}

#[tokio::test]
async fn source_process_repo_switch_uses_current_context() {
    const OTHER_REPO: &str = "87654321-4321-4321-4321-cba987654321";
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("source_process", json!({"query": "Ärendeprocess"})),
            call("source_process", json!({"query": "Ärendeprocess"})),
        ]),
        source_results: HashMap::from([
            (
                "find_models".into(),
                source_result(json!({"models": [
                    {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Ärendeprocess"}
                ]})),
            ),
            (
                "describe_process".into(),
                source_result(json!({
                    "overview": {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Ärendeprocess", "modelType": "PROCESS"},
                    "summaryText": "Ärendet registreras.", "kind": "process"
                })),
            ),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state.clone()).await;
    let client = reqwest::Client::new();
    let (status, result) = send(
        &client,
        &agent,
        source_request("source-switch", "Beskriv Ärendeprocess"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let mut second = source_request("source-switch", "Beskriv Ärendeprocess i detta repo");
    second["context"]["repositoryId"] = json!(OTHER_REPO);
    second["context"]["repositoryName"] = json!("Andra repot");
    let (status, result) = send(&client, &agent, second).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let reply = result["reply"].as_str().unwrap();
    assert!(
        reply.contains("Andra repot") || reply.contains(OTHER_REPO),
        "{reply}"
    );
    let state = state.lock().unwrap();
    let calls: Vec<_> = state
        .tools
        .iter()
        .filter(|t| t["name"] == "find_models" || t["name"] == "describe_process")
        .collect();
    assert_eq!(calls.len(), 4);
    assert!(
        calls[..2]
            .iter()
            .all(|t| t["arguments"]["repositoryId"] == REPO_ID)
    );
    assert!(
        calls[2..]
            .iter()
            .all(|t| t["arguments"]["repositoryId"] == OTHER_REPO)
    );
    drop(state);
    crate::sessions::clear_session("source-switch").unwrap();
}

#[tokio::test]
async fn source_followup_refetches_and_cannot_reuse_source_after_repo_switch() {
    const OTHER_REPO: &str = "87654321-4321-4321-4321-cba987654321";
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("source_process", json!({"query": "Ärendeprocess"})),
            call("source_process", json!({"query": ""})),
            call("source_process", json!({"query": ""})),
        ]),
        source_results: HashMap::from([
            (
                "find_models".into(),
                source_result(json!({"models": [
                    {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Ärendeprocess"}
                ]})),
            ),
            (
                "describe_process".into(),
                source_result(json!({
                    "overview": {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Ärendeprocess", "modelType": "PROCESS"},
                    "summaryText": "Ärendet registreras.", "kind": "process"
                })),
            ),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state.clone()).await;
    let client = reqwest::Client::new();
    let (status, result) = send(
        &client,
        &agent,
        source_request("source-followup", "Beskriv Ärendeprocess"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let (status, result) = send(
        &client,
        &agent,
        source_request("source-followup", "Berätta mer om den"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(
        result["reply"]
            .as_str()
            .unwrap()
            .contains("Ärendet registreras.")
    );
    let mut switched = source_request("source-followup", "Berätta mer om den");
    switched["context"]["repositoryId"] = json!(OTHER_REPO);
    let (status, result) = send(&client, &agent, switched).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(
        !result["reply"]
            .as_str()
            .unwrap()
            .contains("Ärendet registreras.")
    );
    let state = state.lock().unwrap();
    let calls: Vec<_> = state
        .tools
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        calls,
        ["find_models", "describe_process", "describe_process"]
    );
    assert!(
        state
            .tools
            .iter()
            .all(|t| t["arguments"]["repositoryId"] == REPO_ID)
    );
    drop(state);
    crate::sessions::clear_session("source-followup").unwrap();
}

#[tokio::test]
async fn source_role_followup_finds_unique_process_and_uses_its_raci() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("source_role", json!({"query": "Handläggare"})),
            call("source_process", json!({"query": "ledningens genomgång"})),
            call("source_role", json!({"query": ""})),
        ]),
        source_results: HashMap::from([
            (
                "search_symbols".into(),
                source_result(json!({"symbols": [
                    {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"}
                ]})),
            ),
            (
                "find_symbol_usage".into(),
                source_result(json!({
                    "symbol": {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"},
                    "scannedModels": 1, "truncated": false, "usages": []
                })),
            ),
            (
                "find_models".into(),
                source_result(json!({"models": [
                    {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Genomföra ledningens genomgång"}
                ]})),
            ),
            (
                "describe_process".into(),
                source_result(json!({
                    "overview": {"uuid": "33333333-3333-3333-3333-333333333333",
                        "title": "Genomföra ledningens genomgång", "modelType": "PROCESS"},
                    "summaryText": "Generell processbeskrivning", "kind": "process"
                })),
            ),
            (
                "get_roles_and_responsibilities".into(),
                source_result(json!({"activities": [
                    {"title": "Förbereda underlag", "responsible": [
                        {"symbolId": "11111111-1111-1111-1111-111111111111", "title": "Handläggare"}
                    ]},
                    {"title": "Fatta beslut", "responsible": [
                        {"symbolId": "22222222-2222-2222-2222-222222222222", "title": "Chef"}
                    ]}
                ]})),
            ),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state.clone()).await;
    let client = reqwest::Client::new();
    let session = "source-role-process";
    let (status, _) = send(
        &client,
        &agent,
        source_request(session, "Vad gör Handläggare?"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, result) = send(
        &client,
        &agent,
        source_request(session, "Vad har hen för uppgifter i ledningens genomgång?"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let reply = result["reply"].as_str().unwrap();
    assert!(reply.contains("Handläggare"));
    assert!(reply.contains("Genomföra ledningens genomgång"));
    assert!(reply.contains("Förbereda underlag"));
    assert!(!reply.contains("Fatta beslut"));
    assert!(!reply.contains("Generell processbeskrivning"));
    assert!(!reply.contains("Ange processmodellens UUID"));
    assert_eq!(
        result["toolsUsed"],
        json!([
            "find_models",
            "describe_process",
            "get_roles_and_responsibilities"
        ])
    );
    let (status, result) = send(&client, &agent, source_request(session, "Vad gör hen?")).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(result["reply"].as_str().unwrap().contains("Handläggare"));
    let state = state.lock().unwrap();
    assert_eq!(state.tools.last().unwrap()["name"], "find_symbol_usage");
    drop(state);
    crate::sessions::clear_session(session).unwrap();
}

#[tokio::test]
async fn source_person_reference_requires_a_role_in_current_repo() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("source_role", json!({"query": "Handläggare"})),
            call("source_process", json!({"query": "ledningens genomgång"})),
        ]),
        source_results: HashMap::from([
            (
                "search_symbols".into(),
                source_result(json!({"symbols": [
                    {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"}
                ]})),
            ),
            (
                "find_symbol_usage".into(),
                source_result(json!({
                    "symbol": {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"},
                    "usages": []
                })),
            ),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state.clone()).await;
    let client = reqwest::Client::new();
    let session = "source-role-repo-switch";
    let (status, _) = send(
        &client,
        &agent,
        source_request(session, "Vad gör Handläggare?"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let mut followup = source_request(session, "Vad har hen för uppgifter i ledningens genomgång?");
    followup["context"]["repositoryId"] = json!("87654321-4321-4321-4321-cba987654321");
    let (status, result) = send(&client, &agent, followup).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(result["reply"].as_str().unwrap().contains("Vilken roll"));
    assert!(result["toolsUsed"].as_array().unwrap().is_empty());
    assert!(
        state
            .lock()
            .unwrap()
            .tools
            .iter()
            .all(|tool| tool["name"] != "find_models")
    );
    crate::sessions::clear_session(session).unwrap();
}

#[tokio::test]
async fn source_role_process_reports_unidentified_responsibility_links() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("source_role", json!({"query": "Handläggare"})),
            call("source_process", json!({"query": "ledningens genomgång"})),
        ]),
        source_results: HashMap::from([
            (
                "search_symbols".into(),
                source_result(json!({"symbols": [
                    {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"}
                ]})),
            ),
            (
                "find_symbol_usage".into(),
                source_result(json!({
                    "symbol": {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"},
                    "usages": []
                })),
            ),
            (
                "find_models".into(),
                source_result(json!({"models": [
                    {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Genomföra ledningens genomgång"}
                ]})),
            ),
            (
                "describe_process".into(),
                source_result(json!({
                    "overview": {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Genomföra ledningens genomgång", "modelType": "PROCESS"}
                })),
            ),
            (
                "get_roles_and_responsibilities".into(),
                source_result(json!({"activities": [
                    {"title": "Kontrollera", "responsible": [{"title": "Handläggare"}]}
                ]})),
            ),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state).await;
    let client = reqwest::Client::new();
    let session = "source-role-unknown-responsible";
    let (status, _) = send(
        &client,
        &agent,
        source_request(session, "Vad gör Handläggare?"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, result) = send(
        &client,
        &agent,
        source_request(session, "Vad har hen för uppgifter i ledningens genomgång?"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let reply = result["reply"].as_str().unwrap();
    assert!(reply.contains("saknar giltigt symbol-id"));
    assert!(!reply.contains("- Kontrollera"));
    crate::sessions::clear_session(session).unwrap();
}

#[tokio::test]
async fn source_role_process_keeps_role_while_user_disambiguates() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("source_role", json!({"query": "Handläggare"})),
            call("source_process", json!({"query": "genomgång"})),
            call(
                "source_process",
                json!({"query": "33333333-3333-3333-3333-333333333333"}),
            ),
        ]),
        source_results: HashMap::from([
            (
                "search_symbols".into(),
                source_result(json!({"symbols": [
                    {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"}
                ]})),
            ),
            (
                "find_symbol_usage".into(),
                source_result(json!({
                    "symbol": {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"},
                    "usages": []
                })),
            ),
            (
                "find_models".into(),
                source_result(json!({"models": [
                    {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Ledningens genomgång"},
                    {"uuid": "44444444-4444-4444-4444-444444444444", "title": "Årlig genomgång"}
                ]})),
            ),
            (
                "describe_process".into(),
                source_result(json!({
                    "overview": {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Ledningens genomgång", "modelType": "PROCESS"},
                    "summaryText": "Generell beskrivning"
                })),
            ),
            (
                "get_roles_and_responsibilities".into(),
                source_result(json!({"activities": [
                    {"title": "Förbereda underlag", "responsible": [
                        {"symbolId": "11111111-1111-1111-1111-111111111111"}
                    ]}
                ]})),
            ),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state).await;
    let client = reqwest::Client::new();
    let session = "source-role-disambiguation";
    let (status, _) = send(
        &client,
        &agent,
        source_request(session, "Vad gör Handläggare?"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, result) = send(
        &client,
        &agent,
        source_request(session, "Vad gör hen i genomgång?"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(
        result["reply"]
            .as_str()
            .unwrap()
            .contains("Ange processmodellens UUID")
    );
    let (status, result) = send(
        &client,
        &agent,
        source_request(session, "33333333-3333-3333-3333-333333333333"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(
        result["reply"]
            .as_str()
            .unwrap()
            .contains("Förbereda underlag")
    );
    assert!(
        !result["reply"]
            .as_str()
            .unwrap()
            .contains("Generell beskrivning")
    );
    crate::sessions::clear_session(session).unwrap();
}

#[tokio::test]
async fn chat_runs_tools_and_preserves_session_history() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call(
                "search_documents",
                json!("{\"repositoryId\":\" test repo \",\"query\":\".\"}"),
            ),
            json!({"role": "assistant", "content": " Dokument A "}),
            json!({"role": "assistant", "content": "Uppföljning"}),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let client = reqwest::Client::new();
    let health: Value = client
        .get(format!("{}/health", agent.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["ollama"]["ok"], true);
    assert_eq!(health["ollama"]["models"], json!(["test-model"]));

    let (status, body) = send(&client, &agent, request("Visa dokument")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["reply"], "Dokument A");
    assert_eq!(body["toolsUsed"], json!(["search_documents"]));
    assert!(body["error"].is_null());

    let (status, body) = send(&client, &agent, request("Berätta mer")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["reply"], "Uppföljning");

    let state = state.lock().unwrap();
    assert_eq!(state.tools.len(), 2);
    assert_eq!(state.tools[0]["name"], "list_repositories");
    assert_eq!(state.tools[1]["name"], "search_documents");
    assert_eq!(
        state.tools[1]["arguments"],
        json!({"repositoryId": REPO_ID, "query": "-"})
    );
    assert_eq!(state.chats.len(), 3);
    for chat in &state.chats {
        assert_eq!(chat["model"], "test-model");
        assert_eq!(chat["stream"], false);
    }
    let prompt = state.chats[0]["messages"][0]["content"].as_str().unwrap();
    assert!(prompt.contains("Den ser ut sôm ett åkkôrspök"));
    assert!(prompt.contains("Den ä att uschlig men den dôger"));
    assert!(
        state.chats[0]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["function"]["name"] == "review_process_model")
    );
    assert_eq!(state.chats[1]["messages"][3]["role"], "tool");
    assert_eq!(
        state.chats[1]["messages"][3]["tool_name"],
        "search_documents"
    );
    assert_eq!(state.chats[2]["messages"][1]["content"], "Visa dokument");
    assert_eq!(state.chats[2]["messages"][2]["content"], "Dokument A");
    assert_eq!(state.chats[2]["messages"][3]["content"], "Berätta mer");
    drop(state);
    crate::sessions::clear_session("integration-test").unwrap();
}

#[tokio::test]
async fn write_blocked_hint_is_sent_to_ollama() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("search_documents", json!({})),
            json!({"role": "assistant", "content": "Byt inte repository."}),
        ]),
        write_blocked: true,
        ..Default::default()
    }));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let mut body = request("Visa dokument");
    body["sessionId"] = json!("write-blocked-test");
    let (status, result) = send(&reqwest::Client::new(), &agent, body).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(result["toolsUsed"], json!(["search_documents"]));
    let state = state.lock().unwrap();
    assert_eq!(
        state.tools[0]["arguments"],
        json!({"repositoryId": REPO_ID, "query": "-"})
    );
    let tool_content = state.chats[1]["messages"][3]["content"].as_str().unwrap();
    let tool_result: Value = serde_json::from_str(tool_content).unwrap();
    assert!(
        tool_result["hint"]
            .as_str()
            .unwrap()
            .contains("get_write_scope")
    );
    assert_eq!(tool_result["repositoryIdUsed"], REPO_ID);
    drop(state);
    crate::sessions::clear_session("write-blocked-test").unwrap();
}

#[tokio::test]
async fn review_tool_result_is_forwarded_to_ollama() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("review_process_model", json!({"modelId": "model-1"})),
            json!({"role": "assistant", "content": "Den ser ut sôm ett åkkôrspök"}),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let mut body = request("Granska modellen");
    body["sessionId"] = json!("review-test");
    let (status, result) = send(&reqwest::Client::new(), &agent, body).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(result["toolsUsed"], json!(["review_process_model"]));
    assert_eq!(result["reply"], "Den ser ut sôm ett åkkôrspök");
    let state = state.lock().unwrap();
    assert_eq!(
        state.tools[0]["arguments"],
        json!({"repositoryId": REPO_ID, "modelId": "model-1"})
    );
    assert_eq!(state.chats[1]["messages"][3]["content"], "Metodfel");
    drop(state);
    crate::sessions::clear_session("review-test").unwrap();
}

#[tokio::test]
async fn unknown_tool_is_reported_and_round_limit_returns_503() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("list_documents", json!({})),
            call("list_documents", json!({})),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup(state.clone(), 2).await;
    let mut body = request("Visa dokument");
    body["sessionId"] = json!("round-limit-test");
    let (status, result) = send(&reqwest::Client::new(), &agent, body).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        result["error"]
            .as_str()
            .unwrap()
            .contains("Max tool-rundor (2)")
    );
    assert_eq!(result["toolsUsed"], json!([]));
    let state = state.lock().unwrap();
    let tool_result: Value =
        serde_json::from_str(state.chats[1]["messages"][3]["content"].as_str().unwrap()).unwrap();
    assert_eq!(tool_result["error"], "Unknown tool: list_documents");
    assert!(state.tools.is_empty());
    drop(state);
    crate::sessions::clear_session("round-limit-test").unwrap();
}

#[tokio::test]
async fn missing_model_and_invalid_tool_arguments_return_503() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([call("search_documents", json!("{"))]),
        missing_model: true,
        ..Default::default()
    }));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let client = reqwest::Client::new();
    let health: Value = client
        .get(format!("{}/health", agent.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["ollama"]["ok"], false);
    let (status, result) = send(&client, &agent, request("Test")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        result["error"]
            .as_str()
            .unwrap()
            .contains("Ollama-modell saknas")
    );
    state.lock().unwrap().missing_model = false;
    let mut body = request("Test");
    body["sessionId"] = json!("invalid-arguments-test");
    let (status, result) = send(&client, &agent, body).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        result["error"]
            .as_str()
            .unwrap()
            .contains("Ogiltiga argument")
    );
    assert!(state.lock().unwrap().tools.is_empty());
    crate::sessions::clear_session("invalid-arguments-test").unwrap();
}

#[tokio::test]
async fn unavailable_ollama_is_reported_in_health_and_chat() {
    let state = Arc::new(Mutex::new(MockState::default()));
    let (mut mock, agent) = setup(state, 6).await;
    mock.task.abort();
    let _ = (&mut mock.task).await;
    let client = reqwest::Client::new();
    let health: Value = client
        .get(format!("{}/health", agent.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["ollama"]["ok"], false);
    assert!(
        health["ollama"]["error"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );
    let (status, result) = send(&client, &agent, request("Test")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(result["error"].as_str().is_some_and(|s| !s.is_empty()));
}

#[tokio::test]
async fn empty_assistant_reply_returns_503() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([json!({"role": "assistant", "content": " "})]),
        ..Default::default()
    }));
    let (_mock, agent) = setup(state, 6).await;
    let mut body = request("Test");
    body["sessionId"] = json!("empty-reply-test");
    let (status, result) = send(&reqwest::Client::new(), &agent, body).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(result["error"].as_str().unwrap().contains("tomt svar"));
    crate::sessions::clear_session("empty-reply-test").unwrap();
}

#[tokio::test]
async fn mcp_handles_multiline_sse_and_initializes_each_call() {
    let state = Arc::new(Mutex::new(MockState {
        sse_tools: true,
        ..Default::default()
    }));
    let (mock, _agent) = setup(state.clone(), 6).await;
    let config = test_config(&mock.url, 5000, false, 6);
    for _ in 0..2 {
        let result = crate::mcp::call_modelm8_tool(&config, "list_repositories", json!({}))
            .await
            .unwrap();
        assert_eq!(result.text, "repos");
        assert_eq!(result.structured.unwrap()[0]["uuid"], REPO_ID);
    }
    let state = state.lock().unwrap();
    assert_eq!(
        state
            .mcp_methods
            .iter()
            .filter(|m| *m == "initialize")
            .count(),
        2
    );
    assert_eq!(
        state
            .mcp_methods
            .iter()
            .filter(|m| *m == "notifications/initialized")
            .count(),
        2
    );
    assert_eq!(
        state
            .mcp_methods
            .iter()
            .filter(|m| *m == "tools/call")
            .count(),
        2
    );
}

#[tokio::test]
async fn mcp_reports_malformed_responses_and_timeouts() {
    let state = Arc::new(Mutex::new(MockState {
        malformed_tool: true,
        ..Default::default()
    }));
    let (mock, _agent) = setup(state.clone(), 6).await;
    let config = test_config(&mock.url, 2000, false, 6);
    assert!(
        crate::mcp::call_modelm8_tool(&config, "list_repositories", json!({}))
            .await
            .is_err()
    );
    {
        let mut state = state.lock().unwrap();
        state.malformed_tool = false;
        state.tool_delay_ms = 500;
    }
    let config = test_config(&mock.url, 50, false, 6);
    let started = std::time::Instant::now();
    let error = crate::mcp::call_modelm8_tool(&config, "list_repositories", json!({}))
        .await
        .unwrap_err();
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
    assert!(!error.to_string().is_empty());
}
