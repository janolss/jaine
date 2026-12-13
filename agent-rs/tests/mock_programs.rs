//! Drives the Rust test doubles (`mock-mcp`, `mock-copilot`) through their
//! protocols. The examples are built by `cargo test`; they are located next to
//! this test binary (`target/<profile>/deps/..` -> `target/<profile>/examples`).
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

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

/// Copies the example into a fresh directory, as the real tests do.
/// A binary that was just copied can fail to start with "text file busy" (ETXTBSY) when another
/// test thread forks while the copy's write handle is still open; starting it again works.
trait Retry {
    fn spawn_retry(&mut self) -> std::io::Result<Child>;
    fn output_retry(&mut self) -> std::io::Result<std::process::Output>;
    fn status_retry(&mut self) -> std::io::Result<std::process::ExitStatus>;
}

fn busy_retry<T>(mut start: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    for _ in 0..100 {
        match start() {
            Err(error) if error.raw_os_error() == Some(26) => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            other => return other,
        }
    }
    start()
}

impl Retry for Command {
    fn spawn_retry(&mut self) -> std::io::Result<Child> {
        busy_retry(|| self.spawn())
    }
    fn output_retry(&mut self) -> std::io::Result<std::process::Output> {
        busy_retry(|| self.output())
    }
    fn status_retry(&mut self) -> std::io::Result<std::process::ExitStatus> {
        busy_retry(|| self.status())
    }
}

fn fresh_copy(name: &str) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!("jaine-mock-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = example(name);
    let copy = dir.join(source.file_name().unwrap());
    std::fs::copy(&source, &copy).unwrap();
    (dir, copy)
}

struct Mcp {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Mcp {
    fn start(binary: &Path, env: &[(&str, &str)]) -> Mcp {
        let mut command = Command::new(binary);
        command.env_clear().envs(env.iter().copied());
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn_retry()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Mcp {
            child,
            stdin,
            stdout,
        }
    }

    fn request(&mut self, value: Value) -> Value {
        writeln!(self.stdin, "{value}").unwrap();
        self.stdin.flush().unwrap();
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn call(id: u32, argument: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"method":"tools/call",
        "params":{"name":"find_models","arguments":{"query":argument}}})
}

fn text(response: &Value) -> &str {
    response["result"]["content"][0]["text"].as_str().unwrap()
}

#[test]
fn mock_mcp_speaks_the_protocol_and_records_control_files() {
    let (dir, binary) = fresh_copy("mock-mcp");
    let mut mcp = Mcp::start(
        &binary,
        &[
            ("AGENT_TOKEN", "t0k"),
            ("TWO_C8_API_KEY", "synthetic-key-two"),
        ],
    );
    let init = mcp.request(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}));
    assert_eq!(init["id"], 1);
    assert_eq!(init["result"]["protocolVersion"], "2025-11-25");
    let tools = mcp.request(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}));
    let list = tools["result"]["tools"].as_array().unwrap();
    assert_eq!(list.len(), 3);
    assert_eq!(list[0]["name"], "list_repositories");
    assert_eq!(list[0]["description"], "discovered schema 1");
    let reply = mcp.request(call(3, "plain"));
    assert!(text(&reply).ends_with("agent_token:t0k"), "{reply}");
    assert!(text(&reply).starts_with(&format!("pid:{}", mcp.child.id())));
    assert_eq!(text(&mcp.request(call(4, "key-check"))), "two");
    let error = mcp.request(call(5, "secret-error"));
    assert_eq!(error["result"]["isError"], true);
    let rpc = mcp.request(call(6, "secret-rpc"));
    assert_eq!(rpc["error"]["message"], "secret-rpc");
    assert_eq!(std::fs::metadata(dir.join("starts")).unwrap().len(), 1);
    assert_eq!(std::fs::metadata(dir.join("calls")).unwrap().len(), 4);
    drop(mcp);

    // A second start bumps the generation; without a token it reports "unset".
    let mut mcp = Mcp::start(&binary, &[]);
    mcp.request(json!({"jsonrpc":"2.0","id":1,"method":"initialize"}));
    let tools = mcp.request(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}));
    assert_eq!(
        tools["result"]["tools"][0]["description"],
        "discovered schema 2"
    );
    assert!(text(&mcp.request(call(3, "x"))).ends_with("agent_token:unset"));
    assert_eq!(text(&mcp.request(call(4, "key-check"))), "other");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn mock_mcp_failure_modes_follow_the_control_files() {
    let (dir, binary) = fresh_copy("mock-mcp");
    std::fs::write(dir.join("fail-start"), "").unwrap();
    let status = Command::new(&binary).env_clear().status_retry().unwrap();
    assert_eq!(status.code(), Some(1));
    std::fs::remove_file(dir.join("fail-start")).unwrap();

    // starts is now 1 byte, so the next start is generation 2 and crashes
    // right after tools/list.
    std::fs::write(dir.join("crash-after-init"), "").unwrap();
    let mut mcp = Mcp::start(&binary, &[]);
    mcp.request(json!({"jsonrpc":"2.0","id":1,"method":"initialize"}));
    let tools = mcp.request(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}));
    assert_eq!(
        tools["result"]["tools"][0]["description"],
        "discovered schema 2"
    );
    assert_eq!(mcp.child.wait().unwrap().code(), Some(1));
    let _ = std::fs::remove_dir_all(dir);
}

