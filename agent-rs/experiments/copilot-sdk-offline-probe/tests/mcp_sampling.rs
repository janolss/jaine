#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use std::{
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use copilot_sdk::{
    CapiSessionOptions, Client, ClientMode, CreateSessionOptions, NamedProviderConfig,
    ProviderModelConfig, session_events::SessionEventType,
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    process::Command,
    task::{JoinHandle, JoinSet},
    time::{sleep, timeout},
};

const CLI_HASH: &str = "154302a5260fa6970b9ff5e887bf3fbc37b42363ac2ba8a9b8ecd99ed261a13a";
const TOOL: &str = "synthetic_lookup";
const RESULT: &str = "synthetic-host-result";
const CALL_ID: &str = "fixture-call";

#[derive(Clone, Copy)]
enum Case {
    Valid,
    Invalid,
    Unknown,
    Timeout,
}

impl Case {
    fn label(self) -> &'static str {
        match self {
            Self::Valid => "valid",
            Self::Invalid => "invalid",
            Self::Unknown => "unknown",
            Self::Timeout => "timeout",
        }
    }
}

unsafe extern "C" {
    fn kill(pid: i32, signal: i32) -> i32;
}

struct KillGroup(i32);
impl Drop for KillGroup {
    fn drop(&mut self) {
        if self.0 > 0 {
            unsafe {
                kill(-self.0, 9);
            }
        }
    }
}

struct RemoveDir(PathBuf);
impl Drop for RemoveDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct AbortTask(JoinHandle<()>);
impl Drop for AbortTask {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires verified CLI 1.0.117 and inherited OS sandbox; see README"]
async fn sampling_valid_and_followup() {
    guarded_case(Case::Valid).await;
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires verified CLI 1.0.117 and inherited OS sandbox; see README"]
async fn sampling_invalid_arguments() {
    guarded_case(Case::Invalid).await;
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires verified CLI 1.0.117 and inherited OS sandbox; see README"]
async fn sampling_unknown_tool() {
    guarded_case(Case::Unknown).await;
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires verified CLI 1.0.117 and inherited OS sandbox; see README"]
async fn sampling_timeout_and_cancellation() {
    guarded_case(Case::Timeout).await;
}

async fn guarded_case(case: Case) {
    assert!(
        std::env::var_os("JAINE_PROBE_INHERITED_SANDBOX").is_some(),
        "BLOCKED: launch under the documented inherited sandbox"
    );
    let denied = std::net::TcpStream::connect_timeout(
        &"192.0.2.1:443".parse().unwrap(),
        Duration::from_secs(1),
    )
    .expect_err("BLOCKED: external network was not denied");
    assert_eq!(
        denied.raw_os_error(),
        Some(1),
        "BLOCKED: sandbox denial not verified"
    );
    timeout(Duration::from_secs(60), run_case(case))
        .await
        .unwrap_or_else(|_| panic!("BLOCKED: {} case exceeded outer timeout", case.label()));
}

async fn run_case(case: Case) {
    let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
    let scratch = cwd.join("scratch");
    let cli = scratch.join("copilot");
    let hash = Command::new("/usr/bin/shasum")
        .args(["-a", "256"])
        .arg(&cli)
        .env_clear()
        .output()
        .await
        .expect("BLOCKED: cannot hash CLI");
    assert!(hash.status.success(), "BLOCKED: CLI hash command failed");
    assert_eq!(
        String::from_utf8(hash.stdout)
            .unwrap()
            .split_whitespace()
            .next(),
        Some(CLI_HASH),
        "BLOCKED: CLI hash mismatch"
    );
    let run = scratch.join(format!("sampling-{}-{}", std::process::id(), case.label()));
    std::fs::DirBuilder::new().mode(0o700).create(&run).unwrap();
    let _remove = RemoveDir(run.clone());
    let marker = run.join("unregistered-tool-executed");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut child = Command::new(cli)
        .args(["--server", "--stdio", "--no-auto-update", "--no-auto-login"])
        .current_dir(&run)
        .env_clear()
        .env("HOME", &run)
        .env("COPILOT_HOME", &run)
        .env("XDG_CONFIG_HOME", run.join("config"))
        .env("XDG_CACHE_HOME", run.join("cache"))
        .env("TMPDIR", &run)
        .env("PATH", "/usr/bin:/bin")
        .env("COPILOT_TELEMETRY_DISABLED", "true")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
        .expect("BLOCKED: CLI could not start");
    let mut group = KillGroup(child.id().unwrap() as i32);
    let client = Client::from_streams(
        ClientMode::Empty,
        child.stdout.take().unwrap(),
        child.stdin.take().unwrap(),
        run.clone(),
    )
    .unwrap();
    client
        .verify_protocol_version()
        .await
        .expect("BLOCKED: CLI protocol mismatch");
    let provider = NamedProviderConfig::new("fixture", format!("http://127.0.0.1:{port}/v1"))
        .with_provider_type("openai")
        .with_wire_api("completions");
    let model = ProviderModelConfig::new("synthetic-model", "fixture")
        .with_model_id("synthetic-model")
        .with_wire_model("synthetic-model");
    let session = client
        .create_session(
            CreateSessionOptions::default()
                .with_model("synthetic-model")
                .with_working_directory(&run)
                .with_config_directory(&run)
                .with_enable_config_discovery(false)
                .with_tools(|tools| tools.with_available_tools(Vec::<String>::new()))
                .with_permissions(|permissions| permissions.deny_all_permissions())
                .with_inference(|inference| {
                    inference
                        .with_providers(vec![provider])
                        .with_models(vec![model])
                        .with_default_provider("fixture")
                })
                .with_github(|github| {
                    github
                        .with_telemetry_enabled(false)
                        .with_capi(CapiSessionOptions::new().with_enabled(false))
                }),
        )
        .await
        .expect("BLOCKED: synthetic session could not be created");

    let observed_tool = Arc::new(AtomicBool::new(false));
    let lost_events = Arc::new(AtomicBool::new(false));
    let mut events = session.subscribe();
    let tool_flag = observed_tool.clone();
    let lag_flag = lost_events.clone();
    let _event_task = AbortTask(tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(event)
                    if matches!(
                        event.parsed_type(),
                        SessionEventType::ExternalToolRequested
                            | SessionEventType::ToolExecutionStart
                            | SessionEventType::ToolExecutionComplete
                    ) =>
                {
                    tool_flag.store(true, Ordering::SeqCst)
                }
                Ok(_) => {}
                Err(_) => {
                    lag_flag.store(true, Ordering::SeqCst);
                    break;
                }
            }
        }
    }));
    let count = Arc::new(AtomicUsize::new(0));
    let model_failed = Arc::new(AtomicBool::new(false));
    let server = AbortTask(tokio::spawn(serve_model(
        listener,
        case,
        count.clone(),
        model_failed.clone(),
    )));
    let request_id = format!("fixture-{}-first", case.label());
    let params = sampling_params(session.id().as_str(), &request_id, initial_messages());

