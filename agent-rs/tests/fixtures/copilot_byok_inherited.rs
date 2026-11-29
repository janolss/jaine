use super::{Config, TestObserver, TurnRole, chat, private_directory, sessions, verified_cli};
use std::{
    os::unix::fs::DirBuilderExt,
    path::PathBuf,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    task::JoinHandle,
    time::{sleep, timeout},
};

const PROMPTS: [[&str; 2]; 2] = [
    ["synthetic-alpha-prompt-one", "synthetic-alpha-prompt-two"],
    ["synthetic-beta-prompt-one", "synthetic-beta-prompt-two"],
];
const ANSWERS: [[&str; 2]; 2] = [
    ["synthetic-alpha-answer-one", "synthetic-alpha-answer-two"],
    ["synthetic-beta-answer-one", "synthetic-beta-answer-two"],
];
const REPO: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";

fn valid_request(request: &serde_json::Value, session: usize, turn: usize) -> bool {
    let Some(messages) = request["messages"].as_array() else {
        return false;
    };
    let text = request.to_string();
    if text.contains(REPO)
        || !(request["tools"].is_null() || request["tools"] == serde_json::json!([]))
    {
        return false;
    }
    let markers: Vec<_> = (0..2)
        .flat_map(|s| (0..2).flat_map(move |t| [PROMPTS[s][t], ANSWERS[s][t]]))
        .collect();
    let mut expected = Vec::new();
    for t in 0..=turn {
        expected.push(("user", PROMPTS[session][t]));
        if t < turn {
            expected.push(("assistant", ANSWERS[session][t]));
        }
    }
    for marker in &markers {
        let count = text.matches(*marker).count();
        if count != usize::from(expected.iter().any(|(_, value)| value == marker)) {
            return false;
        }
    }
    let observed: Vec<_> = messages
        .iter()
        .filter_map(|message| {
            let content = message["content"].to_string();
            markers
                .iter()
                .find(|marker| content.contains(**marker))
                .map(|marker| (message["role"].as_str(), *marker))
        })
        .collect();
    observed.len() == expected.len()
        && observed.iter().zip(expected).all(
            |((role, marker), (expected_role, expected_marker))| {
                *role == Some(expected_role) && *marker == expected_marker
            },
        )
}

#[test]
fn request_validation_rejects_missing_misordered_or_foreign_history() {
    let valid = serde_json::json!({"messages": [
        {"role": "user", "content": PROMPTS[0][0]},
        {"role": "assistant", "content": ANSWERS[0][0]},
        {"role": "user", "content": PROMPTS[0][1]}
    ]});
    assert!(valid_request(&valid, 0, 1));
    let mut missing = valid.clone();
    missing["messages"].as_array_mut().unwrap().remove(1);
    assert!(!valid_request(&missing, 0, 1));
    let mut wrong_role = valid.clone();
    wrong_role["messages"][1]["role"] = "user".into();
    assert!(!valid_request(&wrong_role, 0, 1));
    let mut reversed = valid.clone();
    reversed["messages"].as_array_mut().unwrap().swap(0, 1);
    assert!(!valid_request(&reversed, 0, 1));
    let mut foreign = valid.clone();
    foreign["messages"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"role": "assistant", "content": ANSWERS[1][0]}));
    assert!(!valid_request(&foreign, 0, 1));
    let mut duplicate = valid.clone();
    duplicate["messages"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"role": "user", "content": PROMPTS[0][0]}));
    assert!(!valid_request(&duplicate, 0, 1));
}