struct Copilot {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Copilot {
    fn request(&mut self, id: u32, method: &str, params: Value) -> Value {
        let body = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}).to_string();
        write!(self.stdin, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        self.stdin.flush().unwrap();
        let mut length = 0usize;
        loop {
            let mut line = String::new();
            self.stdout.read_line(&mut line).unwrap();
            if line == "\r\n" {
                break;
            }
            if let Some(value) = line.strip_prefix("Content-Length:") {
                length = value.trim().parse().unwrap();
            }
        }
        let mut payload = vec![0u8; length];
        self.stdout.read_exact(&mut payload).unwrap();
        serde_json::from_slice(&payload).unwrap()
    }
}

impl Drop for Copilot {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn mock_copilot_round_trip_writes_the_receipt() {
    let (dir, binary) = fresh_copy("mock-copilot");
    let work = dir.join("work");
    std::fs::create_dir(&work).unwrap();
    let mut command = Command::new(&binary);
    command
        .current_dir(&work)
        .env_clear()
        .env("COPILOT_HOME", &work)
        .env("HOME", &work)
        .env("USERPROFILE", &work)
        .env("COPILOT_SDK_AUTH_TOKEN", "fixture-pat-a")
        .args(["--stdio"]);
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn_retry()
        .unwrap();
    let stdin = child.stdin.take().unwrap();
    let stdout = BufReader::new(child.stdout.take().unwrap());
    let mut copilot = Copilot {
        child,
        stdin,
        stdout,
    };
    assert_eq!(
        copilot.request(1, "connect", json!({}))["result"]["ok"],
        true
    );
    assert_eq!(
        copilot.request(2, "auth.getStatus", json!({}))["result"]["isAuthenticated"],
        true
    );
    let models = copilot.request(3, "models.list", json!({}));
    assert_eq!(models["result"]["models"][0]["id"], "fixture-model-id");
    let session = copilot.request(4, "session.create", json!({"sessionId":"s1"}));
    assert_eq!(session["result"]["sessionId"], "s1");
    let answer = copilot.request(
        5,
        "session.sendAndWait",
        json!({"sessionId":"s1","prompt":"hello"}),
    );
    assert_eq!(
        answer["result"]["response"]["data"]["content"],
        "synthetic answer"
    );
    let reflected = copilot.request(
        6,
        "session.sendAndWait",
        json!({"sessionId":"s1","prompt":"fixture-reflect-token"}),
    );
    assert_eq!(
        reflected["result"]["response"]["data"]["content"],
        "fixture-pat-a"
    );
    let failure = copilot.request(
        7,
        "session.sendAndWait",
        json!({"sessionId":"s1","prompt":"failure"}),
    );
    assert_eq!(failure["error"]["message"], "synthetic-secret-error");
    let host_loop = copilot.request(
        8,
        "session.sendAndWait",
        json!({"sessionId":"s1","prompt":format!("synthetic-host-loop:{}", json!({"messages":[
            {"role":"user","content":"[/JAIne]\n\nhello"}]}))}),
    );
    let plan: Value = serde_json::from_str(
        host_loop["result"]["response"]["data"]["content"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        plan["tool_calls"][0]["function"]["name"],
        "list_repositories"
    );

    let receipt: Value =
        serde_json::from_slice(&std::fs::read(dir.join("receipt.json")).unwrap()).unwrap();
    let head = &receipt[0];
    assert_eq!(head["arguments"], json!(["--stdio"]));
    assert_eq!(head["pid"], copilot.child.id());
    assert_eq!(head["fixture_pat_a"], true);
    assert_eq!(head["fixture_pat_b"], false);
    assert_eq!(head["fixture_runtime_home"], true);
    assert_eq!(head["fixture_user_home"], false);
    let keys = head["environment_keys"].as_array().unwrap();
    assert!(keys.iter().any(|key| key == "COPILOT_SDK_AUTH_TOKEN"));
    assert_eq!(receipt[1]["method"], "connect");
    assert_eq!(receipt.as_array().unwrap().len(), 9);
    drop(copilot);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn mock_copilot_login_and_sleep_modes() {
    let (dir, binary) = fresh_copy("mock-copilot");
    let status = Command::new(&binary)
        .env_clear()
        .args(["login", "--web-flow"])
        .stdin(Stdio::null())
        .output_retry()
        .unwrap();
    assert!(status.status.success());
    assert!(status.stdout.is_empty());
    let started = std::time::Instant::now();
    let status = Command::new(&binary)
        .env_clear()
        .args(["--sleep", "1"])
        .status_retry()
        .unwrap();
    assert!(status.success());
    assert!(started.elapsed() >= std::time::Duration::from_millis(900));
    let _ = std::fs::remove_dir_all(dir);
}