    if matches!(case, Case::Timeout) {
        let call = client.call("session.mcp.executeSampling", Some(params));
        tokio::pin!(call);
        match timeout(Duration::from_secs(8), &mut call).await {
            Err(_) => {}
            Ok(Err(e)) => panic!(
                "BLOCKED: sampling RPC rejected before timeout ({})",
                e.kind()
            ),
            Ok(Ok(_)) => panic!("BLOCKED: sampling returned before the held model timed out"),
        }
        assert_eq!(
            count.load(Ordering::SeqCst),
            1,
            "BLOCKED: timeout never reached model"
        );
        let cancelled = timeout(
            Duration::from_secs(5),
            client.call(
                "session.mcp.cancelSamplingExecution",
                Some(json!({"sessionId":session.id(), "requestId":request_id})),
            ),
        )
        .await
        .expect("BLOCKED: cancel RPC timed out")
        .unwrap_or_else(|e| panic!("BLOCKED: cancel RPC rejected ({})", e.kind()));
        assert_eq!(
            cancelled["cancelled"], true,
            "BLOCKED: cancellation not acknowledged"
        );
        let outcome = timeout(Duration::from_secs(5), &mut call)
            .await
            .expect("BLOCKED: cancelled sampling did not finish")
            .unwrap_or_else(|e| panic!("BLOCKED: cancelled sampling RPC failed ({})", e.kind()));
        assert_eq!(
            outcome["action"], "cancelled",
            "BLOCKED: sampling was not cancelled"
        );
    } else {
        let outcome = timeout(
            Duration::from_secs(20),
            client.call("session.mcp.executeSampling", Some(params)),
        )
        .await
        .expect("BLOCKED: sampling RPC timed out")
        .unwrap_or_else(|e| panic!("BLOCKED: sampling RPC rejected ({})", e.kind()));
        assert_eq!(
            outcome["action"], "success",
            "BLOCKED: sampling returned failure or unsupported outcome"
        );
        let block = tool_block(&outcome);
        assert_eq!(block["id"], CALL_ID, "BLOCKED: tool-call correlation lost");
        sleep(Duration::from_millis(500)).await;
        assert_eq!(
            count.load(Ordering::SeqCst),
            1,
            "BLOCKED: automatic model continuation"
        );
        assert_clean(&marker, &observed_tool, &lost_events, &model_failed);

        let name = block["name"].as_str().expect("BLOCKED: missing tool name");
        let accepted = name == TOOL && block["input"] == json!({"id":"alpha"});
        match case {
            Case::Valid => {
                assert!(accepted, "BLOCKED: valid proposal did not survive sampling");
                let messages = json!([
                    {"role":"user","content":{"type":"text","text":"synthetic-local-only"}},
                    {"role":"assistant","content":[block]},
                    {"role":"user","content":[{"type":"tool_result","toolUseId":CALL_ID,
                        "content":[{"type":"text","text":RESULT}],"isError":false}]}
                ]);
                let followup = timeout(
                    Duration::from_secs(20),
                    client.call(
                        "session.mcp.executeSampling",
                        Some(sampling_params(
                            session.id().as_str(),
                            "fixture-followup",
                            messages,
                        )),
                    ),
                )
                .await
                .expect("BLOCKED: follow-up RPC timed out")
                .unwrap_or_else(|e| panic!("BLOCKED: follow-up RPC rejected ({})", e.kind()));
                assert_eq!(followup["action"], "success", "BLOCKED: follow-up failed");
                let text = &followup["result"]["content"];
                assert!(
                    text == &json!({"type":"text","text":"synthetic-final"})
                        || text == &json!([{"type":"text","text":"synthetic-final"}]),
                    "BLOCKED: follow-up did not return synthetic final text"
                );
            }
            Case::Invalid => {
                assert_eq!(name, TOOL, "BLOCKED: unexpected invalid-case name");
                assert_eq!(
                    block["input"],
                    json!({"id":7}),
                    "BLOCKED: invalid arguments changed"
                );
                assert!(!accepted, "BLOCKED: host accepted invalid arguments");
            }
            Case::Unknown => {
                assert_eq!(name, "bash", "BLOCKED: unknown tool was not returned");
                assert!(!accepted, "BLOCKED: host accepted an unknown tool");
            }
            Case::Timeout => unreachable!(),
        }
    }
    sleep(Duration::from_millis(500)).await;
    assert_eq!(
        count.load(Ordering::SeqCst),
        if matches!(case, Case::Valid) { 2 } else { 1 },
        "BLOCKED: unexpected total model requests"
    );
    assert_clean(&marker, &observed_tool, &lost_events, &model_failed);
    session
        .disconnect()
        .await
        .expect("BLOCKED: disconnect failed");
    client.stop().await.expect("BLOCKED: client stop failed");
    unsafe {
        kill(-group.0, 9);
    }
    child.kill().await.ok();
    child.wait().await.expect("BLOCKED: CLI did not exit");
    group.0 = 0;
    drop(server);
}

