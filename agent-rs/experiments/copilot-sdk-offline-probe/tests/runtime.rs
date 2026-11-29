#![cfg(target_os = "macos")]

use std::{process::Stdio, time::Duration};

use copilot_sdk::{
    CapiSessionOptions, Client, ClientMode, CreateSessionOptions, NamedProviderConfig,
    ProviderModelConfig,
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    process::Command,
    time::timeout,
};

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires verified Copilot CLI 1.0.117 in scratch/copilot and macOS sandbox-exec"]
async fn real_runtime_chat_with_local_synthetic_model() {
    timeout(Duration::from_secs(60), probe())
        .await
        .expect("runtime probe timed out");
}

async fn probe() {
    let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
    let scratch = cwd.join("scratch");
    let home = cwd.join("sandbox-home");
    let cli = scratch.join("copilot");
    let hash = std::process::Command::new("/usr/bin/shasum")
        .args(["-a", "256"])
        .arg(&cli)
        .output()
        .unwrap();
    assert!(hash.status.success());
    assert_eq!(
        String::from_utf8(hash.stdout)
            .unwrap()
            .split_whitespace()
            .next(),
        Some("154302a5260fa6970b9ff5e887bf3fbc37b42363ac2ba8a9b8ecd99ed261a13a")
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    assert!(!cwd.to_string_lossy().contains(['"', '\\']));
    let parents = cwd
        .ancestors()
        .filter(|path| path.starts_with("/Users"))
        .map(|path| {
            format!(
                r#"(allow file-read-metadata (literal "{}"))"#,
                path.display()
            )
        })
        .collect::<String>();
    let sandbox = format!(
        r#"(version 1) (allow default) (deny network*) (allow network-outbound (remote ip "localhost:{port}")) (deny file-read* (subpath "/Users")) (allow file-read* (subpath "{}")) (deny file-write*) (allow file-write* (subpath "{}")) (allow file-write* (literal "/dev/null")) {parents}"#,
        cwd.display(),
        cwd.display()
    );
    let forbidden = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let forbidden_port = forbidden.local_addr().unwrap().port();
    drop(
        TcpStream::connect(forbidden.local_addr().unwrap())
            .await
            .unwrap(),
    );
    let denied = Command::new("/usr/bin/sandbox-exec")
        .args(["-p", &sandbox, "/usr/bin/nc", "-z", "-G", "1", "127.0.0.1"])
        .arg(forbidden_port.to_string())
        .env_clear()
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .unwrap();
    assert!(!denied.success(), "sandbox allowed an unrelated local port");
    let mut child = Command::new("/usr/bin/sandbox-exec")
        .args(["-p", &sandbox])
        .arg(&cli)
        .args(["--server", "--stdio", "--no-auto-update"])
        .current_dir(&cwd)
        .env_clear()
        .env("HOME", &home)
        .env("COPILOT_HOME", &home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("TMPDIR", &scratch)
        .env("PATH", "/usr/bin:/bin")
        .env("COPILOT_TELEMETRY_DISABLED", "true")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let client = Client::from_streams(
        ClientMode::Empty,
        child.stdout.take().unwrap(),
        child.stdin.take().unwrap(),
        cwd,
    )
    .unwrap();
    client.verify_protocol_version().await.unwrap();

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
                .with_config_directory(home)
                .with_enable_config_discovery(false)
                .with_tools(|tools| tools.with_available_tools(Vec::<String>::new()))
                .with_permissions(|permissions| permissions.deny_all_permissions())
                .with_execution(|execution| execution.with_max_tool_turns(1))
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
        .unwrap();

    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut bytes = Vec::new();
        let header_end = loop {
            let mut chunk = [0; 4096];
            let n = socket.read(&mut chunk).await.unwrap();
            assert!(n > 0 && bytes.len() < 1_000_000);
            bytes.extend_from_slice(&chunk[..n]);
            if let Some(pos) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let headers = String::from_utf8_lossy(&bytes[..header_end]);
        let length: usize = headers
            .lines()
            .find_map(|line| {
                let (key, value) = line.split_once(':')?;
                key.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse().unwrap())
            })
            .unwrap();
        assert!(
            headers.starts_with("POST /v1/chat/completions "),
            "{headers}"
        );
        while bytes.len() < header_end + length {
            let mut chunk = [0; 4096];
            let n = socket.read(&mut chunk).await.unwrap();
            assert!(n > 0 && bytes.len() < 1_000_000);
            bytes.extend_from_slice(&chunk[..n]);
        }
        let request: Value =
            serde_json::from_slice(&bytes[header_end..header_end + length]).unwrap();
        assert!(request["tools"].is_null() || request["tools"] == json!([]));
        assert!(request.to_string().contains("synthetic-local-only"));
        let payload = if request["stream"] == true {
            format!(
                "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                json!({"id":"fixture","object":"chat.completion.chunk","created":0,"model":"synthetic-model","choices":[{"index":0,"delta":{"role":"assistant","content":"synthetic answer"},"finish_reason":null}]}),
                json!({"id":"fixture","object":"chat.completion.chunk","created":0,"model":"synthetic-model","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]})
            )
        } else {
            json!({"id":"fixture","object":"chat.completion","created":0,"model":"synthetic-model","choices":[{"index":0,"message":{"role":"assistant","content":"synthetic answer"},"finish_reason":"stop"}]}).to_string()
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
    });
    let answer = session
        .send_and_wait("synthetic-local-only")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(answer.data["content"], "synthetic answer");
    server.await.unwrap();
    session.disconnect().await.unwrap();
    client.stop().await.unwrap();
    child.kill().await.ok();
}
