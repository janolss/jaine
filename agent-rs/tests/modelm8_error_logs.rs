use axum::{Json, Router, extract::State, http::StatusCode, routing::post};
use serde_json::{Value, json};
use std::{
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{net::TcpListener, process::Command};

const SECRET: &str = "synthetic-secret-trace-log";

async fn mcp(
    State(calls): State<Arc<AtomicUsize>>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let response = match body["method"].as_str().unwrap() {
        "initialize" => json!({"jsonrpc":"2.0", "id":body["id"], "result":{
            "protocolVersion":"2025-11-25", "capabilities":{"tools":{}},
            "serverInfo":{"name":"mock","version":"1"}
        }}),
        "tools/call" if calls.fetch_add(1, Ordering::SeqCst) == 0 => json!({
            "jsonrpc":"2.0", "id":body["id"], "result":{"isError":true,
                "content":[{"type":"text","text":format!("2c8 API GET /{SECRET} failed with 500: {SECRET}")}],
                "structuredContent":{"secret":SECRET}}
        }),
        "tools/call" => json!({"jsonrpc":"2.0", "id":body["id"],
            "error":{"code":-32603, "message":SECRET, "data":SECRET}}),
        _ => return (StatusCode::ACCEPTED, Json(json!({}))),
    };
    (StatusCode::OK, Json(response))
}

#[tokio::test]
async fn real_agent_logs_do_not_include_modelm8_errors_even_at_trace() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = listener.local_addr().unwrap();
    let mock = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new()
                .route("/mcp", post(mcp))
                .with_state(Arc::new(AtomicUsize::new(0))),
        )
        .await
        .unwrap()
    });
    let reservation = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = reservation.local_addr().unwrap().port();
    drop(reservation);
    let mut command = Command::new(env!("CARGO_BIN_EXE_jaine-agent"));
    command.env_clear();
    if cfg!(windows) {
        // Windows needs these to load system DLLs and to resolve executables.
        for key in ["SystemRoot", "PATHEXT", "ComSpec"] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
    }
    let mut child = command
        .env("PORT", port.to_string())
        .env("AGENT_TOKEN", "test-token")
        .env("MODELM8_URL", format!("http://{mock_addr}/mcp"))
        .env("USE_LLM", "false")
        .env("SOURCE_GROUNDED", "false")
        .env("RUST_LOG", "trace,rmcp=trace")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let client = reqwest::Client::new();
    let base = format!("http://127.0.0.1:{port}");
    let ready = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if client.get(format!("{base}/health")).send().await.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(ready.is_ok(), "agent did not start");
    for expected in ["HTTP 500", "request failed"] {
        let response = client
            .post(format!("{base}/v1/chat"))
            .bearer_auth("test-token")
            .json(&json!({"sessionId":"trace-log", "message":"lista repon",
                "context":{"repositoryId":"12345678-1234-1234-1234-123456789abc"}}))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(response.contains(expected), "{response}");
        assert!(!response.contains(SECRET), "{response}");
    }
    child.start_kill().unwrap();
    let output = child.wait_with_output().await.unwrap();
    mock.abort();
    let logs = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!logs.contains(SECRET), "{logs}");
}
