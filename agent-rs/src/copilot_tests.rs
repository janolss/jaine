use super::*;
use std::os::unix::fs::DirBuilderExt;

fn fixture() -> Config {
    let state = std::env::current_dir()
        .unwrap()
        .join(format!("copilot-fixture-{}", uuid::Uuid::new_v4()));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&state)
        .unwrap();
    Config {
        identity: uuid::Uuid::new_v4(),
        cli: std::env::current_dir()
            .unwrap()
            .join("tests/fixtures/copilot-runtime.py"),
        state,
        model: "synthetic-model".into(),
        token: "synthetic-token".into(),
        timeout: Duration::from_secs(30),
        provider_url: None,
        verify_runtime: false,
    }
}

#[test]
fn private_state_rejects_wide_permissions_and_symlinks() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let config = fixture();
    assert!(private_directory(&config.state));
    std::fs::set_permissions(&config.state, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!private_directory(&config.state));
    std::fs::set_permissions(&config.state, std::fs::Permissions::from_mode(0o700)).unwrap();
    let link = config.state.join("link");
    symlink(&config.state, &link).unwrap();
    assert!(!private_directory(&link));
    let parent = config.state.join("writable");
    let child = parent.join("private");
    std::fs::create_dir(&parent).unwrap();
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o777)).unwrap();
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&child)
        .unwrap();
    assert!(!private_directory(&child));
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(private_directory(&child));
    let intermediate = config.state.join("parent-link");
    symlink(&parent, &intermediate).unwrap();
    assert!(!private_directory(&intermediate.join("private")));
    assert!(!verified_cli(&config.cli));
    std::fs::remove_dir_all(config.state).unwrap();
}

#[cfg(target_os = "macos")]
#[test]
fn private_state_rejects_acl_grants_and_allows_ancestor_denials() {
    let config = fixture();
    let child = config.state.join("private");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&child)
        .unwrap();
    let chmod = |args: &[&str], path: &std::path::Path| {
        assert!(
            std::process::Command::new("/bin/chmod")
                .args(args)
                .arg(path)
                .status()
                .unwrap()
                .success()
        );
    };
    chmod(&["+a", "everyone deny delete"], &config.state);
    assert!(private_directory(&child));
    chmod(&["+a", "everyone allow write"], &config.state);
    assert!(!private_directory(&child));
    chmod(&["-N"], &config.state);
    chmod(&["+a", "everyone allow read"], &child);
    assert!(!private_directory(&child));
    std::fs::remove_dir_all(config.state).unwrap();
}

#[tokio::test]
async fn runtime_is_verified_again_before_each_use() {
    let mut config = fixture();
    config.verify_runtime = true;
    assert_eq!(
        run(&config, "synthetic", vec![]).await.unwrap_err(),
        "Copilot runtime unavailable"
    );
    assert_eq!(std::fs::read_dir(&config.state).unwrap().count(), 0);
    std::fs::remove_dir_all(config.state).unwrap();
}

#[tokio::test]
async fn synthetic_runtime_receives_only_chat_and_cleans_up() {
    let config = fixture();
    let history = vec![sessions::ChatTurn {
        role: TurnRole::User,
        content: "same-session-history".into(),
    }];
    assert_eq!(
        run(&config, "synthetic prompt", history).await.unwrap(),
        "synthetic answer"
    );
    let receipt: serde_json::Value =
        serde_json::from_slice(&std::fs::read(config.state.join("receipt.json")).unwrap()).unwrap();
    let requests = receipt.as_array().unwrap();
    let create = requests
        .iter()
        .find(|v| v["method"] == "session.create")
        .unwrap();
    assert_eq!(
        create["params"]["tools"]["availableTools"],
        serde_json::json!([])
    );
    assert!(create["params"]["tools"]["definitions"].is_null());
    let import = requests
        .iter()
        .find(|v| v["method"] == "session.history.importConversation")
        .unwrap();
    assert!(import.to_string().contains("same-session-history"));
    let send = requests
        .iter()
        .find(|v| v["method"] == "session.sendAndWait")
        .unwrap();
    assert_eq!(send["params"]["prompt"], "synthetic prompt");
    assert!(!receipt.to_string().contains("synthetic-token"));
    assert!(
        !requests[0]["environment_keys"]
            .to_string()
            .contains("AGENT_TOKEN")
    );
    assert_eq!(std::fs::read_dir(&config.state).unwrap().count(), 1);
    std::fs::remove_dir_all(config.state).unwrap();
}

