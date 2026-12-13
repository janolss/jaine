use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

/// A test double built by `cargo test` (see `tests/support`), next to `target/<profile>/deps`.
/// `env_clear()` also removes `SystemRoot`, without which Windows programs cannot even open a
/// network socket (WSAEPROVIDERFAILEDINIT); keep it and nothing else.
fn system_env() -> Vec<(&'static str, String)> {
    ["SystemRoot"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok().map(|value| (name, value)))
        .collect()
}

fn example(name: &str) -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    for ancestor in exe.ancestors() {
        let mut path = ancestor.join("examples").join(name);
        if cfg!(windows) {
            path.set_extension("exe");
        }
        if path.is_file() {
            return path;
        }
    }
    panic!("missing example {name} near {}", exe.display());
}

/// A copy of the example at `path`; the doubles keep their control files next to themselves.
fn install(name: &str, path: &std::path::Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::copy(example(name), path).unwrap();
}

#[cfg(unix)]
fn make_world_readable(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o644)).unwrap();
}

#[cfg(not(unix))]
fn make_world_readable(path: &std::path::Path) {
    let status = Command::new("icacls")
        .arg(path)
        .args(["/grant", "*S-1-1-0:(R)"])
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
}

fn symlink(target: &std::path::Path, link: &std::path::Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(not(unix))]
    std::os::windows::fs::symlink_file(target, link).unwrap();
}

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

    /// The launcher of the bundled modelM8.
    fn launcher(&self) -> PathBuf {
        self.root.join("modelm8/bin").join(if cfg!(windows) {
            "modelm8.cmd"
        } else {
            "modelm8"
        })
    }

    /// Exists once the bundled modelM8 has been started (see `bundle`).
    fn ran(&self) -> PathBuf {
        self.root
            .join("modelm8")
            .join(if cfg!(windows) { "runtime" } else { "bin" })
            .join("starts")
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
            .envs(system_env())
            .env("HOME", self.root.join("home"))
            .env("USERPROFILE", self.root.join("home"))
            .env("AGENT_TOKEN", "test-token");
        // Windows sockets and process start need the system directory.
        if let Some(system_root) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", system_root);
        }
        for (key, value) in env {
            command.env(key, value);
        }
        command.output().unwrap()
    }

    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64")
    ))]
    fn bundle(&self) {
        let root = self.root.join("modelm8");
        fs::create_dir_all(root.join("bin")).unwrap();
        fs::create_dir_all(root.join("runtime")).unwrap();
        // Whatever starts the modelM8 of the bundle is a mock that records its start (see `ran`):
        // the launcher on Unix, the Node.js runtime on Windows, which runs it directly.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            install("mock-mcp", &self.launcher());
            let node = root.join("runtime/node");
            fs::write(&node, "not a runtime").unwrap();
            fs::set_permissions(&node, fs::Permissions::from_mode(0o755)).unwrap();
        }
        #[cfg(windows)]
        {
            fs::write(self.launcher(), "@echo off\r\n").unwrap();
            install("mock-mcp", &root.join("runtime/node.exe"));
            fs::create_dir_all(root.join("app/dist")).unwrap();
            fs::write(root.join("app/dist/index.js"), "").unwrap();
        }
        fs::write(
            root.join("manifest.json"),
            format!(
                r#"{{"name":"modelM8","target":"{}","mcp":{{"transports":["stdio"]}},"compatibility":{{"jaine":"={}","jaineRevision":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}}}}"#,
                if cfg!(target_os = "linux") {
                    "linux-x64"
                } else if cfg!(windows) {
                    "windows-x64"
                } else {
                    "macos-arm64"
                },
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
    all(target_os = "windows", target_arch = "x86_64"),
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
    assert!(!fixture.ran().exists());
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
    assert!(!fixture.ran().exists());
}

#[cfg(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(target_os = "windows", target_arch = "x86_64"),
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
            .envs(system_env())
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
    assert!(!fixture.ran().exists());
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
        while !fixture.ran().exists() {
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
            .envs(system_env())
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
        // Room for the first start of a freshly copied program, which the OS may scan.
        let deadline = Instant::now() + Duration::from_secs(10);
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
    // Never to be run; the mock leaves `receipt.json` next to the working directory if it is.
    install("mock-copilot", &cli);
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
        assert!(!fixture.root.join("receipt.json").exists());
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
    all(target_os = "windows", target_arch = "x86_64"),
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
    assert!(!fixture.ran().exists());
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

    // The data directory differs per OS (`paths` tests its Windows form), so the rest of this
    // test names the Unix ones.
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

// Environment values that are not text exist only on Unix.
#[cfg(unix)]
#[test]
fn non_unicode_persistent_session_flag_is_rejected_without_printing_it() {
    use std::os::unix::ffi::OsStringExt;

    let fixture = Fixture::new();
    let output = Command::new(&fixture.agent)
        .arg("doctor")
        .current_dir(fixture.root.join("work"))
        .env_clear()
        .envs(system_env())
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
        .envs(system_env())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(
        text(&output)
            .contains("Usage: jaine-agent [web [--no-browser] [--stop-on-stdin-close]|setup|doctor [--ollama|--modelm8]]")
    );
}

fn synthetic_declaration() -> serde_json::Value {
    serde_json::json!({
        "schemaVersion": 1,
        "server": {"name": "modelM8", "version": "2.0.2"},
        "diagnostics": {
            "offlineDoctor": {"interface": "cli", "default": true},
            "backendCheck": {"interface": "cli", "optIn": true, "method": "GET"},
            "mcpBackendCheck": false
        },
        "backendRedirects": {
            "scope": ["2c8-api-client", "cli-backend-check"],
            "fetchMode": "manual",
            "response": "reject-3xx"
        }
    })
}

#[test]
fn modelm8_stdio_probe_uses_placeholder_environment_and_no_tools() {
    let fixture = Fixture::new();
    let launcher = fixture.root.join("diagnostics").join(format!(
        "diagnostic-launcher{}",
        std::env::consts::EXE_SUFFIX
    ));
    install("mock-diagnostics", &launcher);
    let dir = launcher.parent().unwrap();
    let requests = dir.join("methods");
    let legacy = dir.join("legacy");
    let oversized = dir.join("oversized");
    let content = serde_json::json!({
        "contents": [{
            "uri": "modelm8://diagnostics/capabilities",
            "mimeType": "application/json",
            "text": synthetic_declaration().to_string()
        }]
    });
    fs::write(dir.join("declaration.json"), content.to_string()).unwrap();
    let env = [
        ("MODELM8_TRANSPORT", "stdio"),
        ("MODELM8_COMMAND", launcher.to_str().unwrap()),
        ("TWO_C8_API_KEY", "synthetic-real-key-not-forwarded"),
        ("TWO_C8_BASE_URL", "https://synthetic.invalid"),
        ("USE_LLM", "false"),
    ];
    let offline = fixture.run(&env);
    assert!(offline.status.success(), "{}", text(&offline));
    assert!(!requests.exists());
    let output = fixture.run_args(&["doctor", "--modelm8"], &env);
    assert!(output.status.success(), "{}", text(&output));
    let output_text = text(&output);
    assert!(output_text.contains("reported version 2.0.2"));
    assert!(output_text.contains("not the agent's process"));
    assert!(output_text.contains("not proof of identity"));
    assert!(!output_text.contains("synthetic-stderr-secret"));
    assert!(!output_text.contains("synthetic-real-key-not-forwarded"));
    assert_eq!(
        fs::read_to_string(&requests).unwrap(),
        "initialize\nresources/read\n"
    );
    fs::write(&legacy, "").unwrap();
    let old = fixture.run_args(&["doctor", "--modelm8"], &env);
    assert!(!old.status.success());
    assert!(text(&old).contains("older versions may not support it"));
    assert!(!text(&old).contains("synthetic-error-secret"));
    assert_eq!(
        fs::read_to_string(&requests).unwrap(),
        "initialize\nresources/read\ninitialize\nresources/read\n"
    );
    fs::remove_file(legacy).unwrap();
    fs::write(oversized, "").unwrap();
    let mut limited_env = env.to_vec();
    limited_env.push(("MODELM8_TIMEOUT_MS", "500"));
    let large = fixture.run_args(&["doctor", "--modelm8"], &limited_env);
    assert!(!large.status.success(), "{}", text(&large));
    // The message over the limit is refused: as a failed read, or as a timeout where the
    // transport only stops answering.
    assert!(
        ["request failed", "timed out"]
            .iter()
            .any(|why| text(&large).contains(why)),
        "{}",
        text(&large)
    );
    assert!(!text(&large).contains(&"x".repeat(100)));
    assert_eq!(
        fs::read_to_string(requests).unwrap(),
        "initialize\nresources/read\ninitialize\nresources/read\ninitialize\nresources/read\n"
    );
}

#[tokio::test]
async fn modelm8_http_declaration_handles_legacy_invalid_errors_and_timeout() {
    use std::sync::{Arc, Mutex};

    use axum::{
        Json, Router,
        extract::State,
        http::{HeaderMap, StatusCode, header},
        response::IntoResponse,
        routing::post,
    };
    use serde_json::{Value, json};

    #[derive(Clone)]
    struct Mock {
        mode: &'static str,
        methods: Arc<Mutex<Vec<String>>>,
    }

    async fn handler(
        State(mock): State<Mock>,
        headers: HeaderMap,
        Json(body): Json<Value>,
    ) -> axum::response::Response {
        assert!(headers.get("authorization").is_none());
        assert!(headers.get("x-api-key").is_none());
        let method = body["method"].as_str().unwrap().to_owned();
        mock.methods.lock().unwrap().push(method.clone());
        if method == "notifications/initialized" {
            return StatusCode::ACCEPTED.into_response();
        }
        if method == "initialize" && mock.mode == "session-expired" {
            return (
                [(
                    header::HeaderName::from_static("mcp-session-id"),
                    "synthetic-session",
                )],
                Json(json!({"jsonrpc": "2.0", "id": body["id"], "result": {
                    "protocolVersion": "2025-11-25",
                    "capabilities": {"resources": {}},
                    "serverInfo": {"name": "modelM8", "version": "2.0.2"}
                }})),
            )
                .into_response();
        }
        let result = match method.as_str() {
            "initialize" => json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {"resources": {}},
                "serverInfo": {"name": "modelM8", "version": "2.0.2"}
            }),
            "resources/read" => {
                assert_eq!(body["params"]["uri"], "modelm8://diagnostics/capabilities");
                if mock.mode == "session-expired" {
                    return StatusCode::NOT_FOUND.into_response();
                }
                if mock.mode == "legacy" || mock.mode == "rpc-error" {
                    return Json(json!({
                        "jsonrpc": "2.0", "id": body["id"],
                        "error": {"code": if mock.mode == "legacy" { -32002 } else { -32603 },
                            "message": "synthetic-error-secret"}
                    }))
                    .into_response();
                }
                if mock.mode == "timeout" {
                    tokio::time::sleep(Duration::from_millis(300)).await;
                }
                let mut declaration = synthetic_declaration();
                if mock.mode == "mismatch" {
                    declaration["server"]["version"] = json!("2.0.1");
                }
                let result = json!({"contents": [{
                    "uri": "modelm8://diagnostics/capabilities",
                    "mimeType": "application/json",
                    "text": declaration.to_string()
                }]});
                if matches!(mock.mode, "large-json" | "large-sse" | "small-padding") {
                    let size = if mock.mode == "small-padding" {
                        32_000
                    } else {
                        70_000
                    };
                    let response = json!({"jsonrpc": "2.0", "id": body["id"], "result": result,
                        "padding": "x".repeat(size)})
                    .to_string();
                    if mock.mode == "large-sse" {
                        return (
                            [(header::CONTENT_TYPE, "text/event-stream")],
                            format!("data: {response}\n\n"),
                        )
                            .into_response();
                    }
                    return ([(header::CONTENT_TYPE, "application/json")], response)
                        .into_response();
                }
                result
            }
            _ => panic!("unexpected MCP method: {method}"),
        };
        Json(json!({"jsonrpc": "2.0", "id": body["id"], "result": result})).into_response()
    }

    for (mode, succeeds, expected) in [
        ("valid", true, "reported version 2.0.2"),
        ("legacy", false, "older versions may not support it"),
        ("rpc-error", false, "resource request failed"),
        ("mismatch", false, "invalid or unsupported"),
        ("timeout", false, "timed out"),
        ("small-padding", true, "reported version 2.0.2"),
        ("large-json", false, "resource request failed"),
        ("large-sse", false, ""),
        ("session-expired", false, "resource request failed"),
    ] {
        let fixture = Fixture::new();
        let methods = Arc::new(Mutex::new(Vec::new()));
        let mock = Mock {
            mode,
            methods: methods.clone(),
        };
        let router = Router::new().route("/mcp", post(handler)).with_state(mock);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let output = tokio::process::Command::new(&fixture.agent)
            .args(["doctor", "--modelm8"])
            .current_dir(fixture.root.join("work"))
            .env_clear()
            .envs(system_env())
            .env("HOME", fixture.root.join("home"))
            .env("AGENT_TOKEN", "synthetic-agent-secret")
            .env("USE_LLM", "false")
            .env("MODELM8_URL", &url)
            .env(
                "MODELM8_TIMEOUT_MS",
                if mode == "timeout" {
                    "100"
                } else if mode == "large-sse" {
                    "1000"
                } else {
                    "5000"
                },
            )
            .output()
            .await
            .unwrap();
        task.abort();
        assert_eq!(output.status.success(), succeeds, "{}", text(&output));
        assert!(text(&output).contains(expected), "{}", text(&output));
        if mode == "large-sse" {
            assert!(
                text(&output).contains("resource request failed")
                    || text(&output).contains("timed out"),
                "{}",
                text(&output)
            );
        }
        assert!(text(&output).contains("different instances"));
        assert!(!text(&output).contains("synthetic-error-secret"));
        assert!(!text(&output).contains("synthetic-agent-secret"));
        assert!(!text(&output).contains(&url));
        assert!(!text(&output).contains(&"x".repeat(100)));
        let methods = methods.lock().unwrap();
        assert!(methods.iter().any(|method| method == "initialize"));
        assert!(methods.iter().any(|method| method == "resources/read"));
        assert!(!methods.iter().any(|method| method.starts_with("tools/")));
        if mode == "session-expired" {
            assert_eq!(
                methods
                    .iter()
                    .filter(|method| *method == "initialize")
                    .count(),
                1
            );
            assert_eq!(
                methods
                    .iter()
                    .filter(|method| *method == "resources/read")
                    .count(),
                1
            );
        }
    }
}

