#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use std::{
    os::unix::fs::DirBuilderExt,
    path::PathBuf,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use copilot_sdk::{
    CapiSessionOptions, Client, ClientMode, CreateSessionOptions, Error, ErrorKind,
    NamedProviderConfig, ProviderModelConfig,
    rpc::{
        ProviderEndpointTransport, ProviderEndpointType, ProviderEndpointWireApi,
        ProviderGetEndpointRequest,
    },
    session_events::SessionEventType,
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    process::Command,
    task::JoinHandle,
    time::{sleep, timeout},
};

const CLI_HASH: &str = "154302a5260fa6970b9ff5e887bf3fbc37b42363ac2ba8a9b8ecd99ed261a13a";
const TOOL: &str = "synthetic_lookup";
const TOOL_ID: &str = "synthetic-call";
const BARE_MODEL: &str = "synthetic-model";
const QUALIFIED_MODEL: &str = "fixture/synthetic-model";

#[derive(Clone, Copy)]
enum EndpointScope {
    Implicit,
    Bare,
    Qualified,
}

#[derive(Clone, Copy)]
struct EndpointCase {
    qualified_selection: bool,
    scope: EndpointScope,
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
async fn byok_endpoint_one_host_owned_step() {
    guarded_probe(EndpointCase {
        qualified_selection: false,
        scope: EndpointScope::Implicit,
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires verified CLI 1.0.117 and inherited OS sandbox; see README"]
async fn byok_bare_selection_bare_scope() {
    guarded_probe(EndpointCase {
        qualified_selection: false,
        scope: EndpointScope::Bare,
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires verified CLI 1.0.117 and inherited OS sandbox; see README"]
async fn byok_bare_selection_explicit_scope() {
    guarded_probe(EndpointCase {
        qualified_selection: false,
        scope: EndpointScope::Qualified,
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires verified CLI 1.0.117 and inherited OS sandbox; see README"]
async fn byok_qualified_selection_implicit_scope() {
    guarded_probe(EndpointCase {
        qualified_selection: true,
        scope: EndpointScope::Implicit,
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires verified CLI 1.0.117 and inherited OS sandbox; see README"]
async fn byok_qualified_selection_bare_scope() {
    guarded_probe(EndpointCase {
        qualified_selection: true,
        scope: EndpointScope::Bare,
    })
    .await;
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires verified CLI 1.0.117 and inherited OS sandbox; see README"]
async fn byok_qualified_selection_explicit_scope() {
    guarded_probe(EndpointCase {
        qualified_selection: true,
        scope: EndpointScope::Qualified,
    })
    .await;
}

async fn guarded_probe(case: EndpointCase) {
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
    let port: u16 = std::env::var("JAINE_MODEL_PORT")
        .expect("BLOCKED: fixed fixture port missing")
        .parse()
        .expect("BLOCKED: invalid fixture port");
    assert!(port >= 1024, "BLOCKED: invalid fixture port");
    let other_port = if port == u16::MAX { port - 1 } else { port + 1 };
    let other = std::net::SocketAddr::from(([127, 0, 0, 1], other_port));
    let denied = std::net::TcpStream::connect_timeout(&other, Duration::from_secs(1))
        .expect_err("BLOCKED: unrelated loopback port was allowed");
    assert_eq!(
        denied.raw_os_error(),
        Some(1),
        "BLOCKED: loopback denial not verified"
    );
    timeout(Duration::from_secs(60), probe(port, case))
        .await
        .expect("BLOCKED: endpoint probe exceeded timeout");
}

async fn probe(port: u16, case: EndpointCase) {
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
    assert!(
        String::from_utf8(hash.stdout)
            .unwrap()
            .split_whitespace()
            .next()
            == Some(CLI_HASH),
        "BLOCKED: CLI hash mismatch"
    );
    let run = scratch.join(format!("provider-endpoint-{}", std::process::id()));
    std::fs::DirBuilder::new().mode(0o700).create(&run).unwrap();
    let _remove = RemoveDir(run.clone());
    let listener = TcpListener::bind(("127.0.0.1", port))
        .await
        .expect("BLOCKED: designated loopback port unavailable");
    let count = Arc::new(AtomicUsize::new(0));
    let server_failed = Arc::new(AtomicBool::new(false));
    let model_task = AbortTask(tokio::spawn(serve_model(
        listener,
        count.clone(),
        server_failed.clone(),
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
        .unwrap_or_else(|_| panic!("BLOCKED: CLI protocol mismatch"));
    let expected_base = format!("http://127.0.0.1:{port}/v1");
    let provider = NamedProviderConfig::new("fixture", expected_base.clone())
        .with_provider_type("openai")
        .with_transport("http")
        .with_wire_api("completions");
    let model = ProviderModelConfig::new("synthetic-model", "fixture")
        .with_model_id("synthetic-model")
        .with_wire_model("synthetic-model");
    let session = client
        .create_session(
            CreateSessionOptions::default()
                .with_model(if case.qualified_selection {
                    QUALIFIED_MODEL
                } else {
                    BARE_MODEL
                })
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
        .unwrap_or_else(|_| panic!("BLOCKED: synthetic session could not be created"));

    let mut events = session.subscribe();
    let bad_event = Arc::new(AtomicBool::new(false));
    let watcher_flag = bad_event.clone();
    let watcher = AbortTask(tokio::spawn(async move {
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
                    watcher_flag.store(true, Ordering::SeqCst)
                }
                Ok(_) => {}
                Err(_) => {
                    watcher_flag.store(true, Ordering::SeqCst);
                    break;
                }
            }
        }
    }));

    let endpoint = timeout(Duration::from_secs(10), async {
        match case.scope {
            EndpointScope::Implicit => session.rpc().provider().get_endpoint().await,
            scope => {
                session
                    .rpc()
                    .provider()
                    .get_endpoint_with_params(ProviderGetEndpointRequest {
                        model_id: Some(
                            match scope {
                                EndpointScope::Bare => BARE_MODEL,
                                EndpointScope::Qualified => QUALIFIED_MODEL,
                                EndpointScope::Implicit => unreachable!(),
                            }
                            .to_owned(),
                        ),
                    })
                    .await
            }
        }
    })
    .await
    .expect("BLOCKED: endpoint RPC timed out")
    .unwrap_or_else(|error| panic!("BLOCKED: endpoint RPC ({})", endpoint_error_class(&error)));
    // Never print or forward endpoint-provided headers or credentials.
    assert!(
        endpoint.api_key.is_none()
            && endpoint.session_token.is_none()
            && endpoint.headers.is_empty(),
        "BLOCKED: endpoint returned credentials or headers"
    );
    assert!(
        endpoint.base_url == expected_base,
        "BLOCKED: endpoint is not the exact fixture origin and path"
    );
    assert!(
        endpoint.r#type == ProviderEndpointType::Openai
            && endpoint.transport == Some(ProviderEndpointTransport::Http)
            && endpoint.wire_api == Some(ProviderEndpointWireApi::Completions),
        "BLOCKED: endpoint transport or wire format is not the configured fixture"
    );
    drop(endpoint);
    sleep(Duration::from_millis(250)).await;
    assert!(
        count.load(Ordering::SeqCst) == 0,
        "BLOCKED: runtime initiated inference"
    );

    let response = timeout(Duration::from_secs(10), host_model_step(port))
        .await
        .expect("BLOCKED: host inference timed out")
        .expect("BLOCKED: synthetic model request failed");
    let choices = response["choices"]
        .as_array()
        .expect("BLOCKED: missing choices");
    assert!(choices.len() == 1, "BLOCKED: unexpected choice count");
    let message = &choices[0]["message"];
    assert!(
        message["role"] == "assistant",
        "BLOCKED: unexpected response role"
    );
    let calls = message["tool_calls"]
        .as_array()
        .expect("BLOCKED: missing tool proposal");
    assert!(calls.len() == 1, "BLOCKED: unexpected proposal count");
    let call = &calls[0];
    assert!(
        call["id"] == TOOL_ID && call["type"] == "function" && call["function"]["name"] == TOOL,
        "BLOCKED: unexpected tool proposal"
    );
    let args: Value = serde_json::from_str(
        call["function"]["arguments"]
            .as_str()
            .expect("BLOCKED: tool arguments are missing"),
    )
    .expect("BLOCKED: tool arguments are invalid JSON");
    assert!(
        args == json!({"id":"alpha"}),
        "BLOCKED: tool arguments rejected"
    );
    sleep(Duration::from_millis(500)).await;
    assert!(
        count.load(Ordering::SeqCst) == 1,
        "BLOCKED: unexpected model request count"
    );
    assert!(
        !server_failed.load(Ordering::SeqCst),
        "BLOCKED: synthetic model rejected request"
    );
    assert!(
        !bad_event.load(Ordering::SeqCst),
        "BLOCKED: tool event or lost events"
    );
    session
        .disconnect()
        .await
        .unwrap_or_else(|_| panic!("BLOCKED: disconnect failed"));
    client
        .stop()
        .await
        .unwrap_or_else(|_| panic!("BLOCKED: client stop failed"));
    unsafe {
        kill(-group.0, 9);
    }
    child.kill().await.ok();
    child.wait().await.expect("BLOCKED: CLI did not exit");
    group.0 = 0;
    drop(watcher);
    drop(model_task);
}

fn endpoint_error_class(error: &Error) -> &'static str {
    match error.kind() {
        ErrorKind::Rpc { code: -32600 } => "rpc-invalid-request",
        ErrorKind::Rpc { code: -32601 } => "rpc-method-not-found",
        ErrorKind::Rpc { code: -32602 } => "rpc-invalid-params",
        ErrorKind::Rpc { code: -32603 } => "rpc-internal-error",
        ErrorKind::Rpc { .. } => "rpc-other",
        ErrorKind::Protocol(_) => "protocol-error",
        ErrorKind::Session(_) => "session-error",
        ErrorKind::Io => "io-error",
        ErrorKind::Json => "json-error",
        ErrorKind::BinaryNotFound { .. } => "binary-not-found",
        ErrorKind::InvalidConfig => "invalid-config",
        ErrorKind::GitHubTokenProvider => "github-token-provider-error",
        _ => "other",
    }
}

fn request_body() -> Value {
    json!({
        "model":"synthetic-model",
        "messages":[{"role":"user","content":"synthetic-local-only"}],
        "stream":false,
        "tools":[{"type":"function","function":{
            "name":TOOL,"description":"Synthetic lookup only",
            "parameters":{"type":"object","properties":{"id":{"type":"string"}},
                "required":["id"],"additionalProperties":false}
        }}]
    })
}

async fn host_model_step(port: u16) -> Result<Value, &'static str> {
    let mut socket = TcpStream::connect(("127.0.0.1", port))
        .await
        .map_err(|_| "connect")?;
    let body = request_body().to_string();
    let request = format!(
        "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    socket
        .write_all(request.as_bytes())
        .await
        .map_err(|_| "write")?;
    let mut bytes = Vec::new();
    loop {
        let mut chunk = [0; 4096];
        let n = socket.read(&mut chunk).await.map_err(|_| "read")?;
        if n == 0 {
            break;
        }
        if bytes.len() + n > 65_536 {
            return Err("oversized response");
        }
        bytes.extend_from_slice(&chunk[..n]);
    }
    let split = bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("headers")?
        + 4;
    if !bytes.starts_with(b"HTTP/1.1 200 ") {
        return Err("status");
    }
    serde_json::from_slice(&bytes[split..]).map_err(|_| "response JSON")
}

async fn serve_model(listener: TcpListener, count: Arc<AtomicUsize>, failed: Arc<AtomicBool>) {
    loop {
        let (socket, _) = listener.accept().await.expect("synthetic listener failed");
        if count.fetch_add(1, Ordering::SeqCst) != 0 {
            failed.store(true, Ordering::SeqCst);
            return;
        }
        if !matches!(
            timeout(Duration::from_secs(10), model_request(socket)).await,
            Ok(Ok(()))
        ) {
            failed.store(true, Ordering::SeqCst);
            return;
        }
    }
}

async fn model_request(mut socket: TcpStream) -> Result<(), &'static str> {
    let mut bytes = Vec::new();
    let end = loop {
        let mut chunk = [0; 4096];
        let n = socket.read(&mut chunk).await.map_err(|_| "read")?;
        if n == 0 || bytes.len() + n > 65_536 {
            return Err("headers");
        }
        bytes.extend_from_slice(&chunk[..n]);
        if let Some(pos) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let headers = std::str::from_utf8(&bytes[..end]).map_err(|_| "headers")?;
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
    if length > 65_536 {
        return Err("length");
    }
    while bytes.len() < end + length {
        let mut chunk = [0; 4096];
        let n = socket.read(&mut chunk).await.map_err(|_| "read")?;
        if n == 0 || bytes.len() + n > 65_536 {
            return Err("body");
        }
        bytes.extend_from_slice(&chunk[..n]);
    }
    let body: Value = serde_json::from_slice(&bytes[end..end + length]).map_err(|_| "json")?;
    if body != request_body() {
        return Err("unexpected model request");
    }
    let payload = json!({
        "id":"fixture","object":"chat.completion","created":0,"model":"synthetic-model",
        "choices":[{"index":0,"finish_reason":"tool_calls","message":{
            "role":"assistant","content":null,"tool_calls":[{
                "id":TOOL_ID,"type":"function","function":{
                    "name":TOOL,"arguments":"{\"id\":\"alpha\"}"
                }
            }]
        }}]
    })
    .to_string();
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );
    socket
        .write_all(response.as_bytes())
        .await
        .map_err(|_| "write")
}