#[tokio::test]
async fn timeout_kills_runtime_and_cleans_private_state() {
    let mut config = fixture();
    config.timeout = Duration::from_secs(15);
    assert_eq!(
        run(&config, "timeout", vec![]).await.unwrap_err(),
        "Copilot chat timed out"
    );
    let receipt: serde_json::Value =
        serde_json::from_slice(&std::fs::read(config.state.join("receipt.json")).unwrap()).unwrap();
    let pid = receipt[0]["pid"].as_i64().unwrap() as libc::pid_t;
    assert!(receipt.to_string().contains("session.sendAndWait"));
    assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    assert_eq!(std::fs::read_dir(&config.state).unwrap().count(), 1);
    std::fs::remove_dir_all(config.state).unwrap();
}

#[tokio::test]
async fn cancelled_waiter_keeps_session_locked_until_runtime_is_reaped() {
    let mut config = fixture();
    config.timeout = Duration::from_secs(15);
    let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let id = sessions::create_copilot_session(repo, &config.model, config.identity()).unwrap();
    let lease = sessions::bind_chat(&id, repo).unwrap();
    let task = tokio::spawn(chat(config.clone(), id.clone(), "timeout".into(), lease));
    tokio::time::timeout(Duration::from_secs(12), async {
        while !std::fs::read_to_string(config.state.join("receipt.json"))
            .is_ok_and(|receipt| receipt.contains("session.sendAndWait"))
        {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    drop(task);
    assert!(matches!(
        sessions::bind_chat(&id, repo),
        Err(sessions::ChatBindingError::Conflict)
    ));
    assert!(sessions::clear_copilot_config(&id, repo).is_err());
    let lease = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            match sessions::bind_chat(&id, repo) {
                Ok(lease) => break lease,
                Err(sessions::ChatBindingError::Conflict) => {
                    tokio::time::sleep(Duration::from_millis(50)).await
                }
                Err(error) => panic!("unexpected binding error: {error:?}"),
            }
        }
    })
    .await
    .unwrap();
    assert!(sessions::get_session_turns(&id).unwrap().is_empty());
    assert_eq!(std::fs::read_dir(&config.state).unwrap().count(), 1);
    drop(lease);
    sessions::clear_session(&id).unwrap();
    std::fs::remove_dir_all(config.state).unwrap();
}

#[tokio::test]
async fn runtime_errors_are_redacted_and_storage_cleaned() {
    let config = fixture();
    assert_eq!(
        run(&config, "failure", vec![]).await.unwrap_err(),
        "Copilot chat failed"
    );
    assert_eq!(std::fs::read_dir(&config.state).unwrap().count(), 1);
    std::fs::remove_dir_all(config.state).unwrap();
}

#[tokio::test]
async fn dedicated_sessions_do_not_share_history() {
    let config = fixture();
    let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let a = sessions::create_copilot_session(repo, &config.model, config.identity()).unwrap();
    let b = sessions::create_copilot_session(repo, &config.model, config.identity()).unwrap();
    let lease = sessions::bind_chat(&a, repo).unwrap();
    chat(
        config.clone(),
        a.clone(),
        "private-first-session".into(),
        lease,
    )
    .await
    .unwrap();
    let lease = sessions::bind_chat(&b, repo).unwrap();
    chat(config.clone(), b.clone(), "other-session".into(), lease)
        .await
        .unwrap();
    let receipt = std::fs::read_to_string(config.state.join("receipt.json")).unwrap();
    assert!(!receipt.contains("private-first-session"));
    assert!(!receipt.contains("session.history.importConversation"));
    let lease = sessions::bind_chat(&a, repo).unwrap();
    chat(config.clone(), a.clone(), "follow-up".into(), lease)
        .await
        .unwrap();
    let receipt = std::fs::read_to_string(config.state.join("receipt.json")).unwrap();
    assert!(receipt.contains("private-first-session"));
    assert!(!receipt.contains("other-session"));
    sessions::clear_session(&a).unwrap();
    sessions::clear_session(&b).unwrap();
    std::fs::remove_dir_all(config.state).unwrap();
}

