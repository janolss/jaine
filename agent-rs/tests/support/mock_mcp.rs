//! Mock modelM8 MCP STDIO server (newline-delimited JSON-RPC).
//!
//! A faithful port of the former `/bin/sh` mock in `src/mcp.rs`. Control files
//! live next to the running executable (tests copy this binary into a fresh
//! directory and start the copy with a cleared environment):
//!
//! - `starts`: one byte appended per start; the generation is its size.
//! - `calls`: one byte appended per `tools/call`.
//! - `secret-stderr`: write a marker line to stderr at start.
//! - `fail-start`: exit 1 at once.
//! - `hang-start`: write `pid`, hold an exclusive lock on `alive` (the OS releases it when this
//!   process ends, so a test can tell that it is gone without OS-specific calls), then sleep.
//! - `crash-after-init`: exit 1 after `tools/list` when generation > 1.
//! - `write-lock`: offer the write-lock tools and a write instead; the lock is the file `locked`,
//!   holding the repository id.
use std::{
    fs::{self, OpenOptions},
    io::{BufRead, Write},
    path::Path,
    process::exit,
    thread::sleep,
    time::Duration,
};

fn append_byte(path: &Path) {
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(b"x");
    }
}

/// Mirrors the sh `sed` expression: the digits after the last `"id":`.
fn request_id(line: &str) -> String {
    let mut search_end = line.len();
    while let Some(at) = line[..search_end].rfind("\"id\":") {
        let digits: String = line[at + 5..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        if !digits.is_empty() {
            return digits;
        }
        search_end = at;
    }
    String::new()
}

fn default_reply(id: &str) -> String {
    let token = std::env::var("AGENT_TOKEN").unwrap_or_else(|_| "unset".to_string());
    format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{{\"content\":[{{\"type\":\"text\",\"text\":\"pid:{} agent_token:{token}\"}}]}}}}",
        std::process::id()
    )
}

fn send(reply: &str) {
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let _ = writeln!(out, "{reply}");
    let _ = out.flush();
}

fn main() {
    let dir = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    append_byte(&dir.join("starts"));
    if dir.join("secret-stderr").exists() {
        eprintln!("synthetic-server-stderr-secret");
    }
    if dir.join("fail-start").exists() {
        exit(1);
    }
    if dir.join("hang-start").exists() {
        let temporary_pid = dir.join("pid.tmp");
        if fs::write(&temporary_pid, std::process::id().to_string()).is_ok() {
            let _ = fs::rename(temporary_pid, dir.join("pid"));
        }
        let alive = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(dir.join("alive"))
            .ok();
        if let Some(alive) = &alive {
            let _ = alive.lock();
        }
        sleep(Duration::from_secs(30));
        exit(0);
    }
    let generation = fs::metadata(dir.join("starts"))
        .map(|meta| meta.len())
        .unwrap_or(0);
    let stdin = std::io::stdin();
    let mut line = String::new();
    loop {
        line.clear();
        match stdin.lock().read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let line = line.trim_end_matches(['\n', '\r']);
        let id = request_id(line);
        if line.contains("\"initialize\"") {
            send(&format!(
                "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{{\"protocolVersion\":\"2025-11-25\",\"capabilities\":{{\"tools\":{{}}}},\"serverInfo\":{{\"name\":\"mock\",\"version\":\"1\"}}}}}}"
            ));
        } else if line.contains("\"tools/list\"") && dir.join("write-lock").exists() {
            let tools: Vec<String> = [
                "list_repositories",
                "get_write_scope",
                "lock_write_repository",
                "create_process_model",
            ]
            .iter()
            .map(|name| format!("{{\"name\":\"{name}\",\"inputSchema\":{{\"type\":\"object\"}}}}"))
            .collect();
            send(&format!(
                "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{{\"tools\":[{}]}}}}",
                tools.join(",")
            ));
        } else if line.contains("\"tools/call\"") && dir.join("write-lock").exists() {
            if line.contains("\"lock_write_repository\"") {
                let repository = line
                    .split("\"repositoryId\":\"")
                    .nth(1)
                    .and_then(|rest| rest.split('"').next());
                let _ = fs::write(dir.join("locked"), repository.unwrap_or_default());
            }
            let text = if line.contains("\"get_write_scope\"") {
                match fs::read_to_string(dir.join("locked")) {
                    Ok(id) => format!("{{\\\"locked\\\":true,\\\"repositoryId\\\":\\\"{id}\\\"}}"),
                    Err(_) => "{\\\"locked\\\":false}".to_string(),
                }
            } else {
                "{}".to_string()
            };
            send(&format!(
                "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{{\"content\":[{{\"type\":\"text\",\"text\":\"{text}\"}}]}}}}"
            ));
        } else if line.contains("\"tools/list\"") {
            send(&format!(
                "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{{\"tools\":[{{\"name\":\"list_repositories\",\"description\":\"discovered schema {generation}\",\"inputSchema\":{{\"type\":\"object\",\"properties\":{{\"query\":{{\"type\":\"string\"}}}}}}}},{{\"name\":\"find_models\",\"inputSchema\":{{\"type\":\"object\"}}}},{{\"name\":\"delete_model\",\"inputSchema\":{{\"type\":\"object\"}}}}]}}}}"
            ));
            if generation > 1 && dir.join("crash-after-init").exists() {
                exit(1);
            }
        } else if line.contains("\"tools/call\"") {
            append_byte(&dir.join("calls"));
            if line.contains("\"exit\"") {
                exit(1);
            }
            let reply = if line.contains("\"delay\"") {
                sleep(Duration::from_secs(1));
                default_reply(&id)
            } else if line.contains("\"key-check\"") {
                let marker = match std::env::var("TWO_C8_API_KEY").as_deref() {
                    Ok("synthetic-key-one") => "one",
                    Ok("synthetic-key-two") => "two",
                    _ => "other",
                };
                format!(
                    "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{{\"content\":[{{\"type\":\"text\",\"text\":\"{marker}\"}}]}}}}"
                )
            } else if line.contains("\"secret-error\"") {
                format!(
                    "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{{\"isError\":true,\"content\":[{{\"type\":\"text\",\"text\":\"2c8 API GET /secret-stdio failed with 403: secret-stdio\"}}],\"structuredContent\":{{\"secret\":\"secret-stdio\"}}}}}}"
                )
            } else if line.contains("\"secret-rpc\"") {
                format!(
                    "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"error\":{{\"code\":-32603,\"message\":\"secret-rpc\"}}}}"
                )
            } else {
                default_reply(&id)
            };
            send(&reply);
        }
    }
}
