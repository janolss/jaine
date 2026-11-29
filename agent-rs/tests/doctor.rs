use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

struct Fixture {
    root: PathBuf,
    agent: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("doctor-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join("bin")).unwrap();
        fs::create_dir_all(root.join("work")).unwrap();
        let agent = root.join(format!("bin/jaine-agent{}", std::env::consts::EXE_SUFFIX));
        fs::hard_link(env!("CARGO_BIN_EXE_jaine-agent"), &agent).unwrap();
        Self { root, agent }
    }

    fn run(&self, env: &[(&str, &str)]) -> Output {
        self.run_args(&["doctor"], env)
    }

    fn run_args(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        let mut command = Command::new(&self.agent);
        command
            .args(args)
            .current_dir(self.root.join("work"))
            .env_clear()
            .env("HOME", self.root.join("home"))
            .env("AGENT_TOKEN", "test-token");
        for (key, value) in env {
            command.env(key, value);
        }
        command.output().unwrap()
    }

    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "linux", target_arch = "x86_64")
    ))]
    fn bundle(&self) {
        let root = self.root.join("modelm8");
        fs::create_dir_all(root.join("bin")).unwrap();
        fs::create_dir_all(root.join("runtime")).unwrap();
        let launcher = root.join("bin/modelm8");
        fs::write(
            &launcher,
            format!("#!/bin/sh\ntouch '{}'\n", self.root.join("ran").display()),
        )
        .unwrap();
        fs::write(root.join("runtime/node"), "not a runtime").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).unwrap();
            fs::set_permissions(root.join("runtime/node"), fs::Permissions::from_mode(0o755))
                .unwrap();
        }
        fs::write(
            root.join("manifest.json"),
            format!(
                r#"{{"name":"modelM8","target":"{}","mcp":{{"transports":["stdio"]}},"compatibility":{{"jaine":"={}","jaineRevision":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}}}}"#,
                if cfg!(target_os = "linux") { "linux-x64" } else { "macos-arm64" },
                env!("CARGO_PKG_VERSION")
            ),
        )
        .unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[cfg(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(target_os = "linux", target_arch = "x86_64")
))]
#[test]
fn web_key_doctor_does_not_require_a_stored_key() {
    let fixture = Fixture::new();
    fixture.bundle();
    let output = fixture.run(&[
        ("MODELM8_TRANSPORT", "bundled"),
        ("JAINE_WEB_MODELM8_KEY", "true"),
        ("TWO_C8_BASE_URL", "http://127.0.0.1:1"),
        ("USE_LLM", "false"),
    ]);
    assert!(output.status.success(), "{}", text(&output));
    assert!(text(&output).contains("key must be supplied"));
    assert!(!fixture.root.join("ran").exists());
}

#[test]
fn web_key_agent_rejects_unsafe_modes_before_start() {
    let fixture = Fixture::new();
    for settings in [
        vec![
            ("MODELM8_TRANSPORT", "http"),
            ("JAINE_WEB_MODELM8_KEY", "true"),
            ("TWO_C8_BASE_URL", "https://example.test"),
        ],
        vec![
            ("MODELM8_TRANSPORT", "bundled"),
            ("JAINE_WEB_MODELM8_KEY", "true"),
            ("JAINE_PERSIST_SESSIONS", "true"),
            ("TWO_C8_BASE_URL", "https://example.test"),
        ],
        vec![
            ("MODELM8_TRANSPORT", "bundled"),
            ("JAINE_WEB_MODELM8_KEY", "true"),
            ("TWO_C8_BASE_URL", "http://example.test"),
        ],
        vec![
            ("MODELM8_TRANSPORT", "bundled"),
            ("JAINE_WEB_MODELM8_KEY", "true"),
            ("AGENT_TOKEN", "dev-change-me"),
            ("TWO_C8_BASE_URL", "https://example.test"),
        ],
        vec![("JAINE_WEB_MODELM8_KEY", "maybe")],
    ] {
        let output = fixture.run_args(&[], &settings);
        assert!(!output.status.success());
        assert!(text(&output).contains("config error"));
    }
    assert!(!fixture.root.join("ran").exists());
}