#[tokio::test]
async fn authenticated_api_routes_chat_without_repository_context_or_tools() {
    use axum::{
        body::{Bytes, to_bytes},
        extract::State,
        http::{HeaderMap, HeaderValue, StatusCode},
    };
    use std::sync::Arc;
    let copilot = fixture();
    let config = crate::config::Config {
        port: 0,
        agent_token: "agent-secret".into(),
        cors_origin: None,
        modelm8_url: "http://127.0.0.1:1".into(),
        modelm8_command: None,
        modelm8_process: None,
        mcp_timeout_ms: 100,
        ollama_base_url: "http://127.0.0.1:1".into(),
        ollama_model: "ollama".into(),
        ollama_timeout_ms: 100,
        use_llm: true,
        max_tool_rounds: 1,
        source_grounded: true,
        copilot: Some(copilot.clone()),
    };
    let state = Arc::new(crate::AppState {
        config,
        project_data: None,
    });
    let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let create = || {
        Bytes::from(format!(
            r#"{{"repositoryId":"{repo}","model":"different-synthetic-model"}}"#
        ))
    };
    let response =
        crate::create_copilot_session(State(state.clone()), HeaderMap::new(), create()).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let mut headers = HeaderMap::new();
    headers.insert(
        "authorization",
        HeaderValue::from_static("Bearer agent-secret"),
    );
    let mut disabled = state.config.clone();
    disabled.copilot = None;
    let response = crate::create_copilot_session(
        State(Arc::new(crate::AppState {
            config: disabled,
            project_data: None,
        })),
        headers.clone(),
        create(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let response =
        crate::create_copilot_session(State(state.clone()), headers.clone(), create()).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let result: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    let id = result["sessionId"].as_str().unwrap();
    assert_eq!(result["model"], "different-synthetic-model");
    let body = serde_json::json!({"sessionId": id, "message": "synthetic", "expectedProvider": "copilot-chat-only", "context": {"repositoryId": repo}});
    let missing = uuid::Uuid::new_v4().to_string();
    let missing_body = serde_json::json!({"sessionId": missing, "message": "synthetic", "expectedProvider": "copilot-chat-only", "context": {"repositoryId": repo}});
    let response = crate::chat_handler(
        State(state.clone()),
        headers.clone(),
        Bytes::from(missing_body.to_string()),
    )
    .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert!(!copilot.state.join("receipt.json").exists());
    sessions::clear_session(&missing).unwrap();
    let mut changed_config = state.config.clone();
    changed_config.copilot.as_mut().unwrap().identity = uuid::Uuid::new_v4();
    let changed = Arc::new(crate::AppState {
        config: changed_config,
        project_data: None,
    });
    let response = crate::chat_handler(
        State(changed),
        headers.clone(),
        Bytes::from(body.to_string()),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(!copilot.state.join("receipt.json").exists());
    let response = crate::chat_handler(
        State(state.clone()),
        headers.clone(),
        Bytes::from(body.to_string()),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let result: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(result["reply"], "synthetic answer");
    assert_eq!(result["toolsUsed"], serde_json::json!([]));
    let receipt = std::fs::read_to_string(copilot.state.join("receipt.json")).unwrap();
    assert!(!receipt.contains(repo));
    assert!(!receipt.contains("agent-secret"));
    let clear = serde_json::json!({"sessionId": id, "repositoryId": repo});
    let response = crate::clear_copilot_session(
        State(state.clone()),
        headers.clone(),
        Bytes::from(clear.to_string()),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = crate::chat_handler(State(state), headers, Bytes::from(body.to_string())).await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    sessions::clear_session(id).unwrap();
    std::fs::remove_dir_all(copilot.state).unwrap();
}

#[tokio::test]
async fn web_key_gate_allows_only_verified_dedicated_copilot_sessions() {
    use axum::{
        body::{Bytes, to_bytes},
        extract::State,
        http::{HeaderMap, HeaderValue, StatusCode},
    };
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    let requests = Arc::new(AtomicUsize::new(0));
    let seen = requests.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let mock = axum::Router::new().fallback(move || {
        let seen = seen.clone();
        async move {
            seen.fetch_add(1, Ordering::SeqCst);
            StatusCode::INTERNAL_SERVER_ERROR
        }
    });
    let server = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    let copilot = fixture();
    let manager = Arc::new(crate::mcp::StdioManager::pending_web_key());
    let config = crate::config::Config {
        port: 0,
        agent_token: "agent-secret".into(),
        cors_origin: None,
        modelm8_url: format!("http://{address}/mcp"),
        modelm8_command: Some("/synthetic/modelm8".into()),
        modelm8_process: Some(manager.clone()),
        mcp_timeout_ms: 100,
        ollama_base_url: format!("http://{address}"),
        ollama_model: "synthetic-ollama".into(),
        ollama_timeout_ms: 100,
        use_llm: true,
        max_tool_rounds: 1,
        source_grounded: true,
        copilot: Some(copilot.clone()),
    };
    let state = Arc::new(crate::AppState {
        config,
        project_data: None,
    });
    let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let mut headers = HeaderMap::new();
    headers.insert(
        "authorization",
        HeaderValue::from_static("Bearer agent-secret"),
    );
    let create = serde_json::json!({"repositoryId": repo, "model": "synthetic-model"});
    let response = crate::create_copilot_session(
        State(state.clone()),
        headers.clone(),
        Bytes::from(create.to_string()),
    )
    .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let created: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    let id = created["sessionId"].as_str().unwrap();
    let missing = uuid::Uuid::new_v4().to_string();
    let ollama = uuid::Uuid::new_v4().to_string();
    drop(sessions::bind_chat(&ollama, repo).unwrap());
    sessions::set_model_selection(
        &ollama,
        sessions::ModelSelection {
            provider: "ollama".into(),
            model: "synthetic-ollama".into(),
        },
    )
    .unwrap();
    let body = |session: Option<&str>, repository: &str, expected: bool| {
        let mut value =
            serde_json::json!({"message":"synthetic", "context":{"repositoryId":repository}});
        if let Some(session) = session {
            value["sessionId"] = session.into();
        }
        if expected {
            value["expectedProvider"] = "copilot-chat-only".into();
        }
        Bytes::from(value.to_string())
    };
    for request in [
        body(None, repo, false),
        body(Some(&missing), repo, true),
        body(Some(&ollama), repo, true),
        body(Some(&ollama), repo, false),
        body(Some(id), "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb", true),
    ] {
        let response = crate::chat_handler(State(state.clone()), headers.clone(), request).await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(!copilot.state.join("receipt.json").exists());
    }
    assert!(sessions::read_model_selection(&missing).unwrap().is_none());
    let mut wrong_config = state.config.clone();
    wrong_config.copilot.as_mut().unwrap().identity = uuid::Uuid::new_v4();
    let wrong = Arc::new(crate::AppState {
        config: wrong_config,
        project_data: None,
    });
    let response =
        crate::chat_handler(State(wrong), headers.clone(), body(Some(id), repo, true)).await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let mut disabled_config = state.config.clone();
    disabled_config.copilot = None;
    let disabled = Arc::new(crate::AppState {
        config: disabled_config,
        project_data: None,
    });
    let response =
        crate::chat_handler(State(disabled), headers.clone(), body(Some(id), repo, true)).await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let lease = sessions::bind_chat(id, repo).unwrap();
    let response = crate::chat_handler(
        State(state.clone()),
        headers.clone(),
        body(Some(id), repo, true),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    drop(lease);
    assert!(!copilot.state.join("receipt.json").exists());
    assert_eq!(requests.load(Ordering::SeqCst), 0);

    for stopped in [false, true] {
        if stopped {
            manager.close().await.unwrap();
            assert!(manager.web_key_gated());
        }
        let response = crate::chat_handler(
            State(state.clone()),
            headers.clone(),
            body(Some(id), repo, false),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let result: serde_json::Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(result["reply"], "synthetic answer");
        assert_eq!(result["toolsUsed"], serde_json::json!([]));
        let receipt = std::fs::read_to_string(copilot.state.join("receipt.json")).unwrap();
        assert!(!receipt.contains(repo));
        assert!(!receipt.contains("agent-secret"));
        std::fs::remove_file(copilot.state.join("receipt.json")).unwrap();
    }
    let failed_manager = Arc::new(crate::mcp::StdioManager::pending_web_key());
    failed_manager
        .start_with_web_key(
            std::path::Path::new("/synthetic/no-launcher"),
            100,
            "synthetic-key".into(),
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while serde_json::to_value(failed_manager.status()).unwrap()["state"] != "failed" {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let mut failed_config = state.config.clone();
    failed_config.modelm8_process = Some(failed_manager.clone());
    let failed_state = Arc::new(crate::AppState {
        config: failed_config,
        project_data: None,
    });
    let response = crate::chat_handler(
        State(failed_state),
        headers.clone(),
        body(Some(id), repo, false),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    std::fs::remove_file(copilot.state.join("receipt.json")).unwrap();
    let _ = failed_manager.close().await;
    assert!(sessions::clear_copilot_config(id, repo).unwrap());
    let response = crate::chat_handler(State(state), headers, body(Some(id), repo, true)).await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(!copilot.state.join("receipt.json").exists());
    assert_eq!(requests.load(Ordering::SeqCst), 0);
    sessions::clear_session(id).unwrap();
    sessions::clear_session(&ollama).unwrap();
    server.abort();
    std::fs::remove_dir_all(copilot.state).unwrap();
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[tokio::test]
#[ignore = "requires verified CLI in runtime-test-scratch/copilot/bin/copilot and macOS sandbox-exec"]
async fn real_runtime_uses_local_model_without_tools_or_cross_session_history() {
    use std::os::unix::fs::PermissionsExt;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
    let scratch = cwd.join("runtime-test-scratch");
    let cli = scratch.join("copilot/bin/copilot");
    assert!(verified_cli(&cli));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let parents = cwd
        .ancestors()
        .filter(|p| p.starts_with("/Users"))
        .map(|p| format!(r#"(allow file-read-metadata (literal "{}"))"#, p.display()))
        .collect::<String>();
    let profile = format!(
        r#"(version 1) (allow default) (deny network*) (allow network-outbound (remote ip "localhost:{port}")) (deny file-read* (subpath "/Users")) (allow file-read* (subpath "{}")) (deny file-write*) (allow file-write* (subpath "{}")) (allow file-write* (literal "/dev/null")) {parents}"#,
        cwd.display(),
        scratch.display()
    );
    let forbidden = TcpListener::bind("127.0.0.1:0").await.unwrap();
    drop(
        tokio::net::TcpStream::connect(forbidden.local_addr().unwrap())
            .await
            .unwrap(),
    );
    let denied = std::process::Command::new("/usr/bin/sandbox-exec")
        .args(["-p", &profile, "/usr/bin/nc", "-z", "-G", "1", "127.0.0.1"])
        .arg(forbidden.local_addr().unwrap().port().to_string())
        .env_clear()
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(!denied.success());
    let wrapper = scratch.join("wrapper.sh");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nexec /usr/bin/sandbox-exec -p '{}' '{}' \"$@\"\n",
            profile,
            cli.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o700)).unwrap();
    let state = scratch.join("state");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&state)
        .unwrap();
    let config = Config {
        identity: uuid::Uuid::new_v4(),
        cli: wrapper,
        state: state.clone(),
        model: "synthetic-model".into(),
        token: "synthetic-token".into(),
        timeout: Duration::from_secs(60),
        provider_url: Some(format!("http://127.0.0.1:{port}/v1")),
        verify_runtime: false,
    };
    let server = tokio::spawn(async move {
        let mut requests = Vec::new();
        for _ in 0..2 {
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
            assert!(headers.starts_with("POST /v1/chat/completions "));
            let length: usize = headers
                .lines()
                .find_map(|line| {
                    let (key, value) = line.split_once(':')?;
                    key.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse().unwrap())
                })
                .unwrap();
            while bytes.len() < header_end + length {
                let mut chunk = [0; 4096];
                let n = socket.read(&mut chunk).await.unwrap();
                assert!(n > 0 && bytes.len() < 1_000_000);
                bytes.extend_from_slice(&chunk[..n]);
            }
            let request: serde_json::Value =
                serde_json::from_slice(&bytes[header_end..header_end + length]).unwrap();
            assert!(request["tools"].is_null() || request["tools"] == serde_json::json!([]));
            let stream = request["stream"] == true;
            requests.push(request);
            let payload = if stream {
                format!(
                    "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
                    serde_json::json!({"id":"fixture","object":"chat.completion.chunk","created":0,"model":"synthetic-model","choices":[{"index":0,"delta":{"role":"assistant","content":"synthetic answer"},"finish_reason":null}]}),
                    serde_json::json!({"id":"fixture","object":"chat.completion.chunk","created":0,"model":"synthetic-model","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]})
                )
            } else {
                serde_json::json!({"id":"fixture","object":"chat.completion","created":0,"model":"synthetic-model","choices":[{"index":0,"message":{"role":"assistant","content":"synthetic answer"},"finish_reason":"stop"}]}).to_string()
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
            socket.write_all(response.as_bytes()).await.unwrap();
        }
        requests
    });
    let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let id = sessions::create_copilot_session(repo, &config.model, config.identity()).unwrap();
    for prompt in ["synthetic first", "synthetic follow-up"] {
        let lease = sessions::bind_chat(&id, repo).unwrap();
        assert_eq!(
            chat(config.clone(), id.clone(), prompt.into(), lease)
                .await
                .unwrap(),
            "synthetic answer"
        );
    }
    let requests = server.await.unwrap();
    assert!(requests[1].to_string().contains("synthetic first"));
    assert!(!requests[1].to_string().contains(repo));
    sessions::clear_session(&id).unwrap();
    assert_eq!(std::fs::read_dir(&state).unwrap().count(), 0);
    std::fs::remove_dir(&state).unwrap();
    std::fs::remove_file(scratch.join("wrapper.sh")).unwrap();
}
