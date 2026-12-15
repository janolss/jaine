use super::*;
use crate::platform::process::is_alive;

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[path = "../tests/fixtures/copilot_byok_inherited.rs"]
mod byok_inherited;

#[path = "../tests/fixtures/copilot_host_loop_probe.rs"]
mod host_loop_probe;

fn fixture() -> Config {
    // The state directory must not have a world-writable parent such as /tmp.
    // On Windows the parents of the checkout can be writable for every user (on CI runners the
    // build drive is), so the state goes below the user's own temporary directory instead.
    let base = if cfg!(windows) {
        std::env::temp_dir()
    } else {
        std::env::current_dir().unwrap()
    };
    let state = base.join(format!("copilot-fixture-{}", uuid::Uuid::new_v4()));
    crate::platform::private_fs::private_dir(&state).unwrap();
    Config {
        identity: uuid::Uuid::new_v4(),
        cli: crate::test_support::example("mock-copilot"),
        state,
        model: "synthetic-model".into(),
        system: None,
        reasoning_effort: None,
        owner: None,
        pool: None,
        token: Some("synthetic-token".into()),
        interactive_home: None,
        timeout: Duration::from_secs(30),
        grounded_2c8: false,
        provider_url: None,
        verify_runtime: false,
        observer: None,
    }
}

fn expected_model() -> serde_json::Value {
    serde_json::json!({
        "id": "fixture-model-id",
        "name": "Fixture Model",
        "metadata": {
            "id": "fixture-model-id",
            "name": "Fixture Model",
            "capabilities": {"limits":{"max_context_window_tokens":32000},"supports":{"vision":true}},
            "billing": {"multiplier":1.5,"tokenPrices":{"batchSize":1000,"inputPrice":2.5}},
            "metadata": {"fixtureDetail":{"value":"synthetic"}},
            "vendor": "Fixture Vendor"
        }
    })
}

fn api_state(copilot: Config) -> std::sync::Arc<crate::AppState> {
    std::sync::Arc::new(crate::AppState {
        config: crate::config::Config {
            port: 18787,
            agent_token: "agent-secret".into(),
            logins: Default::default(),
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
            copilot: Some(copilot),
        },
        project_data: None,
        approvals: Default::default(),
        warmups: Default::default(),
    })
}

#[test]
fn web_mode_explains_where_to_install_when_the_cli_is_untrusted() {
    let copilot = fixture();
    let cli = copilot.state.join("missing-cli");
    let error = Config::for_web(cli.clone(), copilot.state.clone(), copilot.state.clone())
        .err()
        .unwrap();
    assert!(error.contains(&cli.display().to_string()));
    assert!(error.contains("~/Applications"));
    std::fs::remove_dir_all(copilot.state).unwrap();
}

#[tokio::test]
async fn web_login_uses_isolated_state_and_propagates_failure() {
    let mut copilot = fixture();
    let receipt = copilot.state.join("login-receipt");
    let home = copilot.state.join("test-home");
    std::fs::create_dir(&home).unwrap();
    copilot.interactive_home = Some(home.clone());
    copilot.token = None;
    copilot.browser_login().await.unwrap();
    assert_eq!(
        std::fs::read_to_string(&receipt).unwrap(),
        format!(
            "login\n--web-flow\n{}\n{}\n",
            home.display(),
            copilot.state.display()
        )
    );
    let verification: serde_json::Value =
        serde_json::from_slice(&std::fs::read(copilot.state.join("receipt.json")).unwrap())
            .unwrap();
    assert_eq!(verification[0]["fixture_user_home"], true);
    std::fs::write(copilot.state.join("login-failure"), "").unwrap();
    assert!(copilot.browser_login().await.is_err());
    std::fs::remove_dir_all(copilot.state).unwrap();
}

#[tokio::test]
async fn web_login_credentials_are_available_to_the_runtime() {
    let mut copilot = fixture();
    let home = copilot.state.join("test-home");
    std::fs::create_dir(&home).unwrap();
    copilot.interactive_home = Some(home);
    copilot.token = None;
    assert_eq!(
        run(&copilot, "synthetic", vec![]).await.unwrap(),
        "synthetic answer"
    );
    let receipt: serde_json::Value =
        serde_json::from_slice(&std::fs::read(copilot.state.join("receipt.json")).unwrap())
            .unwrap();
    assert_eq!(receipt[0]["fixture_user_home"], true);
    let args = receipt[0]["arguments"].as_array().unwrap();
    assert!(!args.iter().any(|arg| arg == "--no-auto-login"));
    assert!(
        !receipt[0]["environment_keys"]
            .as_array()
            .unwrap()
            .iter()
            .any(|key| key == "COPILOT_SDK_AUTH_TOKEN")
    );
    std::fs::remove_dir_all(copilot.state).unwrap();
}

