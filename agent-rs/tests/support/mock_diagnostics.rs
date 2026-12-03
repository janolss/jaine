//! Mock modelM8 for `doctor --modelm8` (newline-delimited JSON-RPC over stdio).
//!
//! It refuses to run (exit 1) unless the diagnostic environment is exactly the placeholder one:
//! no `AGENT_TOKEN`, the placeholder key and base URL, and writes and deletes switched off. It
//! writes a secret to stderr, which the doctor must never show. Control files live next to the
//! running executable:
//!
//! - `methods`: one line appended per `initialize`, `resources/read` and `tools/call`.
//! - `legacy`: answer `resources/read` with an error.
//! - `oversized`: answer `resources/read` with a response larger than the doctor accepts.
//! - `declaration.json`: the result of `resources/read` (`{"contents":[...]}`).
use std::{
    env,
    fs::OpenOptions,
    io::{BufRead, Write},
    path::Path,
    process::exit,
};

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

fn record(dir: &Path, method: &str) {
    if let Ok(mut file) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("methods"))
    {
        let _ = writeln!(file, "{method}");
    }
}

fn main() {
    let expected = [
        ("TWO_C8_API_KEY", "jaine-doctor-placeholder"),
        ("TWO_C8_BASE_URL", "http://127.0.0.1:1"),
        ("TWO_C8_ALLOW_WRITES", "false"),
        ("TWO_C8_ALLOW_DELETES", "false"),
    ];
    if env::var_os("AGENT_TOKEN").is_some()
        || expected
            .iter()
            .any(|(name, value)| env::var(name).as_deref() != Ok(*value))
    {
        exit(1);
    }
    eprintln!("synthetic-stderr-secret");
    let dir = env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    let content = std::fs::read_to_string(dir.join("declaration.json")).unwrap_or_default();
    let stdin = std::io::stdin();
    let mut line = String::new();
    loop {
        line.clear();
        match stdin.lock().read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let id = request_id(&line);
        let stdout = std::io::stdout();
        let mut out = stdout.lock();
        if line.contains("\"initialize\"") {
            record(&dir, "initialize");
            let _ = writeln!(
                out,
                "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{{\"protocolVersion\":\"2025-11-25\",\"capabilities\":{{\"resources\":{{}}}},\"serverInfo\":{{\"name\":\"modelM8\",\"version\":\"2.0.2\"}}}}}}"
            );
        } else if line.contains("\"resources/read\"") {
            record(&dir, "resources/read");
            if dir.join("legacy").exists() {
                let _ = writeln!(
                    out,
                    "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"error\":{{\"code\":-32002,\"message\":\"synthetic-error-secret\"}}}}"
                );
            } else if dir.join("oversized").exists() {
                let _ = writeln!(
                    out,
                    "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{content},\"padding\":\"{}\"}}",
                    "x".repeat(70_000)
                );
            } else {
                let _ = writeln!(
                    out,
                    "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{content}}}"
                );
            }
        } else if line.contains("\"tools/call\"") {
            record(&dir, "tools/call");
        }
        let _ = out.flush();
    }
}