struct Cleanup {
    root: Option<PathBuf>,
    observers: Vec<Arc<TestObserver>>,
    sessions: Vec<String>,
    server: Option<JoinHandle<Result<(), &'static str>>>,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        if let Some(server) = self.server.take() {
            server.abort();
        }
        let mut failed = false;
        for observer in &self.observers {
            let pid = observer.pid.load(Ordering::SeqCst);
            if pid > 0 && observer.claim_group_signal() {
                if let Ok(pid) = libc::pid_t::try_from(pid) {
                    observer.record_group_signal();
                    if unsafe { libc::kill(-pid, libc::SIGKILL) } != 0
                        && std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
                    {
                        failed = true;
                    }
                } else {
                    failed = true;
                }
            }
        }
        for id in &self.sessions {
            if !matches!(
                std::panic::catch_unwind(|| sessions::clear_session(id)),
                Ok(Ok(()))
            ) {
                failed = true;
            }
        }
        if let Some(root) = self.root.take()
            && std::fs::remove_dir_all(root).is_err()
        {
            failed = true;
        }
        if failed {
            if std::thread::panicking() {
                eprintln!("BLOCKED: synthetic fixture cleanup failed");
            } else {
                panic!("BLOCKED: synthetic fixture cleanup failed");
            }
        }
    }
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires verified CLI and an inherited single-port OS sandbox; see tests/copilot-byok-inherited.md"]
async fn real_byok_two_sessions_inherited_sandbox() {
    assert!(
        std::env::var_os("JAINE_BYOK_INHERITED_SANDBOX").is_some(),
        "BLOCKED: launch under the documented inherited sandbox"
    );
    let port: u16 = std::env::var("JAINE_BYOK_MODEL_PORT")
        .expect("BLOCKED: fixed fixture port missing")
        .parse()
        .expect("BLOCKED: invalid fixture port");
    assert!(port >= 1024, "BLOCKED: invalid fixture port");
    let other_port = if port == u16::MAX { port - 1 } else { port + 1 };
    for address in [
        std::net::SocketAddr::from(([127, 0, 0, 1], other_port)),
        std::net::SocketAddr::from(([127, 0, 0, 2], port)),
    ] {
        let error = std::net::TcpStream::connect_timeout(&address, Duration::from_secs(1))
            .expect_err("BLOCKED: sandbox allowed a forbidden connection");
        assert_eq!(
            error.raw_os_error(),
            Some(libc::EPERM),
            "BLOCKED: sandbox denial not verified"
        );
    }
    timeout(Duration::from_secs(120), probe(port))
        .await
        .expect("BLOCKED: synthetic fixture timed out");
}