#[tokio::test]
async fn modelm8_http_offline_and_redirect_do_not_contact_destination() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use axum::{Router, http::StatusCode, routing::any};

    let fixture = Fixture::new();
    let target_hits = Arc::new(AtomicUsize::new(0));
    let hits = target_hits.clone();
    let target = Router::new().fallback(any(move || {
        let hits = hits.clone();
        async move {
            hits.fetch_add(1, Ordering::SeqCst);
            StatusCode::OK
        }
    }));
    let target_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let location = format!("http://{}/mcp", target_listener.local_addr().unwrap());
    let target_task =
        tokio::spawn(async move { axum::serve(target_listener, target).await.unwrap() });

    let source_hits = Arc::new(AtomicUsize::new(0));
    let hits = source_hits.clone();
    let source = Router::new().fallback(any(move || {
        let hits = hits.clone();
        let location = location.clone();
        async move {
            hits.fetch_add(1, Ordering::SeqCst);
            (StatusCode::TEMPORARY_REDIRECT, [("location", location)])
        }
    }));
    let source_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", source_listener.local_addr().unwrap());
    let source_task =
        tokio::spawn(async move { axum::serve(source_listener, source).await.unwrap() });
    for (args, expected_success) in [(vec!["doctor"], true), (vec!["doctor", "--modelm8"], false)] {
        let output = tokio::process::Command::new(&fixture.agent)
            .args(args)
            .current_dir(fixture.root.join("work"))
            .env_clear()
            .envs(system_env())
            .env("HOME", fixture.root.join("home"))
            .env("AGENT_TOKEN", "test-token")
            .env("USE_LLM", "false")
            .env("MODELM8_URL", &url)
            .env("MODELM8_TIMEOUT_MS", "5000")
            .output()
            .await
            .unwrap();
        assert_eq!(
            output.status.success(),
            expected_success,
            "{}",
            text(&output)
        );
        if expected_success {
            assert_eq!(source_hits.load(Ordering::SeqCst), 0);
        } else {
            assert!(text(&output).contains("initialization failed"));
        }
        assert_eq!(target_hits.load(Ordering::SeqCst), 0);
    }
    assert!(source_hits.load(Ordering::SeqCst) > 0);
    source_task.abort();
    target_task.abort();
}

