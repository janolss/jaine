#[path = "../synthetic_sampling.rs"]
mod synthetic_sampling;

use std::{
    fs,
    io::{self, BufRead, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use synthetic_sampling::{MCP_ID, SERVER, TOOL, TOOL_ID, sampling_request};

const MAX_LINE: u64 = 65_536;

fn send(output: &Mutex<io::Stdout>, value: &Value) -> io::Result<()> {
    let mut output = output.lock().map_err(|_| io::Error::other("stdout lock"))?;
    serde_json::to_writer(&mut *output, value).map_err(io::Error::other)?;
    output.write_all(b"\n")?;
    output.flush()
}

fn write_state(root: &Path, name: &str, value: &Value) -> io::Result<()> {
    let partial = root.join(format!("{name}.partial"));
    fs::write(
        &partial,
        serde_json::to_vec(value).map_err(io::Error::other)?,
    )?;
    fs::rename(partial, root.join(name))
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("missing private directory")?,
    );
    if !root.is_absolute() || !root.is_dir() {
        return Err("invalid private directory".into());
    }
    let output = Arc::new(Mutex::new(io::stdout()));
    let input = io::stdin();
    let mut input = input.lock();
    let mut initialized = false;
    let mut sampling = false;
    let mut tools = false;
    let mut version: Option<String> = None;
    let mut worker = None;

    for _ in 0..128 {
        let mut line = Vec::new();
        let read = (&mut input)
            .take(MAX_LINE + 1)
            .read_until(b'\n', &mut line)?;
        if read == 0 {
            return Ok(());
        }
        if read as u64 > MAX_LINE || !line.ends_with(b"\n") {
            return Err("oversized or incomplete MCP frame".into());
        }
        let message: Value = serde_json::from_slice(&line)?;
        if message["jsonrpc"] != "2.0" {
            return Err("invalid MCP envelope".into());
        }
        match message["method"].as_str() {
            Some("initialize") if version.is_none() => {
                let offered = message["params"]["protocolVersion"].as_str().unwrap_or("");
                if !matches!(
                    offered,
                    "2024-11-05" | "2025-03-26" | "2025-06-18" | "2025-11-25"
                ) {
                    return Err("unsupported MCP protocol version".into());
                }
                sampling = message["params"]["capabilities"]["sampling"].is_object();
                tools =
                    sampling && message["params"]["capabilities"]["sampling"]["tools"].is_object();
                version = Some(offered.to_owned());
                send(
                    &output,
                    &json!({
                        "jsonrpc":"2.0", "id":message["id"],
                        "result":{"protocolVersion":offered,"capabilities":{"tools":{}},
                            "serverInfo":{"name":SERVER,"version":"0.1"}}
                    }),
                )?;
            }
            Some("notifications/initialized") if version.is_some() && !initialized => {
                initialized = true;
                write_state(
                    &root,
                    "handshake.json",
                    &json!({
                        "protocolVersion":version, "sampling":sampling, "samplingTools":tools
                    }),
                )?;
                if tools {
                    let output = output.clone();
                    let root = root.clone();
                    worker = Some(thread::spawn(move || {
                        let deadline = Instant::now() + Duration::from_secs(30);
                        while Instant::now() < deadline {
                            if root.join("go").is_file() {
                                return send(
                                    &output,
                                    &json!({
                                        "jsonrpc":"2.0", "id":MCP_ID,
                                        "method":"sampling/createMessage", "params":sampling_request()
                                    }),
                                );
                            }
                            thread::sleep(Duration::from_millis(25));
                        }
                        Err(io::Error::new(io::ErrorKind::TimedOut, "no test signal"))
                    }));
                }
            }
            Some("tools/list") if initialized => {
                send(
                    &output,
                    &json!({"jsonrpc":"2.0","id":message["id"],"result":{"tools":[]}}),
                )?;
            }
            Some("ping") if initialized => {
                send(
                    &output,
                    &json!({"jsonrpc":"2.0","id":message["id"],"result":{}}),
                )?;
            }
            Some("tools/call") => {
                write_state(&root, "unexpected-tool.json", &json!({"attempted":true}))?;
                send(
                    &output,
                    &json!({"jsonrpc":"2.0","id":message["id"],
                    "error":{"code":-32601,"message":"No tools exist"}}),
                )?;
            }
            Some(_) if !message["id"].is_null() => {
                send(
                    &output,
                    &json!({"jsonrpc":"2.0","id":message["id"],
                    "error":{"code":-32601,"message":"Unsupported fixture method"}}),
                )?;
            }
            Some(_) => {}
            None if message["id"] == MCP_ID => {
                let content = &message["result"]["content"];
                let null = Value::Null;
                let block = if let Some(items) = content.as_array() {
                    if items.len() == 1 { &items[0] } else { &null }
                } else {
                    content
                };
                let valid = message["error"].is_null()
                    && block["type"] == "tool_use"
                    && block["id"] == TOOL_ID
                    && block["name"] == TOOL
                    && block["input"] == json!({"id":"alpha"});
                write_state(&root, "response.json", &json!({"matchingToolResult":valid}))?;
            }
            None => return Err("unexpected MCP response ID".into()),
        }
    }
    drop(worker);
    Err("too many MCP frames".into())
}

fn main() {
    if run().is_err() {
        eprintln!("BLOCKED: synthetic MCP server failed");
        std::process::exit(1);
    }
}