#[tokio::test]
async fn server_token_can_list_models_without_interactive_login() {
    let mut copilot = fixture();
    copilot.grounded_2c8 = true;
    assert!(!copilot.requires_interactive_login());
    let models = copilot.browser_models().await.unwrap();
    assert_eq!(
        serde_json::to_value(models).unwrap(),
        serde_json::json!([expected_model()])
    );
    let receipt: serde_json::Value =
        serde_json::from_slice(&std::fs::read(copilot.state.join("receipt.json")).unwrap())
            .unwrap();
    assert_eq!(receipt[0]["fixture_runtime_home"], true);
    assert!(
        receipt[0]["arguments"]
            .as_array()
            .unwrap()
            .iter()
            .any(|arg| arg == "--no-auto-login")
    );
    assert!(!receipt.to_string().contains("synthetic-token"));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let config = api_state(copilot.clone()).config.clone();
    let server = tokio::spawn(async move {
        axum::serve(listener, crate::router(config)).await.unwrap();
    });
    let client = reqwest::Client::new();
    let catalog: serde_json::Value = client
        .get(format!("{base}/v1/providers"))
        .bearer_auth("agent-secret")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let registered = catalog["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == "copilot-2c8-grounded")
        .unwrap();
    assert_eq!(registered["requiresLogin"], false);
    assert_eq!(registered["name"], "GitHub Copilot");
    let response: serde_json::Value = client
        .get(format!("{base}/v1/providers/copilot-2c8-grounded/models"))
        .bearer_auth("agent-secret")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(response["models"], serde_json::json!([expected_model()]));
    let url = format!("{base}/v1/providers/copilot-2c8-grounded/models");
    let forbidden = client
        .post(&url)
        .bearer_auth("agent-secret")
        .header("Host", "127.0.0.1:18787")
        .header("Origin", "http://untrusted.invalid")
        .header("X-JAIne-Copilot-PAT", "fixture-pat-a")
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(forbidden.status(), reqwest::StatusCode::BAD_REQUEST);
    let response = client
        .post(&url)
        .bearer_auth("agent-secret")
        .header("Host", "127.0.0.1:18787")
        .header("Origin", "http://127.0.0.1:18787")
        .header("X-JAIne-Copilot-PAT", "fixture-pat-a")
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let response: serde_json::Value = response.json().await.unwrap();
    assert_eq!(response["models"], serde_json::json!([expected_model()]));
    let receipt: serde_json::Value =
        serde_json::from_slice(&std::fs::read(copilot.state.join("receipt.json")).unwrap())
            .unwrap();
    assert_eq!(receipt[0]["fixture_pat_a"], true);
    assert!(!receipt.to_string().contains("fixture-pat-a"));
    server.abort();
    std::fs::remove_dir_all(copilot.state).unwrap();
}

#[tokio::test]
async fn provider_model_change_keeps_binding_and_rejects_busy_or_unknown_models() {
    use axum::{
        body::Bytes,
        extract::State,
        http::{HeaderMap, HeaderValue, StatusCode},
    };
    let mut copilot = fixture();
    copilot.grounded_2c8 = true;
    let state = api_state(copilot.clone());
    let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let id = sessions::create_copilot_session_with_provider(
        repo,
        "synthetic-model",
        sessions::ProviderBinding::Server(copilot.identity()),
        "copilot-2c8-grounded",
    )
    .unwrap();
    let mut headers = HeaderMap::new();
    headers.insert(
        "authorization",
        HeaderValue::from_static("Bearer agent-secret"),
    );
    let body = |model: &str| {
        Bytes::from(
            serde_json::json!({
                "sessionId": id, "provider": "copilot-2c8-grounded", "model": model
            })
            .to_string(),
        )
    };
    assert_eq!(
        crate::select_model(State(state.clone()), headers.clone(), body("agent-secret"))
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        crate::select_model(State(state.clone()), headers.clone(), body("unavailable"))
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    let lease = sessions::bind_chat(&id, repo).unwrap();
    assert_eq!(
        crate::select_model(
            State(state.clone()),
            headers.clone(),
            body("fixture-model-id")
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    drop(lease);
    assert_eq!(
        crate::select_model(State(state.clone()), headers, body("fixture-model-id"))
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        sessions::read_model_selection(&id)
            .unwrap()
            .unwrap()
            .unwrap()
            .model,
        "fixture-model-id"
    );
    assert!(
        sessions::provider_binding_matches(
            &id,
            &sessions::ProviderBinding::Server(copilot.identity())
        )
        .unwrap()
    );
    sessions::clear_session(&id).unwrap();
    std::fs::remove_dir_all(copilot.state).unwrap();
}

#[tokio::test]
async fn web_models_use_logged_in_runtime_and_report_catalog_failures() {
    let mut copilot = fixture();
    let home = copilot.state.join("test-home");
    std::fs::create_dir(&home).unwrap();
    copilot.interactive_home = Some(home);
    copilot.token = None;
    let models = copilot.browser_models().await.unwrap();
    assert_eq!(
        serde_json::to_value(models).unwrap(),
        serde_json::json!([expected_model()])
    );
    let receipt: serde_json::Value =
        serde_json::from_slice(&std::fs::read(copilot.state.join("receipt.json")).unwrap())
            .unwrap();
    assert_eq!(receipt[0]["fixture_user_home"], true);
    assert!(
        receipt
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["method"] == "models.list")
    );
    std::fs::write(copilot.state.join("model-list-failure"), "").unwrap();
    assert!(
        copilot
            .browser_models()
            .await
            .unwrap_err()
            .contains("hämta modeller")
    );
    std::fs::remove_dir_all(copilot.state).unwrap();
}

#[tokio::test]
async fn web_model_endpoint_returns_the_logged_in_account_catalog() {
    use axum::http::StatusCode;

    let mut copilot = fixture();
    let home = copilot.state.join("test-home");
    std::fs::create_dir(&home).unwrap();
    copilot.interactive_home = Some(home);
    copilot.token = None;
    let config = api_state(copilot.clone()).config.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        axum::serve(listener, crate::simple_web::router(config, None))
            .await
            .unwrap();
    });
    let client = reqwest::Client::new();
    let login = client
        .post(format!("{base}/simple/login"))
        .bearer_auth("agent-secret")
        .send()
        .await
        .unwrap();
    assert_eq!(login.status(), StatusCode::ACCEPTED);
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let status: serde_json::Value = client
                .get(format!("{base}/simple/login"))
                .bearer_auth("agent-secret")
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if status["status"] == "ready" {
                break;
            }
            assert_ne!(status["status"], "failed");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let response = client
        .get(format!("{base}/simple/models"))
        .bearer_auth("agent-secret")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: serde_json::Value = response.json().await.unwrap();
    assert_eq!(body["models"], serde_json::json!([expected_model()]));
    std::fs::write(copilot.state.join("model-list-failure"), "").unwrap();
    assert_eq!(
        client
            .get(format!("{base}/simple/models"))
            .bearer_auth("agent-secret")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    server.abort();
    std::fs::remove_dir_all(copilot.state).unwrap();
}

#[tokio::test]
async fn copilot_capability_is_authenticated_local_and_redacted() {
    use axum::{
        body::to_bytes,
        extract::State,
        http::{HeaderMap, HeaderValue, StatusCode, header},
    };
    use std::sync::Arc;
    let mut copilot = fixture();
    copilot.model = "synthetic-private-model".into();
    copilot.token = Some("synthetic-server-token".into());
    let configured = api_state(copilot.clone());
    let response = crate::capabilities_handler(State(configured.clone()), HeaderMap::new()).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let mut headers = HeaderMap::new();
    headers.insert(
        header::AUTHORIZATION,
        HeaderValue::from_static("Bearer agent-secret"),
    );
    let mut no_token = configured.config.clone();
    no_token.copilot.as_mut().unwrap().token = None;
    let mut disabled = configured.config.clone();
    disabled.copilot = None;
    for (config, enabled, token_configured) in [
        (configured.config.clone(), true, serde_json::json!(true)),
        (no_token, true, serde_json::json!(false)),
        (disabled, false, serde_json::Value::Null),
    ] {
        let response = crate::capabilities_handler(
            State(Arc::new(crate::AppState {
                config,
                project_data: None,
                approvals: Default::default(),
                warmups: Default::default(),
            })),
            headers.clone(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let body = to_bytes(response.into_body(), 16_384).await.unwrap();
        let text = std::str::from_utf8(&body).unwrap();
        for secret in [
            "synthetic-server-token",
            "synthetic-private-model",
            "agent-secret",
            copilot.state.to_str().unwrap(),
            copilot.cli.to_str().unwrap(),
        ] {
            assert!(!text.contains(secret));
        }
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            value["providers"]["copilotChatOnly"],
            serde_json::json!({
                "experimental": true, "enabled": enabled,
                "serverTokenConfigured": token_configured, "verification": "not_checked"
            })
        );
    }
    std::fs::remove_dir_all(copilot.state).unwrap();
}

#[tokio::test]
async fn credential_in_message_history_or_reply_is_not_sent_or_persisted() {
    let mut config = fixture();
    config.token = Some("fixture-pat-a".into());
    let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let id = sessions::create_copilot_session(
        repo,
        &config.model,
        sessions::ProviderBinding::Credential(
            config.identity(),
            pat_fingerprint(config.identity(), "fixture-pat-a"),
        ),
    )
    .unwrap();
    let lease = sessions::bind_chat(&id, repo).unwrap();
    assert!(
        chat(config.clone(), id.clone(), "fixture-pat-a".into(), lease)
            .await
            .is_err()
    );
    assert!(sessions::get_session_turns(&id).unwrap().is_empty());
    assert!(!config.state.join("receipt.json").exists());
    sessions::append_session_turn(&id, TurnRole::User, "fixture-pat-a").unwrap();
    let lease = sessions::bind_chat(&id, repo).unwrap();
    assert!(
        chat(config.clone(), id.clone(), "synthetic".into(), lease)
            .await
            .is_err()
    );
    assert!(!config.state.join("receipt.json").exists());
    sessions::clear_session(&id).unwrap();

    let id = sessions::create_copilot_session(
        repo,
        &config.model,
        sessions::ProviderBinding::Credential(
            config.identity(),
            pat_fingerprint(config.identity(), "fixture-pat-a"),
        ),
    )
    .unwrap();
    let lease = sessions::bind_chat(&id, repo).unwrap();
    assert!(
        chat(
            config.clone(),
            id.clone(),
            "fixture-reflect-token".into(),
            lease
        )
        .await
        .is_err()
    );
    assert!(sessions::get_session_turns(&id).unwrap().is_empty());
    sessions::clear_session(&id).unwrap();
    std::fs::remove_dir_all(config.state).unwrap();
}

#[tokio::test]
async fn provider_session_api_creates_copilot_session() {
    use axum::{
        body::{Bytes, to_bytes},
        extract::State,
        http::{HeaderMap, HeaderValue, StatusCode},
    };

    let mut copilot = fixture();
    copilot.grounded_2c8 = true;
    let state = api_state(copilot.clone());
    let mut headers = HeaderMap::new();
    headers.insert(
        "authorization",
        HeaderValue::from_static("Bearer agent-secret"),
    );
    let body = serde_json::json!({
        "repositoryId": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
        "provider": "copilot-2c8-grounded",
        "model": "fixture-model-id"
    });
    let response =
        crate::create_provider_session(State(state), headers, Bytes::from(body.to_string())).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let result: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(result["provider"], "copilot-2c8-grounded");
    assert_eq!(result["model"], "fixture-model-id");
    sessions::clear_session(result["sessionId"].as_str().unwrap()).unwrap();
    std::fs::remove_dir_all(copilot.state).unwrap();
}

#[tokio::test]
async fn browser_pat_is_bound_to_session_and_local_origin() {
    use axum::{
        body::{Bytes, to_bytes},
        extract::State,
        http::{HeaderMap, HeaderValue, StatusCode},
    };
    let mut copilot = fixture();
    copilot.token = None;
    let state = api_state(copilot.clone());
    let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let create = || {
        Bytes::from(format!(
            r#"{{"repositoryId":"{repo}","model":"fixture-model","authMode":"pat"}}"#
        ))
    };
    let mut headers = HeaderMap::new();
    headers.insert(
        "authorization",
        HeaderValue::from_static("Bearer agent-secret"),
    );
    headers.insert("host", HeaderValue::from_static("127.0.0.1:18787"));
    headers.insert("origin", HeaderValue::from_static("http://127.0.0.1:18787"));
    headers.insert("content-type", HeaderValue::from_static("application/json"));
    headers.insert(
        "x-jaine-copilot-pat",
        HeaderValue::from_static("fixture-pat-a"),
    );

    let mut bad = headers.clone();
    bad.insert("origin", HeaderValue::from_static("https://evil.invalid"));
    assert_eq!(
        crate::create_copilot_session(State(state.clone()), bad, create())
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    let mut bad = headers.clone();
    bad.insert(
        "x-jaine-copilot-pat",
        HeaderValue::from_static("agent-secret"),
    );
    assert_eq!(
        crate::create_copilot_session(State(state.clone()), bad, create())
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    let bad_model = Bytes::from(format!(
        r#"{{"repositoryId":"{repo}","model":"prefix-fixture-pat-a","authMode":"pat"}}"#
    ));
    assert_eq!(
        crate::create_copilot_session(State(state.clone()), headers.clone(), bad_model)
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    let response =
        crate::create_copilot_session(State(state.clone()), headers.clone(), create()).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("fixture-pat-a"));
    let result: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let id = result["sessionId"].as_str().unwrap();
    let body = serde_json::json!({"sessionId": id, "message": "synthetic", "expectedProvider": "copilot-chat-only", "context": {"repositoryId": repo}});
    let mut wrong = headers.clone();
    wrong.insert(
        "x-jaine-copilot-pat",
        HeaderValue::from_static("fixture-pat-b"),
    );
    let response =
        crate::chat_handler(State(state.clone()), wrong, Bytes::from(body.to_string())).await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(!copilot.state.join("receipt.json").exists());
    let mut missing = headers.clone();
    missing.remove("x-jaine-copilot-pat");
    let response =
        crate::chat_handler(State(state.clone()), missing, Bytes::from(body.to_string())).await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let response = crate::chat_handler(
        State(state.clone()),
        headers.clone(),
        Bytes::from(body.to_string()),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let receipt: serde_json::Value =
        serde_json::from_slice(&std::fs::read(copilot.state.join("receipt.json")).unwrap())
            .unwrap();
    assert_eq!(receipt[0]["fixture_pat_a"], true);
    assert_eq!(receipt[0]["fixture_runtime_home"], true);
    assert!(
        receipt[0]["arguments"]
            .as_array()
            .unwrap()
            .iter()
            .any(|arg| arg == "--no-auto-login")
    );
    assert!(!receipt.to_string().contains("fixture-pat-a"));

    let mut other = headers.clone();
    other.insert(
        "x-jaine-copilot-pat",
        HeaderValue::from_static("fixture-pat-b"),
    );
    let response =
        crate::create_copilot_session(State(state.clone()), other.clone(), create()).await;
    let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
    let result: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let other_id = result["sessionId"].as_str().unwrap();
    let other_body = serde_json::json!({"sessionId": other_id, "message": "synthetic", "expectedProvider": "copilot-chat-only", "context": {"repositoryId": repo}});
    assert_eq!(
        crate::chat_handler(
            State(state.clone()),
            other,
            Bytes::from(other_body.to_string())
        )
        .await
        .status(),
        StatusCode::OK
    );
    let receipt: serde_json::Value =
        serde_json::from_slice(&std::fs::read(copilot.state.join("receipt.json")).unwrap())
            .unwrap();
    assert_eq!(receipt[0]["fixture_pat_b"], true);
    assert_eq!(
        crate::chat_handler(
            State(state.clone()),
            headers.clone(),
            Bytes::from(body.to_string())
        )
        .await
        .status(),
        StatusCode::OK
    );
    let receipt: serde_json::Value =
        serde_json::from_slice(&std::fs::read(copilot.state.join("receipt.json")).unwrap())
            .unwrap();
    assert_eq!(receipt[0]["fixture_pat_a"], true);
    let clear = serde_json::json!({"sessionId": id, "repositoryId": repo});
    assert_eq!(
        crate::clear_copilot_session(
            State(state.clone()),
            headers.clone(),
            Bytes::from(clear.to_string())
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        crate::chat_handler(State(state), headers, Bytes::from(body.to_string()))
            .await
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    sessions::clear_session(id).unwrap();
    sessions::clear_session(other_id).unwrap();
    std::fs::remove_dir_all(copilot.state).unwrap();
}

// Mode bits and symbolic links are Unix concepts; the Windows rules are tested with the
// private file system layer.
#[cfg(unix)]
#[test]
fn private_state_rejects_wide_permissions_and_symlinks() {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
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
    crate::platform::private_fs::private_dir(&child).unwrap();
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
        created_at: None,
        stats: None,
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
    // No built-in MCP server is loaded; none of its tools could be used.
    assert!(
        requests[0]["arguments"]
            .as_array()
            .unwrap()
            .iter()
            .any(|argument| argument == "--disable-builtin-mcps")
    );
    let create = requests
        .iter()
        .find(|v| v["method"] == "session.create")
        .unwrap();
    assert_eq!(
        create["params"]["tools"]["availableTools"],
        serde_json::json!([])
    );
    assert!(create["params"]["tools"]["definitions"].is_null());
    assert!(!create.to_string().contains("reasoningEffort"), "{create}");
    assert!(
        create
            .to_string()
            .contains(r#"["github-mcp-server","githubiq"]"#),
        "{create}"
    );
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
    let pid = receipt[0]["pid"].as_u64().unwrap() as u32;
    assert!(receipt.to_string().contains("session.sendAndWait"));
    assert!(!is_alive(pid));
    assert_eq!(std::fs::read_dir(&config.state).unwrap().count(), 1);
    std::fs::remove_dir_all(config.state).unwrap();
}

struct CleanupFixture {
    state: PathBuf,
    observer: std::sync::Arc<TestObserver>,
    task: tokio::task::JoinHandle<Result<String, String>>,
}

impl Drop for CleanupFixture {
    fn drop(&mut self) {
        self.task.abort();
        let mut failed = false;
        let pid = self.observer.pid.load(std::sync::atomic::Ordering::SeqCst);
        if pid > 0 && self.observer.claim_group_signal() {
            self.observer.record_group_signal();
            // The runtime and the helper it started.
            let helper = std::fs::read(self.state.join("receipt.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
                .and_then(|receipt| {
                    receipt.as_array().and_then(|entries| {
                        entries
                            .iter()
                            .find_map(|entry| entry["helper_pid"].as_u64())
                    })
                });
            for pid in std::iter::once(u64::from(pid)).chain(helper) {
                if let Ok(pid) = u32::try_from(pid)
                    && is_alive(pid)
                    && !crate::platform::process::kill_process(pid)
                    && is_alive(pid)
                {
                    failed = true;
                }
            }
        }
        if super::remove_runtime_directory(&self.state).is_err() {
            failed = true;
        }
        if failed {
            if std::thread::panicking() {
                eprintln!("synthetic fixture cleanup failed");
            } else {
                panic!("synthetic fixture cleanup failed");
            }
        }
    }
}

#[tokio::test]
async fn runtime_worker_abort_and_normal_completion_clean_group_and_state() {
    use std::sync::{Arc, atomic::Ordering};

    for (prompt, abort) in [("cleanup-abort", true), ("cleanup-normal", false)] {
        let mut config = fixture();
        config.token = Some("fixture-cleanup-pat".into());
        let observer = Arc::new(TestObserver::default());
        config.observer = Some(observer.clone());
        let state = config.state.clone();
        let task = tokio::spawn(async move { run(&config, prompt, vec![]).await });
        let mut cleanup = CleanupFixture {
            state: state.clone(),
            observer,
            task,
        };
        let helper_pid = tokio::time::timeout(Duration::from_secs(12), async {
            loop {
                if let Ok(receipt) = std::fs::read(state.join("receipt.json"))
                    && let Ok(receipt) = serde_json::from_slice::<serde_json::Value>(&receipt)
                    && let Some(pid) = receipt.as_array().and_then(|entries| {
                        entries
                            .iter()
                            .find_map(|entry| entry["helper_pid"].as_i64())
                    })
                {
                    break u32::try_from(pid).unwrap();
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("synthetic runtime did not start its helper");
        let pid = cleanup.observer.pid.load(Ordering::SeqCst);
        assert!(pid > 0 && helper_pid > 0);

        if abort {
            assert!(is_alive(pid) && is_alive(helper_pid));
            let dirs: Vec<_> = std::fs::read_dir(&state)
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                .collect();
            assert_eq!(dirs.len(), 1);
            assert!(
                std::fs::read(dirs[0].path().join("synthetic-pat-marker")).unwrap()
                    == b"fixture-cleanup-pat"
            );
            cleanup.task.abort();
            assert!((&mut cleanup.task).await.unwrap_err().is_cancelled());
        } else {
            assert_eq!(
                (&mut cleanup.task).await.unwrap().unwrap(),
                "synthetic answer"
            );
        }

        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if !is_alive(pid) && !is_alive(helper_pid) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("synthetic process group did not exit");
        assert_eq!(std::fs::read_dir(&state).unwrap().count(), 1);
        assert!(state.join("receipt.json").is_file());
        let observer = cleanup.observer.clone();
        drop(cleanup);
        assert_eq!(observer.group_signals.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn panicking_fixture_and_cancelled_worker_signal_group_only_once() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    struct WorkerFinished(Arc<AtomicBool>);
    impl Drop for WorkerFinished {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    let mut config = fixture();
    config.token = Some("fixture-cleanup-pat".into());
    let observer = Arc::new(TestObserver::default());
    config.observer = Some(observer.clone());
    let state = config.state.clone();
    let finished = Arc::new(AtomicBool::new(false));
    let done = finished.clone();
    let task = tokio::spawn(async move {
        let _done = WorkerFinished(done);
        run(&config, "cleanup-abort", vec![]).await
    });
    let cleanup = CleanupFixture {
        state: state.clone(),
        observer: observer.clone(),
        task,
    };
    tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            if std::fs::read(state.join("receipt.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
                .and_then(|value| {
                    value.as_array().and_then(|entries| {
                        entries
                            .iter()
                            .find_map(|entry| entry["helper_pid"].as_i64())
                    })
                })
                .is_some()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("synthetic runtime did not start its helper");
    let pid = observer.pid.load(Ordering::SeqCst);
    assert!(pid > 0 && is_alive(pid));

    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _cleanup = cleanup;
        panic!("synthetic fixture panic");
    }));
    assert!(panic.is_err());
    tokio::time::timeout(Duration::from_secs(10), async {
        while !finished.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("synthetic worker did not stop");
    assert_eq!(observer.group_signals.load(Ordering::SeqCst), 1);
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if !is_alive(pid) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("synthetic process group did not exit");
    assert!(!state.exists());
}

#[tokio::test]
async fn cancelled_waiter_keeps_session_locked_until_runtime_is_reaped() {
    let mut config = fixture();
    config.timeout = Duration::from_secs(15);
    let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let id = sessions::create_copilot_session(
        repo,
        &config.model,
        sessions::ProviderBinding::Server(config.identity()),
    )
    .unwrap();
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
    let a = sessions::create_copilot_session(
        repo,
        &config.model,
        sessions::ProviderBinding::Server(config.identity()),
    )
    .unwrap();
    let b = sessions::create_copilot_session(
        repo,
        &config.model,
        sessions::ProviderBinding::Server(config.identity()),
    )
    .unwrap();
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
        logins: Default::default(),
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
        approvals: Default::default(),
        warmups: Default::default(),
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
            approvals: Default::default(),
            warmups: Default::default(),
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
    let body = serde_json::json!({"sessionId": id, "message": "fixture-measure", "expectedProvider": "copilot-chat-only", "context": {"repositoryId": repo}});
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
        approvals: Default::default(),
        warmups: Default::default(),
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
    assert_eq!(result["stats"]["modelCalls"], 2);
    assert_eq!(result["stats"]["usage"]["inputTokens"], 430);
    assert_eq!(result["stats"]["usage"]["cacheWriteTokens"], 7);
    assert_eq!(result["stats"]["usedTokens"], 456);
    assert_eq!(result["stats"]["windowTokens"], 32000);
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
        logins: Default::default(),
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
        approvals: Default::default(),
        warmups: Default::default(),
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
    let mut pat_headers = headers.clone();
    pat_headers.insert("host", HeaderValue::from_static("127.0.0.1:0"));
    pat_headers.insert("origin", HeaderValue::from_static("http://127.0.0.1:0"));
    pat_headers.insert("content-type", HeaderValue::from_static("application/json"));
    pat_headers.insert(
        "x-jaine-copilot-pat",
        HeaderValue::from_static("fixture-pat-a"),
    );
    let pat_create = serde_json::json!({
        "repositoryId": repo, "model": "synthetic-model", "authMode": "pat"
    });
    let response = crate::create_copilot_session(
        State(state.clone()),
        pat_headers.clone(),
        Bytes::from(pat_create.to_string()),
    )
    .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let pat_created: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    let pat_id = pat_created["sessionId"].as_str().unwrap();
    let mut wrong_pat = pat_headers.clone();
    wrong_pat.insert(
        "x-jaine-copilot-pat",
        HeaderValue::from_static("fixture-pat-b"),
    );
    for (request_headers, request) in [
        (wrong_pat, body(Some(pat_id), repo, true)),
        (headers.clone(), body(Some(pat_id), repo, true)),
        (pat_headers.clone(), body(Some(id), repo, true)),
        (pat_headers.clone(), body(None, repo, true)),
        (pat_headers.clone(), body(Some(&missing), repo, true)),
        (pat_headers.clone(), body(Some(&ollama), repo, true)),
        (
            pat_headers.clone(),
            body(Some(pat_id), "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb", true),
        ),
    ] {
        let response = crate::chat_handler(State(state.clone()), request_headers, request).await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(!copilot.state.join("receipt.json").exists());
    }
    let mut no_server_token = state.config.clone();
    no_server_token.copilot.as_mut().unwrap().token = None;
    let no_server_token = Arc::new(crate::AppState {
        config: no_server_token,
        project_data: None,
        approvals: Default::default(),
        warmups: Default::default(),
    });
    let response = crate::chat_handler(
        State(no_server_token),
        headers.clone(),
        body(Some(id), repo, true),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(!copilot.state.join("receipt.json").exists());
    let mut wrong_pat_config = state.config.clone();
    wrong_pat_config.copilot.as_mut().unwrap().identity = uuid::Uuid::new_v4();
    let wrong_pat_state = Arc::new(crate::AppState {
        config: wrong_pat_config,
        project_data: None,
        approvals: Default::default(),
        warmups: Default::default(),
    });
    let response = crate::chat_handler(
        State(wrong_pat_state),
        pat_headers.clone(),
        body(Some(pat_id), repo, true),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let pat_lease = sessions::bind_chat(pat_id, repo).unwrap();
    let response = crate::chat_handler(
        State(state.clone()),
        pat_headers.clone(),
        body(Some(pat_id), repo, true),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    drop(pat_lease);
    assert!(!copilot.state.join("receipt.json").exists());
    let response = crate::chat_handler(
        State(state.clone()),
        pat_headers,
        body(Some(pat_id), repo, true),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let receipt: serde_json::Value =
        serde_json::from_slice(&std::fs::read(copilot.state.join("receipt.json")).unwrap())
            .unwrap();
    assert_eq!(receipt[0]["fixture_pat_a"], true);
    assert!(!receipt.to_string().contains("fixture-pat-a"));
    std::fs::remove_file(copilot.state.join("receipt.json")).unwrap();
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
        approvals: Default::default(),
        warmups: Default::default(),
    });
    let response =
        crate::chat_handler(State(wrong), headers.clone(), body(Some(id), repo, true)).await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let mut disabled_config = state.config.clone();
    disabled_config.copilot = None;
    let disabled = Arc::new(crate::AppState {
        config: disabled_config,
        project_data: None,
        approvals: Default::default(),
        warmups: Default::default(),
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
        approvals: Default::default(),
        warmups: Default::default(),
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
    sessions::clear_session(pat_id).unwrap();
    sessions::clear_session(&ollama).unwrap();
    server.abort();
    std::fs::remove_dir_all(copilot.state).unwrap();
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[tokio::test]
#[ignore = "requires verified CLI in runtime-test-scratch/copilot/bin/copilot and macOS sandbox-exec"]
async fn real_runtime_pat_offline_fails_safely() {
    use axum::{
        body::{Bytes, to_bytes},
        extract::State,
        http::{HeaderMap, HeaderValue, StatusCode},
    };
    use std::os::unix::fs::DirBuilderExt;
    use std::sync::{Arc, atomic::Ordering};

    let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
    let scratch = cwd.join("runtime-test-scratch");
    let cli = scratch.join("copilot/bin/copilot");
    assert!(verified_cli(&cli), "verified CLI is required");

    if std::env::var_os("JAINE_OFFLINE_PAT_CHILD").is_none() {
        let exe = std::env::current_exe().unwrap().canonicalize().unwrap();
        let run = scratch.join(format!("pat-offline-{}", uuid::Uuid::new_v4()));
        std::fs::DirBuilder::new().mode(0o700).create(&run).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(run.clone());
        let state = run.join("state");
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&state)
            .unwrap();
        for path in [&cwd, &exe, &run] {
            assert!(!path.to_string_lossy().contains(['"', '\\']));
        }
        // Runtime verification opens each ancestor directory without following symlinks.
        let parents = cwd
            .ancestors()
            .filter(|path| path.starts_with("/Users"))
            .map(|path| format!(r#"(allow file-read* (literal "{}"))"#, path.display()))
            .collect::<String>();
        let profile = format!(
            r#"(version 1)(allow default)(deny network*)(deny file-read* (subpath "/Users"))(allow file-read* (subpath "{}"))(allow file-read* (literal "{}"))(deny file-write*)(allow file-write* (subpath "{}"))(allow file-write* (literal "/dev/null")){}"#,
            cwd.display(),
            exe.display(),
            run.display(),
            parents
        );
        let status = std::process::Command::new("/usr/bin/sandbox-exec")
            .args(["-p", &profile])
            .arg(&exe)
            .args([
                "--exact",
                "copilot::tests::real_runtime_pat_offline_fails_safely",
                "--ignored",
                "--nocapture",
            ])
            .env_clear()
            .env("JAINE_OFFLINE_PAT_CHILD", "1")
            .env("JAINE_OFFLINE_PAT_STATE", &state)
            .env("HOME", &run)
            .env("TMPDIR", &run)
            .env("PATH", "/usr/bin:/bin")
            .status()
            .unwrap();
        assert!(status.success(), "sandboxed offline test failed");
        return;
    }

    // The parent applies the full deny-network profile; also check inherited loopback denial.
    let denied = std::net::TcpStream::connect_timeout(
        &"127.0.0.1:9".parse().unwrap(),
        Duration::from_secs(1),
    )
    .unwrap_err();
    assert_eq!(denied.raw_os_error(), Some(libc::EPERM));
    let state_dir = PathBuf::from(std::env::var_os("JAINE_OFFLINE_PAT_STATE").unwrap());
    assert!(private_directory(&state_dir));
    let observer = Arc::new(TestObserver::default());
    let copilot = Config {
        identity: uuid::Uuid::new_v4(),
        cli,
        state: state_dir.clone(),
        model: "synthetic-model".into(),
        system: None,
        reasoning_effort: None,
        owner: None,
        pool: None,
        token: None,
        interactive_home: None,
        timeout: Duration::from_secs(45),
        grounded_2c8: false,
        provider_url: None,
        verify_runtime: true,
        observer: Some(observer.clone()),
    };
    let state = api_state(copilot);
    let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let pat = "fixture-offline-pat-only";
    let mut headers = HeaderMap::new();
    headers.insert(
        "authorization",
        HeaderValue::from_static("Bearer agent-secret"),
    );
    headers.insert("host", HeaderValue::from_static("127.0.0.1:18787"));
    headers.insert("origin", HeaderValue::from_static("http://127.0.0.1:18787"));
    headers.insert("content-type", HeaderValue::from_static("application/json"));
    headers.insert("x-jaine-copilot-pat", HeaderValue::from_static(pat));
    let create =
        serde_json::json!({"repositoryId": repo, "model": "synthetic-model", "authMode": "pat"});
    let response = crate::create_copilot_session(
        State(state.clone()),
        headers.clone(),
        Bytes::from(create.to_string()),
    )
    .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains(pat));
    let result: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let id = result["sessionId"].as_str().unwrap();
    let body = serde_json::json!({"sessionId": id, "message": "synthetic offline prompt", "expectedProvider": "copilot-chat-only", "context": {"repositoryId": repo}});
    let response = crate::chat_handler(State(state), headers, Bytes::from(body.to_string())).await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(!text.contains(pat));
    let result: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(result["error"], "Copilot chat failed or timed out");
    assert_eq!(result["reply"], "");
    assert_eq!(result["toolsUsed"], serde_json::json!([]));
    assert!(observer.session_create_failed.load(Ordering::SeqCst));
    let pid = observer.pid.load(Ordering::SeqCst);
    assert!(pid > 0);
    assert!(!is_alive(pid));
    assert_eq!(std::fs::read_dir(&state_dir).unwrap().count(), 0);
    assert!(sessions::get_session_turns(id).unwrap().is_empty());
    sessions::clear_session(id).unwrap();
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[tokio::test]
#[ignore = "requires verified CLI in runtime-test-scratch/copilot/bin/copilot and macOS sandbox-exec"]
async fn real_runtime_uses_local_model_without_tools_or_cross_session_history() {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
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
        system: None,
        reasoning_effort: None,
        owner: None,
        pool: None,
        token: Some("synthetic-token".into()),
        interactive_home: None,
        timeout: Duration::from_secs(60),
        grounded_2c8: false,
        provider_url: Some(format!("http://127.0.0.1:{port}/v1")),
        verify_runtime: false,
        observer: None,
    };
    let server = tokio::spawn(async move {
        let mut requests = Vec::new();
        for _ in 0..4 {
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
    let id = sessions::create_copilot_session(
        repo,
        &config.model,
        sessions::ProviderBinding::Server(config.identity()),
    )
    .unwrap();
    for prompt in ["synthetic first", "synthetic follow-up"] {
        let lease = sessions::bind_chat(&id, repo).unwrap();
        assert_eq!(
            chat(config.clone(), id.clone(), prompt.into(), lease)
                .await
                .unwrap(),
            "synthetic answer"
        );
    }
    // One kept process answers two questions without carrying anything between them.
    let observer = std::sync::Arc::new(TestObserver::default());
    let mut kept = reusing(config.clone());
    kept.observer = Some(observer.clone());
    let mut processes = Vec::new();
    for prompt in ["synthetic private question", "synthetic later question"] {
        assert_eq!(
            run(&kept, prompt, vec![]).await.unwrap(),
            "synthetic answer"
        );
        processes.push(observer.pid.load(std::sync::atomic::Ordering::SeqCst));
        observer.pid.store(0, std::sync::atomic::Ordering::SeqCst);
    }
    assert!(processes[0] > 0);
    // No second process was started.
    assert_eq!(processes[1], 0);
    kept.stop_runtimes().await;
    let requests = server.await.unwrap();
    assert!(requests[3].to_string().contains("synthetic later question"));
    assert!(
        !requests[3]
            .to_string()
            .contains("synthetic private question")
    );
    assert!(!requests[3].to_string().contains("synthetic first"));
    assert!(requests[1].to_string().contains("synthetic first"));
    assert!(!requests[1].to_string().contains(repo));
    sessions::clear_session(&id).unwrap();
    assert_eq!(std::fs::read_dir(&state).unwrap().count(), 0);
    std::fs::remove_dir(&state).unwrap();
    std::fs::remove_file(scratch.join("wrapper.sh")).unwrap();
}

fn tool_catalog() -> serde_json::Value {
    serde_json::json!([{"type": "function", "function": {"name": "list_repositories"}}])
}

#[tokio::test]
async fn tool_loop_accepts_or_corrects_a_reply_before_failing() {
    use crate::provider::{LlmProvider, Message};
    let copilot = fixture();
    let config = api_state(copilot.clone()).config.clone();
    let planner = ToolLoopPlanner::new(copilot.clone(), &config).unwrap();
    let last_prompt = || {
        let receipt: serde_json::Value =
            serde_json::from_slice(&std::fs::read(copilot.state.join("receipt.json")).unwrap())
                .unwrap();
        receipt
            .as_array()
            .unwrap()
            .iter()
            .find(|request| request["method"] == "session.sendAndWait")
            .unwrap()["params"]["prompt"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    // A code fence and a null content are accepted at once; prose and a blank
    // reply are corrected once.
    for (query, correction) in [
        ("synthetic flat plan", None),
        ("synthetic fenced plan", None),
        (
            "synthetic repaired plan",
            Some("the answer was not a single JSON object"),
        ),
        (
            "synthetic blank plan",
            Some("the answer had neither content nor tool_calls"),
        ),
    ] {
        let reply = planner
            .send(&[Message::new("user", query)], &tool_catalog())
            .await
            .unwrap();
        assert_eq!(reply.tool_calls.len(), 1);
        assert_eq!(reply.tool_calls[0].function.name, "list_repositories");
        let prompt = last_prompt();
        match correction {
            Some(reason) => assert!(prompt.contains(reason)),
            None => assert!(!prompt.contains("Your previous answer")),
        }
    }
    for (query, reason) in [
        (
            "synthetic malformed plan",
            "the answer was not a single JSON object",
        ),
        (
            "synthetic forbidden plan",
            "a tool name was not in the catalogue",
        ),
    ] {
        let error = planner
            .send(&[Message::new("user", query)], &tool_catalog())
            .await
            .unwrap_err();
        assert!(matches!(error, PlannerError::InvalidPlan));
        assert!(last_prompt().contains(reason));
    }
    // A reply holding a protected value is never corrected or repeated.
    let error = planner
        .send(
            &[Message::new("user", "synthetic response secret")],
            &tool_catalog(),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, PlannerError::Safety));
    assert!(!last_prompt().contains("Your previous answer"));
    std::fs::remove_dir_all(copilot.state).unwrap();
}

#[test]
fn tool_loop_replies_are_read_strictly_apart_from_harmless_variations() {
    let object = r#"{"role":"assistant","content":"hej","tool_calls":[]}"#;
    for reply in [
        object.to_string(),
        format!("```json\n{object}\n```"),
        format!("```\n{object}\n```\n"),
    ] {
        assert_eq!(unfenced(&reply), object);
    }
    // JSON quoted in running text must not become a tool call.
    for reply in [
        format!("Exempel:\n```json\n{object}\n```"),
        format!("```json\n{object}\n```\nKlart."),
        format!("```python\n{object}\n```"),
        format!("{object}\n{object}"),
    ] {
        assert!(serde_json::from_str::<serde_json::Value>(unfenced(&reply)).is_err());
    }
    let read = |value| tool_loop_message(value, &tool_catalog()).map_err(ReplyDefect::describe);
    let call = serde_json::json!({"function": {"name": "list_repositories", "arguments": {}}});
    for value in [
        serde_json::json!({"role": "assistant", "tool_calls": [call]}),
        serde_json::json!({"role": "assistant", "content": null, "tool_calls": [call]}),
        serde_json::json!({"role": "assistant", "content": "hej", "tool_calls": null}),
        serde_json::json!({"role": "assistant", "content": "hej"}),
    ] {
        assert!(read(value).is_ok());
    }
    for (value, defect) in [
        (serde_json::json!([]), ReplyDefect::NotObject),
        (
            serde_json::json!({"role": "assistant", "content": "x", "tool_call": call}),
            ReplyDefect::UnknownField,
        ),
        (
            serde_json::json!({"role": "assistant", "content": "x", "tool_calls": null,
                "tool_call": call}),
            ReplyDefect::UnknownField,
        ),
        (
            serde_json::json!({"role": "assistant", "content": "x", "tool_calls": [],
                "tool_call": call}),
            ReplyDefect::UnknownField,
        ),
        (
            serde_json::json!({"role": "assistant", "content": 1}),
            ReplyDefect::BadField,
        ),
        (
            serde_json::json!({"role": "assistant", "tool_calls": [{"function": {}}]}),
            ReplyDefect::BadCall,
        ),
        (
            serde_json::json!({"role": "user", "content": "x"}),
            ReplyDefect::WrongRole,
        ),
        (
            serde_json::json!({"role": "assistant", "tool_calls": vec![call.clone(); 17]}),
            ReplyDefect::TooManyCalls,
        ),
        (
            serde_json::json!({"role": "assistant", "tool_calls": [
                {"function": {"name": "list_repositories", "arguments": 1}}]}),
            ReplyDefect::BadArguments,
        ),
        (
            serde_json::json!({"role": "assistant", "content": " ", "tool_calls": []}),
            ReplyDefect::Empty,
        ),
    ] {
        assert_eq!(read(value).unwrap_err(), defect.describe());
    }
}

#[derive(Clone, Default)]
struct CapturedLog(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for CapturedLog {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn copilot_replies_are_logged_only_at_debug_level_and_never_with_secrets() {
    use crate::provider::{LlmProvider, Message};
    // The log subscriber is process-wide, so each level runs in its own process.
    let Ok(level) = std::env::var("JAINE_TEST_REPLY_LOG") else {
        for level in ["debug", "info"] {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "copilot::tests::copilot_replies_are_logged_only_at_debug_level_and_never_with_secrets",
                ])
                .env("JAINE_TEST_REPLY_LOG", level)
                .output()
                .unwrap();
            assert!(output.status.success(), "{level}: {output:?}");
            assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        }
        return;
    };
    let log = CapturedLog::default();
    let writer = log.clone();
    tracing_subscriber::fmt()
        .with_env_filter(format!("info,jaine_agent::copilot={level}"))
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .init();
    let copilot = fixture();
    let config = api_state(copilot.clone()).config.clone();
    let planner = ToolLoopPlanner::new(copilot.clone(), &config).unwrap();
    for query in [
        "synthetic control characters",
        "synthetic response secret",
        "synthetic escaped secret",
    ] {
        planner
            .send(&[Message::new("user", query)], &tool_catalog())
            .await
            .unwrap_err();
    }
    // Escapes that the checks of the decoded reply never see must not reach the log.
    planner
        .send(
            &[Message::new("user", "synthetic duplicate secret")],
            &tool_catalog(),
        )
        .await
        .unwrap();
    planner
        .send(
            &[Message::new("user", "synthetic escaped prose")],
            &tool_catalog(),
        )
        .await
        .unwrap_err();
    GroundedPlanner::new(copilot.clone(), &config)
        .unwrap()
        .send(
            &[
                Message::new("system", "synthetic"),
                Message::new("user", "synthetic escaped secret"),
            ],
            &serde_json::json!([]),
        )
        .await
        .unwrap_err();
    let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    assert!(log.contains("Copilot reply could not be used"));
    assert!(!log.contains("synthetic-token") && !log.contains("u0074"));
    assert!(!log.contains('\x1b'));
    let replies = log.matches("Copilot planner reply").count();
    let withheld = log.matches("Withheld a Copilot reply").count();
    if level == "debug" {
        // Both attempts at the unusable reply are shown. The duplicate key, both
        // attempts at the escaped prose and the grounded plan are withheld.
        assert_eq!((replies, withheld), (2, 4));
        assert!(log.contains(r#"reply="synthetic\u{1b}[31m\nprose""#));
    } else {
        assert_eq!((replies, withheld), (0, 0));
        assert!(!log.contains("prose"));
    }
    std::fs::remove_dir_all(copilot.state).unwrap();
}

#[test]
fn long_logged_replies_are_cut_between_characters() {
    // The limit falls inside a two-byte character.
    let reply = format!("a{}", "ö".repeat(LOGGED_REPLY_BYTES));
    assert_eq!(logged_part(&reply).len(), LOGGED_REPLY_BYTES - 1);
    assert_eq!(logged_part("kort"), "kort");
}

#[test]
fn escapes_are_decoded_wherever_they_could_spell_a_protected_value() {
    for text in [
        r"synthetic-\u0074oken",
        r#"prose {"a":"{\"b\":\"synthetic-\\u0074oken\"}"}"#,
    ] {
        assert!(
            unescaped(text).unwrap().contains("synthetic-token"),
            "{text}"
        );
    }
    // Too deeply quoted to check, so such a reply is withheld.
    assert_eq!(unescaped(&format!(r"\u005c{}", "u005c".repeat(1000))), None);
    for (text, decoded) in [
        (r"a\/b \n \u00 \u+061 \", r"a/b \n \u00 \u+061 \"),
        (r"\u00ö \ud800", r"\u00ö \ud800"),
    ] {
        assert_eq!(unescaped(text).as_deref(), Some(decoded));
    }
}

#[tokio::test]
async fn the_tool_loop_prompt_shows_calls_and_tools_in_the_reply_format() {
    use crate::provider::{LlmProvider, Message, ToolCall, ToolFunction};
    let copilot = fixture();
    let config = api_state(copilot.clone()).config.clone();
    let planner = ToolLoopPlanner::new(copilot.clone(), &config).unwrap();
    let mut earlier = Message::new("assistant", "");
    earlier.tool_calls.push(ToolCall {
        kind: Some("function".into()),
        function: ToolFunction {
            name: "list_repositories".into(),
            arguments: serde_json::json!({"maxResults": "5"}),
        },
    });
    planner
        .send(
            &[Message::new("user", "synthetic flat plan"), earlier],
            &tool_catalog(),
        )
        .await
        .unwrap();
    let receipt: serde_json::Value =
        serde_json::from_slice(&std::fs::read(copilot.state.join("receipt.json")).unwrap())
            .unwrap();
    let params = |method: &str| {
        receipt
            .as_array()
            .unwrap()
            .iter()
            .find(|request| request["method"] == method)
            .unwrap()["params"]
            .clone()
    };
    // The protocol and the catalogue replace the runtime's own system message.
    let created = params("session.create");
    assert_eq!(created["systemMessage"]["mode"], "replace");
    let system = created["systemMessage"]["content"].as_str().unwrap();
    assert!(system.contains(r#""tool_calls":[{"name":"tool name","arguments":{}}]"#));
    // Several calls in one reply have come back as broken JSON.
    assert!(system.contains("Make at most one tool call per answer"));
    assert!(system.ends_with("\nlist_repositories()"), "{system}");
    let prompt = params("session.sendAndWait")["prompt"].clone();
    let (_, data) = prompt
        .as_str()
        .unwrap()
        .split_once("\nJSON data: ")
        .unwrap();
    let data: serde_json::Value = serde_json::from_str(data).unwrap();
    assert_eq!(
        data["messages"][1]["tool_calls"],
        serde_json::json!([{"name": "list_repositories", "arguments": {"maxResults": "5"}}])
    );
    assert_eq!(data.as_object().unwrap().len(), 1);
    std::fs::remove_dir_all(copilot.state).unwrap();
}

#[test]
fn flat_and_nested_tool_calls_are_both_read() {
    let flat = serde_json::json!({"name": "list_repositories", "arguments": {}});
    for reply in [
        serde_json::json!({"role": "assistant", "tool_calls": [flat]}),
        serde_json::json!({"role": "assistant",
            "tool_calls": [{"type": "function", "function": flat}]}),
        // Extra fields next to a complete call change nothing about it.
        serde_json::json!({"role": "assistant", "tool_name": null, "tool_calls": [
            {"id": "1", "type": "function", "name": "list_repositories", "arguments": {}}]}),
        serde_json::json!({"role": "assistant", "tool_calls": [
            {"name": "list_repositories", "parameters": {}}]}),
    ] {
        let message = tool_loop_message(reply.clone(), &tool_catalog()).unwrap();
        assert_eq!(
            message.tool_calls[0].function.name, "list_repositories",
            "{reply}"
        );
    }
    for call in [
        serde_json::json!({"name": "list_repositories"}),
        serde_json::json!({"name": "list_repositories", "arguments": {}, "parameters": {}}),
        serde_json::json!({"recipient": flat}),
    ] {
        let reply = serde_json::json!({"role": "assistant", "tool_calls": [call]});
        assert_eq!(
            tool_loop_message(reply, &tool_catalog()).unwrap_err(),
            ReplyDefect::BadCall,
            "{call}"
        );
    }
    let unknown = serde_json::json!({"role": "assistant", "tool_calls": [
        {"name": "unknown", "arguments": {}, "id": "1"}]});
    assert_eq!(
        tool_loop_message(unknown, &tool_catalog()).unwrap_err(),
        ReplyDefect::UnknownTool
    );
}

#[test]
fn mcp_status_events_name_their_server() {
    let data = serde_json::json!({"serverName": "synthetic", "status": "connected"});
    assert_eq!(
        event_mark("session.mcp_server_status_changed", &data),
        "mcp.connected.synthetic"
    );
    let odd = serde_json::json!({"serverName": format!("plugin:a/{}", "b".repeat(80)),
        "status": "failed"});
    let mark = event_mark("session.mcp_server_status_changed", &odd);
    assert!(
        mark.starts_with("mcp.failed.plugin-a-bbb") && mark.len() == 64,
        "{mark}"
    );
    assert_eq!(event_mark("session.idle", &data), "session.idle");
    assert_eq!(
        event_mark("session.mcp_server_status_changed", &serde_json::json!({})),
        "session.mcp_server_status_changed"
    );
}

#[tokio::test]
async fn a_chosen_reasoning_level_reaches_the_session() {
    let config = fixture().with_reasoning_effort(Some("low"));
    run(&config, "synthetic prompt", vec![]).await.unwrap();
    let receipt: serde_json::Value =
        serde_json::from_slice(&std::fs::read(config.state.join("receipt.json")).unwrap()).unwrap();
    let create = receipt
        .as_array()
        .unwrap()
        .iter()
        .find(|request| request["method"] == "session.create")
        .unwrap();
    assert_eq!(
        create["params"]["inference"]["reasoningEffort"], "low",
        "{create}"
    );
    std::fs::remove_dir_all(config.state).unwrap();
}

/// A configuration whose chat session keeps its runtime, as in web mode.
fn reusing(mut config: Config) -> Config {
    config.pool = Some(std::sync::Arc::default());
    config.for_session(&uuid::Uuid::new_v4().to_string())
}

/// What the synthetic runtime that answered last has received.
fn last_receipt(config: &Config) -> (u32, usize) {
    let receipt: serde_json::Value =
        serde_json::from_slice(&std::fs::read(config.state.join("receipt.json")).unwrap()).unwrap();
    let requests = receipt.as_array().unwrap();
    let sessions = requests
        .iter()
        .filter(|request| request["method"] == "session.create")
        .count();
    (
        u32::try_from(receipt[0]["pid"].as_u64().unwrap()).unwrap(),
        sessions,
    )
}

fn runtime_directories(config: &Config) -> usize {
    std::fs::read_dir(&config.state)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .count()
}

/// Waits for a stopped process to be gone, including its reaping.
async fn gone(pid: u32) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while is_alive(pid) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the runtime did not exit");
}

#[tokio::test]
async fn a_chat_session_keeps_one_runtime_until_it_ends() {
    let config = reusing(fixture());
    run(&config, "first", vec![]).await.unwrap();
    let (pid, sessions) = last_receipt(&config);
    assert_eq!((sessions, runtime_directories(&config)), (1, 1));
    // The same process answers the next question, in a session of its own.
    run(&config, "second", vec![]).await.unwrap();
    assert_eq!(last_receipt(&config), (pid, 2));
    assert!(is_alive(pid));

    let owner = config.owner.clone().unwrap();
    config.end_session(&owner).await;
    // Ending waits for the process, and its directory is already gone.
    assert!(!is_alive(pid));
    assert_eq!(runtime_directories(&config), 0);
    run(&config, "third", vec![]).await.unwrap();
    let (next, sessions) = last_receipt(&config);
    assert!(next != pid && sessions == 1);
    config.shut_down().await;
    assert!(!is_alive(next));
    // After shutting down nothing is kept.
    run(&config, "fourth", vec![]).await.unwrap();
    assert_eq!(runtime_directories(&config), 0);
    std::fs::remove_dir_all(config.state).unwrap();
}

#[tokio::test]
async fn a_kept_runtime_is_never_shared_with_another_session_or_credential() {
    let first = reusing(fixture());
    run(&first, "question", vec![]).await.unwrap();
    let (pid, _) = last_receipt(&first);
    let other = first.clone().for_session(&uuid::Uuid::new_v4().to_string());
    run(&other, "question", vec![]).await.unwrap();
    let (other_pid, sessions) = last_receipt(&first);
    assert!(other_pid != pid && sessions == 1);

    // A changed credential stops the session's earlier runtime.
    let changed = first
        .clone()
        .with_model_and_pat(&first.model, Some("another-synthetic-pat"));
    run(&changed, "question", vec![]).await.unwrap();
    let (changed_pid, sessions) = last_receipt(&first);
    assert!(changed_pid != pid && sessions == 1);
    gone(pid).await;
    // A new login makes every kept runtime unusable.
    first.stop_runtimes().await;
    gone(changed_pid).await;
    gone(other_pid).await;
    assert_eq!(runtime_directories(&first), 0);
    std::fs::remove_dir_all(first.state).unwrap();
}

#[tokio::test]
async fn a_failed_or_dead_runtime_is_replaced() {
    let config = reusing(fixture());
    run(&config, "question", vec![]).await.unwrap();
    let (pid, _) = last_receipt(&config);
    assert_eq!(
        run(&config, "failure", vec![]).await.unwrap_err(),
        "Copilot chat failed"
    );
    // The failing runtime is not kept.
    gone(pid).await;
    assert_eq!(runtime_directories(&config), 0);
    run(&config, "question", vec![]).await.unwrap();
    let (pid, _) = last_receipt(&config);
    // A runtime that has exited while waiting is not used again.
    assert!(crate::platform::process::kill_process(pid));
    tokio::time::sleep(Duration::from_millis(200)).await;
    run(&config, "question", vec![]).await.unwrap();
    let (next, sessions) = last_receipt(&config);
    assert!(next != pid && sessions == 1);
    config.stop_runtimes().await;
    gone(next).await;
    assert_eq!(runtime_directories(&config), 0);
    std::fs::remove_dir_all(config.state).unwrap();
}

#[tokio::test]
async fn a_runtime_that_cannot_close_its_session_is_not_kept() {
    let config = reusing(fixture());
    std::fs::write(config.state.join("detach-failure"), "").unwrap();
    assert_eq!(
        run(&config, "question", vec![]).await.unwrap(),
        "synthetic answer"
    );
    gone(last_receipt(&config).0).await;
    assert_eq!(runtime_directories(&config), 0);
    std::fs::remove_dir_all(config.state).unwrap();
}

#[tokio::test]
async fn a_runtime_in_use_during_a_new_login_is_not_kept() {
    let config = reusing(fixture());
    let asking = {
        let config = config.clone();
        tokio::spawn(async move { run(&config, "slow", vec![]).await })
    };
    tokio::time::timeout(Duration::from_secs(10), async {
        while !std::fs::read_to_string(config.state.join("receipt.json"))
            .is_ok_and(|receipt| receipt.contains("session.sendAndWait"))
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    config.stop_runtimes().await;
    assert_eq!(asking.await.unwrap().unwrap(), "synthetic answer");
    assert_eq!(runtime_directories(&config), 0);
    std::fs::remove_dir_all(config.state).unwrap();
}

#[test]
fn a_kept_runtime_expires_by_wall_clock_time() {
    let now = std::time::SystemTime::now();
    assert!(!expired(now));
    assert!(expired(now - IDLE_LIMIT));
    // A clock set back must not keep a runtime alive.
    assert!(expired(now + Duration::from_secs(60)));
}

#[tokio::test]
async fn a_used_up_quota_is_named_without_repeating_the_sdk_error() {
    use crate::provider::{LlmProvider, Message, ProviderError};
    let copilot = reusing(fixture());
    let config = api_state(copilot.clone()).config.clone();
    let planner = ToolLoopPlanner::new(copilot.clone(), &config).unwrap();
    let error = planner
        .send(&[Message::new("user", "synthetic quota")], &tool_catalog())
        .await
        .unwrap_err();
    let failure = classify_grounded_error(&crate::grounded::GroundedError::Planner(
        error.kind(),
        error.to_string(),
    ));
    assert_eq!(failure.code(), "planner_quota");
    assert_eq!(
        grounded_failure_code(failure.message()),
        Some("planner_quota")
    );
    assert!(!failure.message().contains("synthetic-request"));
    // Asked once: a new attempt would meet the same quota.
    let receipt = std::fs::read_to_string(copilot.state.join("receipt.json")).unwrap();
    assert_eq!(receipt.matches("session.sendAndWait").count(), 1);
    assert_eq!(runtime_directories(&copilot), 0);
    std::fs::remove_dir_all(copilot.state).unwrap();
}

#[test]
fn usage_is_logged_as_numbers_only() {
    let data = serde_json::json!({"inputTokens": 100, "cacheReadTokens": 40,
        "timeToFirstTokenMs": 12.5, "model": "synthetic", "outputTokens": "secret"});
    assert_eq!(
        usage_summary(&data),
        "input=100 cached=40 first_token_ms=13"
    );
    assert_eq!(usage_summary(&serde_json::json!({})), "");
    let sample = chat_usage(&data);
    assert_eq!(sample.output_tokens, None);
    assert_eq!(sample.first_token_ms, Some(12.5));
    let sample = chat_usage(
        &serde_json::json!({"cacheWriteTokens":34,"reasoningTokens":9,"cost":0.012,"requestBodyBytes":199}),
    );
    assert_eq!(sample.cache_write_tokens, Some(34));
    assert_eq!(sample.reasoning_tokens, Some(9));
    assert_eq!(sample.cost, Some(0.012));
    assert_eq!(sample.request_body_bytes, Some(199));
    // Copilot's own amount for the request is nested, in nano AI units.
    let sample = chat_usage(
        &serde_json::json!({"cost":0.33,"copilotUsage":{"model":"m","totalNanoAiu":1_500_000_000.0}}),
    );
    assert_eq!(sample.nano_aiu, Some(1_500_000_000.0));
    assert_eq!(sample.cost, Some(0.33));
    assert_eq!(chat_usage(&serde_json::json!({"cost":0.33})).nano_aiu, None);
}

#[tokio::test]
async fn the_text_chat_names_a_used_up_quota() {
    let copilot = fixture();
    let error = run(&copilot, "synthetic exhausted account", vec![])
        .await
        .unwrap_err();
    assert_eq!(error, QUOTA_EXCEEDED);
    std::fs::remove_dir_all(copilot.state).unwrap();
}