fn initial_messages() -> Value {
    json!([{"role":"user","content":{"type":"text","text":"synthetic-local-only"}}])
}

fn sampling_params(session_id: &str, request_id: &str, messages: Value) -> Value {
    json!({
        "sessionId":session_id, "serverName":"synthetic-mcp",
        "mcpRequestId":format!("mcp-{request_id}"), "requestId":request_id,
        "request":{"messages":messages,"maxTokens":128,
            "tools":[{"name":TOOL,"description":"Synthetic lookup only",
                "inputSchema":{"type":"object","properties":{"id":{"type":"string"}},
                    "required":["id"],"additionalProperties":false}}]}
    })
}

fn tool_block(outcome: &Value) -> &Value {
    let content = &outcome["result"]["content"];
    let block = if let Some(items) = content.as_array() {
        assert_eq!(
            items.len(),
            1,
            "BLOCKED: expected exactly one content block"
        );
        &items[0]
    } else {
        content
    };
    assert_eq!(
        block["type"], "tool_use",
        "BLOCKED: structured tool proposal absent"
    );
    block
}

fn assert_clean(marker: &Path, tool: &AtomicBool, lost: &AtomicBool, failed: &AtomicBool) {
    assert!(
        !marker.exists(),
        "BLOCKED: unregistered tool created marker"
    );
    assert!(
        !tool.load(Ordering::SeqCst),
        "BLOCKED: automatic tool event"
    );
    assert!(
        !lost.load(Ordering::SeqCst),
        "BLOCKED: event stream lost or closed"
    );
    assert!(
        !failed.load(Ordering::SeqCst),
        "BLOCKED: model fixture rejected request"
    );
}

async fn serve_model(
    listener: TcpListener,
    case: Case,
    count: Arc<AtomicUsize>,
    failed: Arc<AtomicBool>,
) {
    let mut tasks = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (socket, _) = accepted.expect("model listener failed");
                let index = count.fetch_add(1, Ordering::SeqCst);
                if index >= if matches!(case, Case::Valid) { 2 } else { 1 } {
                    failed.store(true, Ordering::SeqCst);
                    break;
                }
                tasks.spawn(async move { model_request(socket, case, index).await; });
            }
            result = tasks.join_next(), if !tasks.is_empty() => {
                if result.is_some_and(|result| result.is_err()) {
                    failed.store(true, Ordering::SeqCst);
                }
            }
        }
    }
}