async fn probe(port: u16) {
    let cwd = std::env::current_dir()
        .expect("BLOCKED: work directory unavailable")
        .canonicalize()
        .expect("BLOCKED: work directory unavailable");
    let scratch = cwd.join("runtime-test-scratch");
    let cli = scratch.join("copilot/bin/copilot");
    assert!(verified_cli(&cli), "BLOCKED: verified CLI required");
    assert!(
        private_directory(&scratch),
        "BLOCKED: private scratch required"
    );
    let root = scratch.join(format!("byok-inherited-{}", uuid::Uuid::new_v4()));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&root)
        .expect("BLOCKED: private fixture directory unavailable");
    let mut cleanup = Cleanup {
        root: Some(root.clone()),
        observers: Vec::new(),
        sessions: Vec::new(),
        server: None,
    };
    let state = root.join("state");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&state)
        .expect("BLOCKED: private state unavailable");
    assert!(private_directory(&state), "BLOCKED: private state required");

    let listener = TcpListener::bind(("127.0.0.1", port))
        .await
        .expect("BLOCKED: fixture loopback port unavailable");
    cleanup.server = Some(tokio::spawn(serve_model(listener)));
    let identity = uuid::Uuid::new_v4();
    for _ in 0..2 {
        let id = sessions::create_copilot_session(
            REPO,
            "synthetic-model",
            sessions::CopilotBinding::Server(identity),
        )
        .expect("BLOCKED: synthetic session unavailable");
        cleanup.sessions.push(id);
    }
    assert!(
        cleanup.sessions[0] != cleanup.sessions[1],
        "BLOCKED: sessions were not distinct"
    );
    for (session, turn) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        let prompt = PROMPTS[session][turn];
        let observer = Arc::new(TestObserver::default());
        cleanup.observers.push(observer.clone());
        let config = Config {
            identity,
            cli: cli.clone(),
            state: state.clone(),
            model: "synthetic-model".into(),
            token: None,
            timeout: Duration::from_secs(45),
            grounded_2c8: false,
            provider_url: Some(format!("http://127.0.0.1:{port}/v1")),
            verify_runtime: true,
            observer: Some(observer.clone()),
        };
        let id = cleanup.sessions[session].clone();
        let lease = sessions::bind_chat(&id, REPO)
            .unwrap_or_else(|_| panic!("BLOCKED: synthetic session unavailable"));
        let reply = chat(config, id.clone(), prompt.into(), lease)
            .await
            .unwrap_or_else(|_| panic!("BLOCKED: synthetic chat failed"));
        assert!(
            reply == ANSWERS[session][turn],
            "BLOCKED: unexpected synthetic answer"
        );
        let turns = sessions::get_session_turns(&id)
            .unwrap_or_else(|_| panic!("BLOCKED: synthetic history unavailable"));
        assert!(
            turns.len() == 2 * (turn + 1)
                && (0..=turn).all(|t| turns[2 * t].role == TurnRole::User
                    && turns[2 * t].content == PROMPTS[session][t]
                    && turns[2 * t + 1].role == TurnRole::Assistant
                    && turns[2 * t + 1].content == ANSWERS[session][t]),
            "BLOCKED: unexpected synthetic history"
        );
        let pid = libc::pid_t::try_from(observer.pid.load(Ordering::SeqCst))
            .expect("BLOCKED: invalid runtime PID");
        assert!(pid > 0, "BLOCKED: runtime did not start");
        assert_eq!(
            observer.group_signals.load(Ordering::SeqCst),
            1,
            "BLOCKED: runtime group was not signalled once"
        );
        timeout(Duration::from_secs(5), async {
            loop {
                if unsafe { libc::kill(-pid, 0) } == -1
                    && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
                {
                    break;
                }
                sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("BLOCKED: runtime process group remained");
        assert_eq!(
            std::fs::read_dir(&state)
                .expect("BLOCKED: state unavailable")
                .count(),
            0,
            "BLOCKED: runtime state remained"
        );
    }
    for (session, id) in cleanup.sessions.iter().enumerate() {
        let turns = sessions::get_session_turns(id)
            .unwrap_or_else(|_| panic!("BLOCKED: synthetic history unavailable"));
        assert!(
            turns.len() == 4
                && (0..2).all(|t| turns[2 * t].role == TurnRole::User
                    && turns[2 * t].content == PROMPTS[session][t]
                    && turns[2 * t + 1].role == TurnRole::Assistant
                    && turns[2 * t + 1].content == ANSWERS[session][t]),
            "BLOCKED: synthetic histories changed across sessions"
        );
    }
    let server = cleanup
        .server
        .as_mut()
        .expect("BLOCKED: model task missing");
    server
        .await
        .unwrap_or_else(|_| panic!("BLOCKED: synthetic model failed"))
        .unwrap_or_else(|_| panic!("BLOCKED: synthetic model rejected request"));
    cleanup.server = None;
    while let Some(id) = cleanup.sessions.last().cloned() {
        sessions::clear_session(&id)
            .unwrap_or_else(|_| panic!("BLOCKED: synthetic session cleanup failed"));
        cleanup.sessions.pop();
    }
    std::fs::remove_dir_all(&root).expect("BLOCKED: fixture directory cleanup failed");
    cleanup.root = None;
}

async fn serve_model(listener: TcpListener) -> Result<(), &'static str> {
    for (session, turn) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        let (mut socket, _) = listener.accept().await.map_err(|_| "accept")?;
        let mut bytes = Vec::new();
        let header_end = loop {
            let mut chunk = [0; 4096];
            let n = socket.read(&mut chunk).await.map_err(|_| "read")?;
            if n == 0 || bytes.len() + n > 65_536 {
                return Err("header");
            }
            bytes.extend_from_slice(&chunk[..n]);
            if let Some(pos) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let headers = std::str::from_utf8(&bytes[..header_end]).map_err(|_| "header")?;
        if !headers.starts_with("POST /v1/chat/completions ") {
            return Err("path");
        }
        let lengths: Vec<_> = headers
            .lines()
            .filter_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then_some(value.trim())
            })
            .collect();
        if lengths.len() != 1 {
            return Err("length");
        }
        let length: usize = lengths[0].parse().map_err(|_| "length")?;
        if length > 65_536 || header_end + length > 65_536 {
            return Err("length");
        }
        while bytes.len() < header_end + length {
            let mut chunk = [0; 4096];
            let n = socket.read(&mut chunk).await.map_err(|_| "read")?;
            if n == 0 || bytes.len() + n > 65_536 {
                return Err("body");
            }
            bytes.extend_from_slice(&chunk[..n]);
        }
        let request: serde_json::Value =
            serde_json::from_slice(&bytes[header_end..header_end + length]).map_err(|_| "json")?;
        if !valid_request(&request, session, turn) {
            return Err("isolation");
        }
        let answer = ANSWERS[session][turn];
        let stream = request["stream"] == true;
        let payload = if stream {
            format!(
                "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                serde_json::json!({"id":"fixture","object":"chat.completion.chunk","created":0,"model":"synthetic-model","choices":[{"index":0,"delta":{"role":"assistant","content":answer},"finish_reason":null}]}),
                serde_json::json!({"id":"fixture","object":"chat.completion.chunk","created":0,"model":"synthetic-model","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]})
            )
        } else {
            serde_json::json!({"id":"fixture","object":"chat.completion","created":0,"model":"synthetic-model","choices":[{"index":0,"message":{"role":"assistant","content":answer},"finish_reason":"stop"}]}).to_string()
        };
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            if stream {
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
    }
    Ok(())
}
