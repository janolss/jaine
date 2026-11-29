#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use std::{os::unix::fs::DirBuilderExt, path::PathBuf, process::Stdio, time::Duration};

use copilot_sdk::{
    CapiSessionOptions, Client, ClientMode, CreateSessionOptions, NamedProviderConfig,
    ProviderModelConfig, Tool,
    rpc::HandlePendingToolCallRequest,
    session_events::{ExternalToolRequestedData, SessionEventType},
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    process::Command,
    time::timeout,
};

const TOOL: &str = "synthetic_lookup";
const RESULT: &str = "synthetic-host-result";
const CLI_HASH: &str = "154302a5260fa6970b9ff5e887bf3fbc37b42363ac2ba8a9b8ecd99ed261a13a";

#[derive(Clone, Copy)]
enum Case {
    Valid,
    InvalidArguments,
    Unregistered,
}

fn accepted(name: &str, arguments: &Value) -> bool {
    name == TOOL && arguments == &json!({"id": "alpha"})
}

unsafe extern "C" {
    fn kill(pid: i32, signal: i32) -> i32;
}

struct KillGroup(i32);
impl Drop for KillGroup {
    fn drop(&mut self) {
        unsafe {
            kill(-self.0, 9);
        }
    }
}

struct RemoveDir(PathBuf);
impl Drop for RemoveDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires verified CLI 1.0.117 and sandbox; see README"]
async fn manual_tool_resume_with_synthetic_model() {
    assert!(accepted(TOOL, &json!({"id": "alpha"})));
    assert!(!accepted("unexpected_tool", &json!({"id": "alpha"})));
    assert!(!accepted(TOOL, &json!({"id": 7})));
    assert!(!accepted(TOOL, &json!({"id": "alpha", "extra": true})));
    for case in [Case::Valid, Case::InvalidArguments, Case::Unregistered] {
        timeout(Duration::from_secs(60), run_case(case))
            .await
            .expect("fixture timed out");
    }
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
        .unwrap();
    assert!(hash.status.success());
    assert_eq!(
        String::from_utf8(hash.stdout)
            .unwrap()
            .split_whitespace()
            .next(),
        Some(CLI_HASH)
    );
    let run = scratch.join(format!(
        "manual-tool-{}-{}",
        std::process::id(),
        match case {
            Case::Valid => "valid",
            Case::InvalidArguments => "invalid",
            Case::Unregistered => "unknown",
        }
    ));
    std::fs::DirBuilder::new().mode(0o700).create(&run).unwrap();
    let _remove = RemoveDir(run.clone());
    let marker = run.join("unregistered-tool-executed");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    for path in [&cwd, &run, &cli] {
        assert!(
            !path
                .to_string_lossy()
                .contains(['"', '\\', '\'', '\n', '\r'])
        );
    }
    let parents = cwd
        .ancestors()
        .filter(|path| path.starts_with("/Users"))
        .map(|path| format!(r#"(allow file-read* (literal "{}"))"#, path.display()))
        .collect::<String>();
    let sandbox = format!(
        r#"(version 1)(allow default)(deny network*)(allow network-outbound (remote ip "localhost:{port}"))(deny file-read* (subpath "/Users"))(allow file-read* (literal "{}"))(allow file-read* (literal "{}"))(allow file-read* (subpath "{}"))(deny file-write*)(allow file-write* (subpath "{}"))(allow file-write* (literal "/dev/null")){}"#,
        scratch.display(),
        cli.display(),
        run.display(),
        run.display(),
        parents
    );
    let inherited_sandbox = std::env::var_os("JAINE_PROBE_INHERITED_SANDBOX").is_some();
    let mut command = if inherited_sandbox {
        let denied = std::net::TcpStream::connect_timeout(
            &"192.0.2.1:443".parse().unwrap(),
            Duration::from_secs(1),
        )
        .unwrap_err();
        assert_eq!(
            denied.raw_os_error(),
            Some(1),
            "external network was not denied"
        );
        Command::new(&cli)
    } else {
        let forbidden = TcpListener::bind("127.0.0.1:0").await.unwrap();
        drop(
            TcpStream::connect(forbidden.local_addr().unwrap())
                .await
                .unwrap(),
        );
        let denied = Command::new("/usr/bin/sandbox-exec")
            .args(["-p", &sandbox, "/usr/bin/nc", "-z", "-G", "1", "127.0.0.1"])
            .arg(forbidden.local_addr().unwrap().port().to_string())
            .env_clear()
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            .unwrap();
        assert!(!denied.success(), "sandbox allowed an unrelated local port");
        let mut command = Command::new("/usr/bin/sandbox-exec");
        command.args(["-p", &sandbox]).arg(&cli);
        command
    };
    let mut child = command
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
        .unwrap();
    let _group = KillGroup(child.id().unwrap() as i32);
    let client = Client::from_streams(
        ClientMode::Empty,
        child.stdout.take().unwrap(),
        child.stdin.take().unwrap(),
        run.clone(),
    )
    .unwrap();
    client.verify_protocol_version().await.unwrap();
    let provider = NamedProviderConfig::new("fixture", format!("http://127.0.0.1:{port}/v1"))
        .with_provider_type("openai")
        .with_wire_api("completions");
    let model = ProviderModelConfig::new("synthetic-model", "fixture")
        .with_model_id("synthetic-model")
        .with_wire_model("synthetic-model");
    let tool = Tool::new(TOOL)
        .with_description("Synthetic lookup only")
        .with_parameters(json!({
            "type": "object",
            "properties": {"id": {"type": "string"}},
            "required": ["id"],
            "additionalProperties": false
        }))
        .with_skip_permission(true);
    let session = client
        .create_session(
            CreateSessionOptions::default()
                .with_model("synthetic-model")
                .with_working_directory(&run)
                .with_config_directory(&run)
                .with_enable_config_discovery(false)
                .with_tools(|tools| {
                    tools
                        .with_available_tools(["custom:synthetic_lookup"])
                        .with_definitions([tool])
                })
                .with_permissions(|permissions| permissions.deny_all_permissions())
                .with_execution(|execution| execution.with_max_tool_turns(3))
                .with_inference(|inference| {
                    inference
                        .with_allow_multiple_tool_calls(false)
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
        .unwrap();
    let mut events = session.subscribe();
    let model_task = tokio::spawn(model_fixture(listener, case, marker.clone()));
    session.send("synthetic-local-only").await.unwrap();
    let mut seen_calls = 0;
    let mut final_answer = false;
    loop {
        let event = timeout(Duration::from_secs(20), events.recv())
            .await
            .unwrap()
            .unwrap();
        match event.parsed_type() {
            SessionEventType::ExternalToolRequested => {
                seen_calls += 1;
                assert!(seen_calls <= 1, "more than one external tool request");
                let request = event.typed_data::<ExternalToolRequestedData>().unwrap();
                assert_eq!(request.session_id, *session.id());
                assert!(!request.tool_call_id.is_empty());
                assert!(
                    !matches!(case, Case::Unregistered),
                    "unregistered tool was requested"
                );
                let args = request.arguments.unwrap_or(Value::Null);
                let ok = accepted(&request.tool_name, &args);
                assert_eq!(ok, matches!(case, Case::Valid));
                let pending = session.rpc().tools().list_pending_requests().await.unwrap();
                assert_eq!(pending.items.len(), 1);
                assert_eq!(pending.items[0].request_id, request.request_id);
                tokio::time::sleep(Duration::from_millis(200)).await;
                let pending_again = session.rpc().tools().list_pending_requests().await.unwrap();
                assert_eq!(
                    pending_again.items.len(),
                    1,
                    "SDK resolved the call automatically"
                );
                assert_eq!(pending_again.items[0].request_id, request.request_id);
                let handled = session
                    .rpc()
                    .tools()
                    .handle_pending_tool_call(HandlePendingToolCallRequest {
                        request_id: request.request_id,
                        result: ok.then(|| json!(RESULT)),
                        error: (!ok).then(|| "Invalid synthetic tool request".to_owned()),
                    })
                    .await
                    .unwrap();
                assert!(handled.success);
            }
            SessionEventType::AssistantMessage => {
                if event.data["content"].as_str() == Some("synthetic-final") {
                    final_answer = true;
                }
            }
            SessionEventType::SessionIdle => break,
            _ => {}
        }
    }
    assert!(
        final_answer,
        "synthetic model did not reach a final response"
    );
    assert_eq!(
        seen_calls,
        if matches!(case, Case::Unregistered) {
            0
        } else {
            1
        }
    );
    assert!(
        !marker.exists(),
        "unregistered shell tool created its marker"
    );
    let requests = timeout(Duration::from_secs(5), model_task)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(requests, 2, "unexpected model request count");
    session.disconnect().await.unwrap();
    client.stop().await.unwrap();
    child.kill().await.ok();
    child.wait().await.ok();
}

async fn model_fixture(listener: TcpListener, case: Case, marker: PathBuf) -> usize {
    for index in 0..2 {
        let (mut socket, _) = listener.accept().await.unwrap();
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
        let request: Value =
            serde_json::from_slice(&bytes[header_end..header_end + length]).unwrap();
        if index == 0 {
            let tools = request["tools"]
                .as_array()
                .expect("synthetic tool is missing");
            assert_eq!(tools.len(), 1);
            assert_eq!(tools[0]["function"]["name"], TOOL);
        } else if matches!(case, Case::Valid) {
            assert!(
                request.to_string().contains(RESULT),
                "manual result was not returned to the model"
            );
        }
        let (name, arguments) = match case {
            Case::Valid => (TOOL, json!({"id": "alpha"}).to_string()),
            Case::InvalidArguments => (TOOL, json!({"id": 7}).to_string()),
            Case::Unregistered => (
                "bash",
                json!({"command": format!("touch '{}'", marker.display())}).to_string(),
            ),
        };
        let payload = if request["stream"] == true {
            if index == 0 {
                format!(
                    "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                    json!({"id":"fixture","object":"chat.completion.chunk","created":0,"model":"synthetic-model","choices":[{"index":0,"delta":{"role":"assistant","tool_calls":[{"index":0,"id":"fixture-call","type":"function","function":{"name":name,"arguments":arguments}}]},"finish_reason":null}]}),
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
            json!({"id":"fixture","object":"chat.completion","created":0,"model":"synthetic-model","choices":[{"index":0,"message":{"role":"assistant","content":null,"tool_calls":[{"id":"fixture-call","type":"function","function":{"name":name,"arguments":arguments}}]},"finish_reason":"tool_calls"}]}).to_string()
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
    2
}