#[cfg(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(target_os = "linux", target_arch = "x86_64")
))]
#[tokio::test]
async fn web_key_agent_waits_for_explicit_request_without_logging_key() {
    use std::io::BufRead;
    use std::process::Stdio;
    use std::sync::mpsc;

    let fixture = Fixture::new();
    fixture.bundle();
    struct ChildGuard(std::process::Child);
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let mut child = ChildGuard(
        Command::new(&fixture.agent)
            .current_dir(fixture.root.join("work"))
            .env_clear()
            .env("HOME", fixture.root.join("home"))
            .env("PORT", "0")
            .env("AGENT_TOKEN", "test-token")
            .env("MODELM8_TRANSPORT", "bundled")
            .env("JAINE_WEB_MODELM8_KEY", "true")
            .env("TWO_C8_BASE_URL", "http://127.0.0.1:1")
            .env("USE_LLM", "false")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let stdout = child.0.stdout.take().unwrap();
    let (sender, receiver) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut output = String::new();
        for line in std::io::BufReader::new(stdout).lines() {
            let line = line.unwrap();
            if line.contains("JAIne agent on http://") {
                let address = line.split("http://").nth(1).unwrap().trim().to_string();
                sender.send(address).unwrap();
            }
            output.push_str(&line);
            output.push('\n');
        }
        output
    });
    let address = receiver.recv_timeout(Duration::from_secs(10)).unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    assert!(!fixture.root.join("ran").exists());
    let capabilities: serde_json::Value = client
        .get(format!("http://{address}/v1/capabilities"))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(capabilities["modelm8"]["webKeyStart"], true);
    let response = client
        .post(format!("http://{address}/v1/modelm8/api-key"))
        .bearer_auth("test-token")
        .json(&serde_json::json!({"apiKey":"synthetic-web-key"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::ACCEPTED);
    assert!(!response.text().await.unwrap().contains("synthetic-web-key"));
    tokio::time::timeout(Duration::from_secs(5), async {
        while !fixture.root.join("ran").exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    child.0.kill().unwrap();
    child.0.wait().unwrap();
    let mut stderr = String::new();
    child
        .0
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    let stdout = reader.join().unwrap();
    assert!(!stdout.contains("synthetic-web-key"));
    assert!(!stderr.contains("synthetic-web-key"));
}

#[test]
fn startup_log_omits_ollama_url() {
    use std::io::BufRead;
    use std::process::Stdio;
    use std::sync::mpsc;

    let fixture = Fixture::new();
    let mut child = Command::new(&fixture.agent)
        .current_dir(fixture.root.join("work"))
        .env_clear()
        .env("HOME", fixture.root.join("home"))
        .env("PORT", "0")
        .env("AGENT_TOKEN", "test-token")
        .env(
            "OLLAMA_BASE_URL",
            "http://synthetic-user:synthetic-password@127.0.0.1:1/synthetic-path?token=synthetic-query",
        )
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let (sender, receiver) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut output = String::new();
        for line in std::io::BufReader::new(stdout).lines() {
            let line = line.unwrap();
            output.push_str(&line);
            output.push('\n');
            if line.contains("ollama →") {
                break;
            }
        }
        sender.send(output).unwrap();
    });
    let output = receiver.recv_timeout(Duration::from_secs(10));
    child.kill().unwrap();
    child.wait().unwrap();
    reader.join().unwrap();
    let output = output.expect("agent startup log was not emitted");
    assert!(output.contains("ollama → konfigurerad"));
    for secret in [
        "synthetic-user",
        "synthetic-password",
        "synthetic-path",
        "synthetic-query",
    ] {
        assert!(!output.contains(secret));
    }
}

fn loopback() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    (listener, url)
}

fn serve_once(
    listener: TcpListener,
    response: String,
    delay: Duration,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        let (mut stream, _) = loop {
            match listener.accept() {
                Ok(connection) => break connection,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline, "no diagnostic request arrived");
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(error) => panic!("loopback accept failed: {error}"),
            }
        };
        // Accepted sockets can inherit nonblocking mode from the listener.
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut request = [0; 4096];
        let len = stream.read(&mut request).unwrap();
        assert!(request[..len].starts_with(b"GET /api/tags HTTP/1.1\r\n"));
        std::thread::sleep(delay);
        let _ = stream.write_all(response.as_bytes());
    })
}