#[test]
fn modelm8_stdio_timeout_reaps_the_diagnostic_process() {
    let fixture = Fixture::new();
    let launcher = fixture
        .root
        .join("slow")
        .join(format!("slow-launcher{}", std::env::consts::EXE_SUFFIX));
    install("mock-mcp", &launcher);
    let dir = launcher.parent().unwrap();
    // The mock sleeps without answering, holding a lock that only its end releases.
    fs::write(dir.join("hang-start"), "").unwrap();
    let output = fixture.run_args(
        &["doctor", "--modelm8"],
        &[
            ("MODELM8_TRANSPORT", "stdio"),
            ("MODELM8_COMMAND", launcher.to_str().unwrap()),
            ("MODELM8_TIMEOUT_MS", "1000"),
            ("USE_LLM", "false"),
        ],
    );
    assert!(!output.status.success());
    assert!(text(&output).contains("timed out"), "{}", text(&output));
    assert!(dir.join("pid").is_file());
    let alive = fs::OpenOptions::new()
        .write(true)
        .open(dir.join("alive"))
        .unwrap();
    assert!(
        alive.try_lock().is_ok(),
        "the diagnostic process still runs"
    );
}

#[cfg(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(target_os = "windows", target_arch = "x86_64"),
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
    assert!(!fixture.ran().exists());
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
    fs::remove_file(fixture.root.join("modelm8/runtime").join(if cfg!(windows) {
        "node.exe"
    } else {
        "node"
    }))
    .unwrap();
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
    {
        let alias = fixture.root.join("alias");
        symlink(&fixture.launcher(), &alias);
        let aliased = fixture.run(&[
            ("MODELM8_TRANSPORT", "stdio"),
            ("MODELM8_COMMAND", alias.to_str().unwrap()),
            ("TWO_C8_BASE_URL", "https://example.test/backend"),
            ("TWO_C8_API_KEY", "backend-secret"),
        ]);
        assert!(!aliased.status.success());
        assert!(text(&aliased).contains("manifest missing, invalid or incompatible"));
    }
    let no_key = fixture.run(&[("MODELM8_TRANSPORT", "bundled")]);
    assert!(!no_key.status.success());
    assert!(text(&no_key).contains("TWO_C8_API_KEY"));
}

#[test]
fn external_stdio_is_not_executed_and_file_permissions_warn() {
    let fixture = Fixture::new();
    let launcher = fixture
        .root
        .join("launcher")
        .join(format!("launcher{}", std::env::consts::EXE_SUFFIX));
    install("mock-mcp", &launcher);
    // The mock records every start in `starts`.
    let marker = launcher.parent().unwrap().join("starts");
    let dotenv = fixture.root.join("work/.env");
    fs::write(&dotenv, "USE_LLM=false\n").unwrap();
    make_world_readable(&dotenv);
    let output = fixture.run(&[
        ("MODELM8_TRANSPORT", "stdio"),
        ("MODELM8_COMMAND", launcher.to_str().unwrap()),
    ]);
    assert!(output.status.success(), "{}", text(&output));
    assert!(text(&output).contains("accessible to group or others"));
    assert!(text(&output).contains("external launcher configuration"));
    assert!(!marker.exists());
    // Only Unix has an executable permission to take away.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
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
}
