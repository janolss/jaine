use std::collections::VecDeque;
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

const REPO_ID: &str = "12345678-1234-1234-1234-123456789abc";

#[derive(Default)]
struct MockState {
    replies: VecDeque<Value>,
    chats: Vec<Value>,
    tools: Vec<Value>,
    write_blocked: bool,
    missing_model: bool,
    sse_tools: bool,
    malformed_tool: bool,
    tool_delay_ms: u64,
    mcp_methods: Vec<String>,
}

type Shared = Arc<Mutex<MockState>>;

async fn tags(State(state): State<Shared>) -> Json<Value> {
    let state = state.lock().unwrap();
    Json(if state.missing_model {
        json!({"models": []})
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

fn test_config(url: &str, mcp_timeout_ms: u64, use_llm: bool, max_tool_rounds: usize) -> Config {
    Config {
        port: 0,
        agent_token: "test-token".into(),
        modelm8_url: format!("{url}/mcp"),
        mcp_timeout_ms,
        ollama_base_url: url.to_string(),
        ollama_model: "test-model".into(),
        ollama_timeout_ms: 5000,
        use_llm,
        max_tool_rounds,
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
    let (status, invalid) = send(&client, &agent, request(" ")).await;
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
    crate::sessions::clear_session("integration-test");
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
    crate::sessions::clear_session("write-blocked-test");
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
    crate::sessions::clear_session("review-test");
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
    crate::sessions::clear_session("round-limit-test");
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
    crate::sessions::clear_session("invalid-arguments-test");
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
    crate::sessions::clear_session("empty-reply-test");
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