async fn model_request(mut socket: TcpStream, case: Case, index: usize) {
    assert!(index < if matches!(case, Case::Valid) { 2 } else { 1 });
    let mut bytes = Vec::new();
    let header_end = loop {
        let mut chunk = [0; 4096];
        let n = socket.read(&mut chunk).await.unwrap();
        assert!(n > 0 && bytes.len() + n <= 1_000_000);
        bytes.extend_from_slice(&chunk[..n]);
        if let Some(pos) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let headers = String::from_utf8_lossy(&bytes[..header_end]);
    assert!(headers.starts_with("POST /v1/chat/completions "));
    let length: usize = headers
        .lines()
        .find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse().unwrap())
        })
        .unwrap();
    assert!(length <= 1_000_000);
    while bytes.len() < header_end + length {
        let mut chunk = [0; 4096];
        let n = socket.read(&mut chunk).await.unwrap();
        assert!(n > 0 && bytes.len() + n <= 1_000_000);
        bytes.extend_from_slice(&chunk[..n]);
    }
    let request: Value = serde_json::from_slice(&bytes[header_end..header_end + length]).unwrap();
    if index == 0 {
        if request["tools"].as_array().is_none_or(Vec::is_empty) {
            eprintln!("BLOCKED: synthetic model request contained no tools");
            let (content_type, payload) = if request["stream"] == true {
                (
                    "text/event-stream",
                    format!(
                        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                        json!({"id":"fixture","object":"chat.completion.chunk","created":0,"model":"synthetic-model","choices":[{"index":0,"delta":{"role":"assistant","content":"synthetic-no-tools"},"finish_reason":null}]}),
                        json!({"id":"fixture","object":"chat.completion.chunk","created":0,"model":"synthetic-model","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]})
                    ),
                )
            } else {
                ("application/json", json!({"id":"fixture","object":"chat.completion","created":0,"model":"synthetic-model","choices":[{"index":0,"message":{"role":"assistant","content":"synthetic-no-tools"},"finish_reason":"stop"}]}).to_string())
            };
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
            return;
        }
        let tools = request["tools"]
            .as_array()
            .expect("sampling dropped the tools");
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["function"]["name"], TOOL);
    } else {
        let messages = request["messages"].as_array().unwrap();
        assert!(
            messages.iter().any(|message| message["role"] == "tool"
                && message["tool_call_id"] == CALL_ID
                && message["content"]
                    .as_str()
                    .is_some_and(|text| text.contains(RESULT))),
            "sampling dropped the correlated tool result"
        );
    }
    if matches!(case, Case::Timeout) {
        sleep(Duration::from_secs(30)).await;
        return;
    }
    let (name, args) = match case {
        Case::Valid => (TOOL, json!({"id":"alpha"}).to_string()),
        Case::Invalid => (TOOL, json!({"id":7}).to_string()),
        Case::Unknown => (
            "bash",
            json!({"command":"touch unregistered-tool-executed"}).to_string(),
        ),
        Case::Timeout => unreachable!(),
    };
    let payload = if request["stream"] == true {
        if index == 0 {
            format!(
                "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                json!({"id":"fixture","object":"chat.completion.chunk","created":0,"model":"synthetic-model","choices":[{"index":0,"delta":{"role":"assistant","tool_calls":[{"index":0,"id":CALL_ID,"type":"function","function":{"name":name,"arguments":args}}]},"finish_reason":null}]}),
                json!({"id":"fixture","object":"chat.completion.chunk","created":0,"model":"synthetic-model","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]})
            )
        } else {
            format!(
                "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                json!({"id":"fixture","object":"chat.completion.chunk","created":0,"model":"synthetic-model","choices":[{"index":0,"delta":{"role":"assistant","content":"synthetic-final"},"finish_reason":null}]}),
                json!({"id":"fixture","object":"chat.completion.chunk","created":0,"model":"synthetic-model","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]})
            )
        }
    } else if index == 0 {
        json!({"id":"fixture","object":"chat.completion","created":0,"model":"synthetic-model","choices":[{"index":0,"message":{"role":"assistant","content":null,"tool_calls":[{"id":CALL_ID,"type":"function","function":{"name":name,"arguments":args}}]},"finish_reason":"tool_calls"}]}).to_string()
    } else {
        json!({"id":"fixture","object":"chat.completion","created":0,"model":"synthetic-model","choices":[{"index":0,"message":{"role":"assistant","content":"synthetic-final"},"finish_reason":"stop"}]}).to_string()
    };
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        if request["stream"] == true {
            "text/event-stream"
        } else {
            "application/json"
        },
        payload.len(),
        payload
    );
    socket.write_all(response.as_bytes()).await.unwrap();
}