#[test]
fn ollama_opt_in_checks_exact_configured_model() {
    let fixture = Fixture::new();
    for (models, present) in [
        (r#"{"models":[{"name":"synthetic:tag"}]}"#, true),
        (r#"{"models":[{"name":"another:tag"}]}"#, false),
    ] {
        let (listener, url) = loopback();
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            models.len(),
            models
        );
        let server = serve_once(listener, response, Duration::ZERO);
        let output = fixture.run_args(
            &["doctor", "--ollama"],
            &[("OLLAMA_BASE_URL", &url), ("OLLAMA_MODEL", "synthetic:tag")],
        );
        server.join().unwrap();
        assert_eq!(output.status.success(), present, "{}", text(&output));
        assert!(text(&output).contains("server responded with a valid model list"));
        assert!(text(&output).contains(if present {
            "model is present"
        } else {
            "model is missing"
        }));
    }
}

#[test]
fn ollama_timeout_and_server_failures_are_safe() {
    let fixture = Fixture::new();
    let (listener, url) = loopback();
    let server = serve_once(listener, String::new(), Duration::from_millis(300));
    let output = fixture.run_args(
        &["doctor", "--ollama"],
        &[("OLLAMA_BASE_URL", &url), ("OLLAMA_TIMEOUT_MS", "50")],
    );
    server.join().unwrap();
    assert!(!output.status.success());
    assert!(text(&output).contains("timed out"), "{}", text(&output));

    let (listener, url) = loopback();
    drop(listener);
    let output = fixture.run_args(&["doctor", "--ollama"], &[("OLLAMA_BASE_URL", &url)]);
    assert!(!output.status.success());
    assert!(
        text(&output).contains("server is unreachable"),
        "{}",
        text(&output)
    );

    let (listener, url) = loopback();
    let server = serve_once(
        listener,
        "HTTP/1.1 401 Unauthorized\r\nContent-Length: 16\r\n\r\nsynthetic-secret".into(),
        Duration::ZERO,
    );
    let output = fixture.run_args(
        &["doctor", "--ollama"],
        &[("OLLAMA_BASE_URL", &url), ("OLLAMA_MODEL", "model-secret")],
    );
    server.join().unwrap();
    assert!(!output.status.success());
    assert!(text(&output).contains("request failed"));
    assert!(!text(&output).contains("synthetic-secret"));
    assert!(!text(&output).contains("model-secret"));

    let (listener, url) = loopback();
    let server = serve_once(
        listener,
        "HTTP/1.1 200 OK\r\nContent-Length: 16\r\n\r\nsynthetic-secret".into(),
        Duration::ZERO,
    );
    let output = fixture.run_args(&["doctor", "--ollama"], &[("OLLAMA_BASE_URL", &url)]);
    server.join().unwrap();
    assert!(!output.status.success());
    assert!(text(&output).contains("invalid response"));
    assert!(!text(&output).contains("synthetic-secret"));
}

#[test]
fn offline_disabled_and_invalid_config_never_contact_ollama() {
    let fixture = Fixture::new();
    let (listener, url) = loopback();
    listener.set_nonblocking(true).unwrap();
    let credential_url = url.replacen("http://", "http://user:credential-secret@", 1);
    for (args, env, succeeds, message) in [
        (
            vec!["doctor"],
            vec![("OLLAMA_BASE_URL", url.as_str())],
            true,
            "offline checks only",
        ),
        (
            vec!["doctor", "--ollama"],
            vec![("OLLAMA_BASE_URL", url.as_str()), ("USE_LLM", "false")],
            true,
            "USE_LLM=false",
        ),
        (
            vec!["doctor", "--ollama"],
            vec![("OLLAMA_BASE_URL", credential_url.as_str())],
            false,
            "check OLLAMA_BASE_URL",
        ),
        (
            vec!["doctor", "--ollama"],
            vec![
                ("OLLAMA_BASE_URL", url.as_str()),
                ("AGENT_TOKEN", "dev-change-me"),
            ],
            false,
            "local configuration failure",
        ),
        (
            vec!["doctor", "--ollama"],
            vec![
                ("OLLAMA_BASE_URL", url.as_str()),
                ("OLLAMA_TIMEOUT_MS", "0"),
            ],
            false,
            "OLLAMA_TIMEOUT_MS",
        ),
        (
            vec!["doctor", "--ollama"],
            vec![("OLLAMA_BASE_URL", url.as_str()), ("OLLAMA_MODEL", " ")],
            false,
            "check OLLAMA_BASE_URL",
        ),
    ] {
        let output = fixture.run_args(&args, &env);
        assert_eq!(output.status.success(), succeeds, "{}", text(&output));
        assert!(text(&output).contains(message), "{}", text(&output));
        assert!(!text(&output).contains("credential-secret"));
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
}

#[test]
fn copilot_doctor_is_offline_and_reports_sanitized_local_errors() {
    let fixture = Fixture::new();
    let (listener, url) = loopback();
    listener.set_nonblocking(true).unwrap();
    let cli = fixture.root.join("fake-secret-cli");
    fs::write(
        &cli,
        format!(
            "#!/bin/sh\ntouch '{}'\n",
            fixture.root.join("ran").display()
        ),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let cli = cli.to_str().unwrap();
    let state = fixture.root.join("secret-state");
    let state = state.to_str().unwrap();
    for (settings, succeeds, expected) in [
        (vec![], true, "Copilot chat disabled"),
        (
            vec![("JAINE_COPILOT_CHAT", "secret-invalid")],
            false,
            "use true or false",
        ),
        (
            vec![("JAINE_COPILOT_CHAT", "true")],
            false,
            "existing private directory",
        ),
        (
            vec![
                ("JAINE_COPILOT_CHAT", "true"),
                ("JAINE_COPILOT_STATE", state),
            ],
            false,
            "valid non-empty Copilot model name",
        ),
        (
            vec![
                ("JAINE_COPILOT_CHAT", "true"),
                ("JAINE_COPILOT_STATE", state),
                ("JAINE_COPILOT_MODEL", "secret-model"),
                ("JAINE_COPILOT_TOKEN", ""),
            ],
            false,
            "omit the server token",
        ),
        (
            vec![
                ("JAINE_COPILOT_CHAT", "true"),
                ("JAINE_COPILOT_STATE", state),
                ("JAINE_COPILOT_MODEL", "secret-model"),
                ("JAINE_COPILOT_TOKEN", "secret-token"),
                ("JAINE_COPILOT_CLI", cli),
            ],
            false,
            "trusted, verified macOS ARM64 Copilot CLI",
        ),
    ] {
        let mut env = settings;
        env.push(("OLLAMA_BASE_URL", &url));
        env.push(("MODELM8_URL", &url));
        let output = fixture.run(&env);
        let output_text = text(&output);
        assert_eq!(output.status.success(), succeeds, "{output_text}");
        assert!(output_text.contains(expected), "{output_text}");
        for secret in [
            "secret-invalid",
            "secret-state",
            "secret-model",
            "secret-token",
            "fake-secret-cli",
        ] {
            assert!(!output_text.contains(secret), "{output_text}");
        }
        assert!(!fixture.root.join("ran").exists());
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
    let output = fixture.run_args(
        &["doctor", "--ollama"],
        &[
            ("OLLAMA_BASE_URL", &url),
            ("JAINE_COPILOT_CHAT", "secret-invalid"),
        ],
    );
    assert!(!output.status.success());
    assert!(text(&output).contains("use true or false"));
    assert!(!text(&output).contains("secret-invalid"));
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn ollama_redirect_is_not_followed() {
    let fixture = Fixture::new();
    let (target, target_url) = loopback();
    target.set_nonblocking(true).unwrap();
    let (listener, url) = loopback();
    let response =
        format!("HTTP/1.1 302 Found\r\nLocation: {target_url}/secret\r\nContent-Length: 0\r\n\r\n");
    let server = serve_once(listener, response, Duration::ZERO);
    let output = fixture.run_args(&["doctor", "--ollama"], &[("OLLAMA_BASE_URL", &url)]);
    server.join().unwrap();
    assert!(!output.status.success());
    assert!(!text(&output).contains("secret"));
    assert_eq!(
        target.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[cfg(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(target_os = "linux", target_arch = "x86_64")
))]
#[test]
fn ollama_opt_in_does_not_run_or_contact_modelm8_or_2c8() {
    let fixture = Fixture::new();
    fixture.bundle();
    let (backend, backend_url) = loopback();
    backend.set_nonblocking(true).unwrap();
    let (listener, url) = loopback();
    let body = r#"{"models":[{"name":"synthetic:tag"}]}"#;
    let server = serve_once(
        listener,
        format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ),
        Duration::ZERO,
    );
    let output = fixture.run_args(
        &["doctor", "--ollama"],
        &[
            ("MODELM8_TRANSPORT", "bundled"),
            ("TWO_C8_BASE_URL", &backend_url),
            ("TWO_C8_API_KEY", "backend-secret"),
            ("OLLAMA_BASE_URL", &url),
            ("OLLAMA_MODEL", "synthetic:tag"),
        ],
    );
    server.join().unwrap();
    assert!(output.status.success(), "{}", text(&output));
    assert!(!fixture.root.join("ran").exists());
    assert_eq!(
        backend.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert!(!text(&output).contains("backend-secret"));
    assert!(text(&output).contains("timeout 5000 ms"));
}

#[test]
fn http_configuration_uses_precedence_without_leaking_values() {
    let fixture = Fixture::new();
    fs::write(
        fixture.root.join("work/.env"),
        "PORT=not-a-number\nAGENT_TOKEN=dotenv-secret\n",
    )
    .unwrap();
    fs::write(fixture.root.join("bin/.env"), "PORT=1234\n").unwrap();
    let invalid = fixture.run(&[]);
    assert!(!invalid.status.success());
    assert!(text(&invalid).contains("invalid or missing agent setting"));
    assert!(!text(&invalid).contains("dotenv-secret"));

    let valid = fixture.run(&[("PORT", "8787"), ("USE_LLM", "false")]);
    assert!(valid.status.success(), "{}", text(&valid));
    assert!(!text(&valid).contains("test-token"));

    let unsafe_url = fixture.run(&[
        ("PORT", "8787"),
        ("MODELM8_URL", "https://user:url-secret@example.test/mcp"),
    ]);
    assert!(!unsafe_url.status.success());
    assert!(text(&unsafe_url).contains("MODELM8_URL"));
    assert!(!text(&unsafe_url).contains("url-secret"));
}

#[test]
fn invalid_dotenv_and_default_token_are_safe_failures() {
    let fixture = Fixture::new();
    fs::write(fixture.root.join("work/.env"), "bad secret-value !\n").unwrap();
    let invalid = fixture.run(&[]);
    assert!(!invalid.status.success());
    assert!(text(&invalid).contains("selected .env is unreadable or invalid"));
    assert!(!text(&invalid).contains("secret-value"));
    fs::remove_file(fixture.root.join("work/.env")).unwrap();
    let default = fixture.run(&[("AGENT_TOKEN", "dev-change-me")]);
    assert!(!default.status.success());
    assert!(text(&default).contains("development default"));
}

#[test]
fn persistent_session_flag_is_validated_without_touching_user_data() {
    let fixture = Fixture::new();
    let home = fixture.root.join("home");
    fs::create_dir(&home).unwrap();
    fs::write(home.join("sentinel"), "unchanged").unwrap();

    let unset = fixture.run(&[]);
    assert!(unset.status.success(), "{}", text(&unset));
    assert!(text(&unset).contains("persistent sessions disabled"));

    for (value, enabled) in [("false", false), ("true", true)] {
        let output = fixture.run(&[("JAINE_PERSIST_SESSIONS", value)]);
        assert!(output.status.success(), "{}", text(&output));
        assert_eq!(
            text(&output).contains("storage opening and permissions were not verified"),
            enabled
        );
    }

    for value in ["", "TRUE", " true ", "synthetic-invalid-secret"] {
        let output = fixture.run(&[("JAINE_PERSIST_SESSIONS", value)]);
        assert_eq!(output.status.code(), Some(1));
        assert!(text(&output).contains("invalid JAINE_PERSIST_SESSIONS"));
        if value == "synthetic-invalid-secret" {
            assert!(!text(&output).contains(value));
        }
    }

    fs::write(
        fixture.root.join("work/.env"),
        "JAINE_PERSIST_SESSIONS=synthetic-dotenv-secret\n",
    )
    .unwrap();
    let invalid = fixture.run(&[]);
    assert_eq!(invalid.status.code(), Some(1));
    assert!(!text(&invalid).contains("synthetic-dotenv-secret"));
    let overridden = fixture.run(&[("JAINE_PERSIST_SESSIONS", "false")]);
    assert!(overridden.status.success(), "{}", text(&overridden));
    fs::write(
        fixture.root.join("work/.env"),
        "JAINE_PERSIST_SESSIONS=true\n",
    )
    .unwrap();
    let enabled_from_file = fixture.run(&[]);
    assert!(
        enabled_from_file.status.success(),
        "{}",
        text(&enabled_from_file)
    );
    assert!(text(&enabled_from_file).contains("storage opening and permissions were not verified"));
    let invalid_override = fixture.run(&[("JAINE_PERSIST_SESSIONS", "synthetic-override-secret")]);
    assert_eq!(invalid_override.status.code(), Some(1));
    assert!(!text(&invalid_override).contains("synthetic-override-secret"));
    assert_eq!(
        fs::read_to_string(home.join("sentinel")).unwrap(),
        "unchanged"
    );
    assert_eq!(fs::read_dir(&home).unwrap().count(), 1);

    #[cfg(unix)]
    {
        #[cfg(target_os = "macos")]
        let sessions = home.join("Library/Application Support/JAIne/Data/sessions");
        #[cfg(not(target_os = "macos"))]
        let sessions = home.join(".local/share/jaine/sessions");
        fs::create_dir_all(&sessions).unwrap();
        let data = sessions.join("sessions.json");
        fs::write(&data, "synthetic session data").unwrap();
        let modified = fs::metadata(&data).unwrap().modified().unwrap();
        let output = fixture.run(&[("JAINE_PERSIST_SESSIONS", "true")]);
        assert!(output.status.success(), "{}", text(&output));
        assert_eq!(fs::read_to_string(&data).unwrap(), "synthetic session data");
        assert_eq!(fs::metadata(&data).unwrap().modified().unwrap(), modified);
        assert_eq!(fs::read_dir(&sessions).unwrap().count(), 1);
    }
}

#[cfg(unix)]
#[test]
fn non_unicode_persistent_session_flag_is_rejected_without_printing_it() {
    use std::os::unix::ffi::OsStringExt;

    let fixture = Fixture::new();
    let output = Command::new(&fixture.agent)
        .arg("doctor")
        .current_dir(fixture.root.join("work"))
        .env_clear()
        .env("HOME", fixture.root.join("home"))
        .env("AGENT_TOKEN", "test-token")
        .env(
            "JAINE_PERSIST_SESSIONS",
            std::ffi::OsString::from_vec(b"invalid-secret-\xff".to_vec()),
        )
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(text(&output).contains("invalid JAINE_PERSIST_SESSIONS"));
    assert!(!text(&output).contains("invalid-secret"));
    assert!(!fixture.root.join("home").exists());
}

#[test]
fn cli_rejects_doctor_arguments_without_starting_the_server() {
    let fixture = Fixture::new();
    let output = Command::new(&fixture.agent)
        .args(["doctor", "unexpected"])
        .env_clear()
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(text(&output).contains("Usage: jaine-agent [setup|doctor [--ollama]]"));
}

#[cfg(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(target_os = "linux", target_arch = "x86_64")
))]
#[test]
fn bundled_checks_are_offline_and_validate_layout_and_secrets() {
    let fixture = Fixture::new();
    fixture.bundle();
    let env = [
        ("MODELM8_TRANSPORT", "bundled"),
        ("TWO_C8_BASE_URL", "https://example.test/backend"),
        ("TWO_C8_API_KEY", "backend-secret"),
    ];
    let valid = fixture.run(&env);
    assert!(valid.status.success(), "{}", text(&valid));
    assert!(!text(&valid).contains("backend-secret"));
    assert!(!fixture.root.join("ran").exists());
    let manifest_path = fixture.root.join("modelm8/manifest.json");
    let original = fs::read_to_string(&manifest_path).unwrap();
    let other_target = if cfg!(target_os = "linux") {
        "macos-arm64"
    } else {
        "linux-x64"
    };
    let mut manifest: serde_json::Value = serde_json::from_str(&original).unwrap();
    manifest["target"] = other_target.into();
    fs::write(&manifest_path, manifest.to_string()).unwrap();
    let wrong_platform = fixture.run(&env);
    assert!(!wrong_platform.status.success());
    assert!(text(&wrong_platform).contains("manifest missing, invalid or incompatible"));
    manifest = serde_json::from_str(&original).unwrap();
    manifest["compatibility"]["jaine"] = "=9.0.0".into();
    fs::write(&manifest_path, manifest.to_string()).unwrap();
    let wrong_version = fixture.run(&env);
    assert!(!wrong_version.status.success());
    assert!(text(&wrong_version).contains("manifest missing, invalid or incompatible"));
    fs::write(&manifest_path, original).unwrap();
    fs::remove_file(fixture.root.join("modelm8/runtime/node")).unwrap();
    let missing = fixture.run(&env);
    assert!(!missing.status.success());
    assert!(text(&missing).contains("Node runtime is missing"));
    fs::write(
        fixture.root.join("modelm8/manifest.json"),
        "manifest-secret",
    )
    .unwrap();
    let invalid = fixture.run(&env);
    assert!(!invalid.status.success());
    assert!(text(&invalid).contains("manifest missing, invalid or incompatible"));
    assert!(!text(&invalid).contains("manifest-secret"));
    let launcher = fixture.root.join("modelm8/bin/modelm8");
    let alias = fixture.root.join("alias");
    std::os::unix::fs::symlink(launcher, &alias).unwrap();
    let aliased = fixture.run(&[
        ("MODELM8_TRANSPORT", "stdio"),
        ("MODELM8_COMMAND", alias.to_str().unwrap()),
        ("TWO_C8_BASE_URL", "https://example.test/backend"),
        ("TWO_C8_API_KEY", "backend-secret"),
    ]);
    assert!(!aliased.status.success());
    assert!(text(&aliased).contains("manifest missing, invalid or incompatible"));
    let no_key = fixture.run(&[("MODELM8_TRANSPORT", "bundled")]);
    assert!(!no_key.status.success());
    assert!(text(&no_key).contains("TWO_C8_API_KEY"));
}

#[cfg(unix)]
#[test]
fn external_stdio_is_not_executed_and_file_permissions_warn() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let launcher = fixture.root.join("launcher");
    let marker = fixture.root.join("ran");
    fs::write(
        &launcher,
        format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
    )
    .unwrap();
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).unwrap();
    let dotenv = fixture.root.join("work/.env");
    fs::write(&dotenv, "USE_LLM=false\n").unwrap();
    fs::set_permissions(&dotenv, fs::Permissions::from_mode(0o644)).unwrap();
    let output = fixture.run(&[
        ("MODELM8_TRANSPORT", "stdio"),
        ("MODELM8_COMMAND", launcher.to_str().unwrap()),
    ]);
    assert!(output.status.success(), "{}", text(&output));
    assert!(text(&output).contains("accessible to group or others"));
    assert!(text(&output).contains("external launcher configuration"));
    assert!(!marker.exists());
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(
        !fixture
            .run(&[
                ("MODELM8_TRANSPORT", "stdio"),
                ("MODELM8_COMMAND", launcher.to_str().unwrap()),
            ])
            .status
            .success()
    );
}
