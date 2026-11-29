#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

#[path = "../src/synthetic_sampling.rs"]
mod synthetic_sampling;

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
    CapiSessionOptions, Client, ClientMode, CreateSessionOptions, IndexMap, McpServerConfig,
    McpStdioServerConfig, NamedProviderConfig, ProviderModelConfig,
    session_events::SessionEventType,
};
use serde_json::{Value, json};
use synthetic_sampling::{MCP_ID, SERVER, TOOL, TOOL_ID, sampling_request};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    process::Command,
    task::JoinHandle,
    time::{sleep, timeout},
};

const CLI_HASH: &str = "154302a5260fa6970b9ff5e887bf3fbc37b42363ac2ba8a9b8ecd99ed261a13a";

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
#[ignore = "requires verified CLI, built fixture server and inherited OS sandbox; see README"]
async fn genuine_mcp_sampling_handshake() {
    assert!(
        std::env::var_os("JAINE_PROBE_INHERITED_SANDBOX").is_some(),
        "BLOCKED: launch under documented inherited sandbox"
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
    timeout(Duration::from_secs(75), run_probe())
        .await
        .expect("BLOCKED: handshake probe exceeded timeout");
}

async fn run_probe() {
    let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
    let scratch = cwd.join("scratch");
    let cli = scratch.join("copilot");
    let server = PathBuf::from(
        std::env::var_os("JAINE_MCP_SERVER_BIN").expect("BLOCKED: server binary path missing"),
    );
    assert!(
        server.is_absolute(),
        "BLOCKED: server binary path must be absolute"
    );
    let server = server
        .canonicalize()
        .expect("BLOCKED: server binary unavailable");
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
    let run = scratch.join(format!("sampling-handshake-{}", std::process::id()));
    std::fs::DirBuilder::new().mode(0o700).create(&run).unwrap();
    let _remove = RemoveDir(run.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let count = Arc::new(AtomicUsize::new(0));
    let model_bad = Arc::new(AtomicBool::new(false));
    let model = AbortTask(tokio::spawn(model_server(
        listener,
        count.clone(),
        model_bad.clone(),
    )));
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
    let model_config = ProviderModelConfig::new("synthetic-model", "fixture")
        .with_model_id("synthetic-model")
        .with_wire_model("synthetic-model");
    let servers = IndexMap::from([(
        SERVER.to_owned(),
        McpServerConfig::Stdio(McpStdioServerConfig {
            tools: Some(vec!["*".to_owned()]),
            command: server.to_string_lossy().to_string(),
            args: vec![run.to_string_lossy().to_string()],
            working_directory: Some(run.to_string_lossy().to_string()),
            ..McpStdioServerConfig::default()
        }),
    )]);
    let session = client
        .create_session(
            CreateSessionOptions::default()
                .with_model("synthetic-model")
                .with_working_directory(&run)
                .with_config_directory(&run)
                .with_enable_config_discovery(false)
                .with_tools(|tools| tools.with_available_tools(Vec::<String>::new()))
                .with_permissions(|permissions| permissions.deny_all_permissions())
                .with_mcp(|mcp| mcp.with_servers(servers))
                .with_inference(|inference| {
                    inference
                        .with_providers(vec![provider])
                        .with_models(vec![model_config])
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

    let mut events = session.subscribe();
    let interest = timeout(
        Duration::from_secs(8),
        client.call(
            "session.eventLog.registerInterest",
            Some(json!({"sessionId":session.id(),"eventType":"sampling.requested"})),
        ),
    )
    .await
    .expect("BLOCKED: interest registration timed out")
    .unwrap_or_else(|e| panic!("BLOCKED: interest registration rejected ({})", e.kind()));
    let handle = interest["handle"]
        .as_str()
        .filter(|s| !s.is_empty())
        .expect("BLOCKED: missing interest handle")
        .to_owned();

    if !run.join("handshake.json").is_file() {
        timeout(
            Duration::from_secs(10),
            client.call("session.mcp.list", Some(json!({"sessionId":session.id()}))),
        )
        .await
        .expect("BLOCKED: MCP server startup timed out")
        .unwrap_or_else(|e| panic!("BLOCKED: MCP server startup rejected ({})", e.kind()));
    }
    let handshake = wait_state(&run.join("handshake.json"), Duration::from_secs(10)).await;
    let protocol = handshake["protocolVersion"]
        .as_str()
        .expect("BLOCKED: missing protocol");
    let sampling = handshake["sampling"]
        .as_bool()
        .expect("BLOCKED: missing sampling state");
    let tools = handshake["samplingTools"]
        .as_bool()
        .expect("BLOCKED: missing tools state");
    eprintln!("MCP handshake: protocol={protocol}, sampling={sampling}, sampling.tools={tools}");
    assert!(
        sampling && tools,
        "BLOCKED: MCP client did not advertise sampling.tools; no sampling request sent"
    );
    assert_eq!(
        count.load(Ordering::SeqCst),
        0,
        "BLOCKED: unexpected model request before sampling"
    );
    std::fs::write(run.join("go"), b"go").unwrap();

    let event = timeout(Duration::from_secs(12), async {
        loop {
            let event = events
                .recv()
                .await
                .expect("BLOCKED: event stream closed or lagged");
            match event.parsed_type() {
                SessionEventType::SamplingRequested => break event,
                SessionEventType::ExternalToolRequested
                | SessionEventType::ToolExecutionStart
                | SessionEventType::ToolExecutionComplete => {
                    panic!("BLOCKED: unexpected automatic tool event")
                }
                _ => {}
            }
        }
    })
    .await
    .expect("BLOCKED: genuine sampling event not received");
    assert_eq!(event.data["serverName"], SERVER, "BLOCKED: wrong server");
    assert_eq!(
        event.data["mcpRequestId"], MCP_ID,
        "BLOCKED: wrong MCP request ID"
    );
    let event_id = event.data["requestId"]
        .as_str()
        .filter(|id| !id.is_empty())
        .expect("BLOCKED: missing pending sampling ID")
        .to_owned();
    if let Some(request) = event.data.get("request") {
        assert_eq!(
            request,
            &sampling_request(),
            "BLOCKED: event request differs from server"
        );
    }
    assert_eq!(
        count.load(Ordering::SeqCst),
        0,
        "BLOCKED: automatic sampling before approval"
    );
    let bad_event = Arc::new(AtomicBool::new(false));
    let bad_event_task = bad_event.clone();
    let watcher = AbortTask(tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(event)
                    if matches!(
                        event.parsed_type(),
                        SessionEventType::SamplingRequested
                            | SessionEventType::ExternalToolRequested
                            | SessionEventType::ToolExecutionStart
                            | SessionEventType::ToolExecutionComplete
                    ) =>
                {
                    bad_event_task.store(true, Ordering::SeqCst)
                }
                Ok(_) => {}
                Err(_) => {
                    bad_event_task.store(true, Ordering::SeqCst);
                    break;
                }
            }
        }
    }));
    let outcome = timeout(
        Duration::from_secs(20),
        client.call(
            "session.mcp.executeSampling",
            Some(
                json!({"sessionId":session.id(),"serverName":SERVER,"mcpRequestId":MCP_ID,
            "requestId":"synthetic-execution-1","request":sampling_request()}),
            ),
        ),
    )
    .await
    .expect("BLOCKED: sampling execution timed out")
    .unwrap_or_else(|e| panic!("BLOCKED: sampling execution rejected ({})", e.kind()));
    assert_eq!(
        outcome["action"], "success",
        "BLOCKED: sampling execution failed"
    );
    let result = &outcome["result"];
    assert_eq!(
        result["role"], "assistant",
        "BLOCKED: unexpected sampling role"
    );
    let content = &result["content"];
    let block = if let Some(items) = content.as_array() {
        assert_eq!(items.len(), 1, "BLOCKED: expected one content block");
        &items[0]
    } else {
        content
    };
    assert_eq!(
        block["type"], "tool_use",
        "BLOCKED: structured tool proposal absent"
    );
    assert_eq!(block["id"], TOOL_ID, "BLOCKED: tool-call ID lost");
    assert_eq!(block["name"], TOOL, "BLOCKED: unknown tool proposal");
    assert_eq!(
        block["input"],
        json!({"id":"alpha"}),
        "BLOCKED: invalid tool arguments"
    );
    sleep(Duration::from_millis(500)).await;
    assert_clean(&run, &count, &model_bad, &bad_event);

    let handled = timeout(
        Duration::from_secs(8),
        client.call(
            "session.ui.handlePendingSampling",
            Some(json!({"sessionId":session.id(),"requestId":event_id,"response":result})),
        ),
    )
    .await
    .expect("BLOCKED: pending sampling response timed out")
    .unwrap_or_else(|e| panic!("BLOCKED: pending sampling response rejected ({})", e.kind()));
    assert_eq!(
        handled["success"], true,
        "BLOCKED: pending sampling not resolved"
    );
    let response = wait_state(&run.join("response.json"), Duration::from_secs(8)).await;
    assert_eq!(
        response["matchingToolResult"], true,
        "BLOCKED: MCP response or correlation mismatch"
    );
    sleep(Duration::from_millis(500)).await;
    assert_clean(&run, &count, &model_bad, &bad_event);
    let released = timeout(
        Duration::from_secs(5),
        client.call(
            "session.eventLog.releaseInterest",
            Some(json!({"sessionId":session.id(),"handle":handle})),
        ),
    )
    .await
    .expect("BLOCKED: interest release timed out")
    .unwrap_or_else(|e| panic!("BLOCKED: interest release rejected ({})", e.kind()));
    assert_eq!(
        released["success"], true,
        "BLOCKED: interest release failed"
    );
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
    drop(watcher);
    drop(model);
}

fn assert_clean(run: &Path, count: &AtomicUsize, model_bad: &AtomicBool, event_bad: &AtomicBool) {
    assert_eq!(
        count.load(Ordering::SeqCst),
        1,
        "BLOCKED: unexpected model request count"
    );
    assert!(
        !model_bad.load(Ordering::SeqCst),
        "BLOCKED: model request invalid"
    );
    assert!(
        !event_bad.load(Ordering::SeqCst),
        "BLOCKED: tool, duplicate sampling or event loss"
    );
    assert!(
        !run.join("unexpected-tool.json").exists(),
        "BLOCKED: MCP tool invocation"
    );
}

async fn wait_state(path: &Path, duration: Duration) -> Value {
    timeout(duration, async {
        loop {
            if let Ok(data) = std::fs::read(path) {
                assert!(data.len() <= 4096, "BLOCKED: oversized fixture state");
                return serde_json::from_slice(&data).expect("BLOCKED: invalid fixture state");
            }
            sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("BLOCKED: fixture state not received")
}

async fn model_server(listener: TcpListener, count: Arc<AtomicUsize>, bad: Arc<AtomicBool>) {
    loop {
        let (socket, _) = listener.accept().await.expect("model listener failed");
        if count.fetch_add(1, Ordering::SeqCst) != 0 {
            bad.store(true, Ordering::SeqCst);
            return;
        }
        if !matches!(
            timeout(Duration::from_secs(15), model_request(socket)).await,
            Ok(Ok(()))
        ) {
            bad.store(true, Ordering::SeqCst);
            return;
        }
    }
}

async fn model_request(mut socket: TcpStream) -> Result<(), &'static str> {
    let mut bytes = Vec::new();
    let header_end = loop {
        let mut chunk = [0; 4096];
        let n = socket.read(&mut chunk).await.map_err(|_| "read")?;
        if n == 0 || bytes.len() + n > 1_000_000 {
            return Err("headers");
        }
        bytes.extend_from_slice(&chunk[..n]);
        if let Some(pos) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let headers = std::str::from_utf8(&bytes[..header_end]).map_err(|_| "headers")?;
    if !headers.starts_with("POST /v1/chat/completions ") {
        return Err("path");
    }
    let length: usize = headers
        .lines()
        .find_map(|line| {
            let (key, value) = line.split_once(':')?;
            if key.eq_ignore_ascii_case("content-length") {
                value.trim().parse().ok()
            } else {
                None
            }
        })
        .ok_or("length")?;
    if length > 1_000_000 {
        return Err("length");
    }
    while bytes.len() < header_end + length {
        let mut chunk = [0; 4096];
        let n = socket.read(&mut chunk).await.map_err(|_| "read")?;
        if n == 0 || bytes.len() + n > 1_000_000 {
            return Err("body");
        }
        bytes.extend_from_slice(&chunk[..n]);
    }
    let request: Value =
        serde_json::from_slice(&bytes[header_end..header_end + length]).map_err(|_| "json")?;
    let tools = request["tools"].as_array();
    let valid = tools.is_some_and(|tools| {
        tools.len() == 1
            && tools[0]["function"]["name"] == TOOL
            && tools[0]["function"]["parameters"] == sampling_request()["tools"][0]["inputSchema"]
    });
    if !valid {
        eprintln!("BLOCKED: synthetic model request has missing or changed tools");
    }
    let streaming = request["stream"] == true;
    let payload = if streaming {
        let delta = if valid {
            json!({"role":"assistant","tool_calls":[{"index":0,"id":TOOL_ID,"type":"function",
                "function":{"name":TOOL,"arguments":"{\"id\":\"alpha\"}"}}]})
        } else {
            json!({"role":"assistant","content":"synthetic-no-tools"})
        };
        format!(
            "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
            json!({"id":"fixture","object":"chat.completion.chunk","created":0,"model":"synthetic-model",
                "choices":[{"index":0,"delta":delta,"finish_reason":null}]}),
            json!({"id":"fixture","object":"chat.completion.chunk","created":0,"model":"synthetic-model",
                "choices":[{"index":0,"delta":{},"finish_reason":if valid {"tool_calls"} else {"stop"}}]})
        )
    } else {
        let message = if valid {
            json!({"role":"assistant","content":null,"tool_calls":[{"id":TOOL_ID,"type":"function",
                "function":{"name":TOOL,"arguments":"{\"id\":\"alpha\"}"}}]})
        } else {
            json!({"role":"assistant","content":"synthetic-no-tools"})
        };
        json!({"id":"fixture","object":"chat.completion","created":0,"model":"synthetic-model",
            "choices":[{"index":0,"message":message,"finish_reason":if valid {"tool_calls"} else {"stop"}}]}).to_string()
    };
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        if streaming {
            "text/event-stream"
        } else {
            "application/json"
        },
        payload.len(),
        payload
    );
    socket
        .write_all(response.as_bytes())
        .await
        .map_err(|_| "write")?;
    if valid {
        Ok(())
    } else {
        Err("tools missing or changed")
    }
}
