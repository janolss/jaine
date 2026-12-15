//! Mock Copilot runtime: Content-Length framed JSON-RPC over stdin/stdout.
//!
//! A Rust test double of the Copilot CLI runtime. Besides the
//! protocol it supports two argument modes:
//!
//! - `login --web-flow`: exits 0 without output, after writing `$COPILOT_HOME/login-receipt`
//!   (arguments, home, state), or exits 1 when `$COPILOT_HOME/login-failure` exists.
//! - `--sleep <seconds>`: sleeps (used as the helper child of the cleanup
//!   tests, started as a re-exec of this same executable).
//!
//! `<cwd>/../receipt.json` records the environment keys, arguments, pid, the
//! `fixture_*` flags and every request received.
use serde_json::{Value, json};
use std::{
    env,
    io::{BufRead, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio, exit},
    thread::sleep,
    time::Duration,
};

const QUOTA: &str = "You have exceeded your monthly quota (Request ID: synthetic-request)";

fn nap(seconds: u64) {
    sleep(Duration::from_secs(seconds));
}

fn send(value: &Value) {
    let body = serde_json::to_vec(value).unwrap();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let _ = write!(out, "Content-Length: {}\r\n\r\n", body.len());
    let _ = out.write_all(&body);
    let _ = out.flush();
}

fn send_error(id: &Value, code: i64, message: &str) {
    send(&json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}}));
}

fn home() -> Option<String> {
    env::var("HOME").ok().or_else(|| {
        cfg!(windows)
            .then(|| env::var("USERPROFILE").ok())
            .flatten()
    })
}

fn sibling(name: &str) -> PathBuf {
    env::current_dir().unwrap().join("..").join(name)
}

fn write_receipt(receipt: &[Value]) {
    let _ = std::fs::write(
        sibling("receipt.json"),
        serde_json::to_vec(receipt).unwrap(),
    );
}

fn after<'a>(text: &'a str, marker: &str) -> &'a str {
    text.split_once(marker).map_or(text, |(_, rest)| rest)
}

fn assistant(content: Value, tool_calls: Value) -> String {
    json!({"role":"assistant","content":content,"tool_calls":tool_calls}).to_string()
}

fn call(name: &str) -> Value {
    json!([{"function":{"name":name,"arguments":{}}}])
}

/// Content for the planner/tool-loop envelope (`Answer according to ...`).
/// `Err(())` means the request was already answered with an error.
fn tool_loop_content(request_id: &Value, prompt: &str, system: &str) -> Result<String, ()> {
    let data = prompt.split_once("\nJSON data: ").unwrap().1;
    let envelope: Value = serde_json::from_str(data).unwrap();
    let no_tools = system.contains("No tools are available");
    let messages = envelope["messages"].as_array().unwrap();
    let user_index = messages
        .iter()
        .rposition(|message| message["role"] == "user")
        .unwrap();
    let query = after(
        messages[user_index]["content"].as_str().unwrap(),
        "[/JAIne]\n\n",
    );
    let results: Vec<&Value> = messages[user_index + 1..]
        .iter()
        .filter(|message| message["role"] == "tool")
        .collect();
    let retried = prompt.contains("Your previous answer could not be used");
    match query {
        "synthetic planner timeout" => nap(60),
        "synthetic planner failure" => {
            send_error(request_id, -32000, "synthetic-private-sdk-error");
            return Err(());
        }
        "synthetic quota" => {
            send_error(request_id, -32603, QUOTA);
            return Err(());
        }
        _ => {}
    }
    let last_result = || results.last().unwrap()["content"].clone();
    Ok(if no_tools {
        assert!(query.contains("<selected_local_project_source>"));
        assistant(json!("synthetic source answer"), json!([]))
    } else if query == "synthetic malformed plan" {
        "not json".to_string()
    } else if query == "synthetic response secret" {
        r#"{"role":"assistant","content":"synthetic-token","tool_calls":[]}"#.to_string()
    } else if query == "synthetic forbidden plan" {
        assistant(
            json!(""),
            json!([{"function":{"name":"unknown_tool","arguments":{}}}]),
        )
    } else if query == "synthetic fenced plan" {
        let body = assistant(
            if results.is_empty() {
                Value::Null
            } else {
                last_result()
            },
            if results.is_empty() {
                call("list_repositories")
            } else {
                json!([])
            },
        );
        format!("```json\n{body}\n```")
    } else if query == "synthetic repaired plan" && !retried {
        "Jag gör det nu.".to_string()
    } else if query == "synthetic control characters" {
        "synthetic\x1b[31m\nprose".to_string()
    } else if query == "synthetic escaped secret" {
        r#"{"role":"assistant","content":"synthetic-\u0074oken","tool_calls":[]}"#.to_string()
    } else if query == "synthetic escaped prose" {
        r#"Here: {"content":"synthetic-\u0074oken"}"#.to_string()
    } else if query == "synthetic duplicate secret" {
        r#"{"role":"assistant","content":"synthetic-\u0074oken","content":"ok","tool_calls":[]}"#
            .to_string()
    } else if query == "synthetic flat plan" {
        assistant(
            json!(""),
            json!([{"name":"list_repositories","arguments":{}}]),
        )
    } else if query == "synthetic blank plan" && !retried {
        " ".to_string()
    } else if query == "synthetic write" {
        let name = match results.len() {
            0 => Some("lock_write_repository"),
            1 => {
                assert!(
                    results[0]["content"]
                        .as_str()
                        .unwrap()
                        .contains("synthetic locked")
                );
                Some("create_process_model")
            }
            _ => {
                assert!(
                    results[1]["content"]
                        .as_str()
                        .unwrap()
                        .contains("synthetic created")
                );
                None
            }
        };
        match name {
            None => assistant(json!("synthetic write complete"), json!([])),
            Some(name) => assistant(json!(""), call(name)),
        }
    } else if results.is_empty() {
        assistant(json!(""), call("list_repositories"))
    } else {
        assistant(last_result(), json!([]))
    })
}

/// Content for the `Choose a plan, run no tools` prompt.
fn plan_content(request_id: &Value, prompt: &str) -> Result<String, ()> {
    let query: Value =
        serde_json::from_str(prompt.split_once("Question as JSON data: ").unwrap().1).unwrap();
    let query = query.as_str().unwrap_or_default();
    match query {
        "synthetic planner timeout" => nap(60),
        "synthetic planner failure" => {
            send_error(request_id, -32000, "synthetic-private-sdk-error");
            return Err(());
        }
        _ => {}
    }
    Ok(match query {
        "synthetic response secret" => {
            r#"{"tool":"source_repositories","query":"synthetic-token","role_query":""}"#
                .to_string()
        }
        "synthetic escaped secret" => {
            r#"{"tool":"source_repositories","query":"synthetic-\u0074oken","role_query":""}"#
                .to_string()
        }
        "synthetic malformed plan" => "not json".to_string(),
        _ => {
            let tool = if query == "synthetic forbidden plan" {
                "delete_model"
            } else {
                "source_repositories"
            };
            json!({"tool":tool,"query":"","role_query":""}).to_string()
        }
    })
}

fn host_loop_content(prompt: &str) -> String {
    let envelope: Value =
        serde_json::from_str(prompt.strip_prefix("synthetic-host-loop:").unwrap()).unwrap();
    let messages = envelope["messages"].as_array().unwrap();
    let user_message = messages
        .iter()
        .find(|message| message["role"] == "user")
        .unwrap()["content"]
        .as_str()
        .unwrap();
    let user = after(user_message, "[/JAIne]\n\n");
    if messages.iter().any(|message| message["role"] == "tool") {
        json!({"role":"assistant","content":"synthetic final answer"}).to_string()
    } else if user == "synthetic malformed" {
        "not json".to_string()
    } else {
        let tool = match user {
            "synthetic forbidden" => "delete_model",
            "synthetic foreign repo" => "find_models",
            _ => "list_repositories",
        };
        let arguments = if user == "synthetic foreign repo" {
            json!({"repositoryId":"bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"})
        } else {
            json!({})
        };
        assistant(
            json!(""),
            json!([{"function":{"name":tool,"arguments":arguments}}]),
        )
    }
}

fn models() -> Value {
    json!({"models":[
        {"id":"fixture-model-id","name":"Fixture Model",
         "capabilities":{"limits":{"max_context_window_tokens":32000},"supports":{"vision":true}},
         "billing":{"multiplier":1.5,"tokenPrices":{"batchSize":1000,"inputPrice":2.5}},
         "metadata":{"fixtureDetail":{"value":"synthetic"}},
         "vendor":"Fixture Vendor"},
        {"id":"disabled-model","name":"Disabled","capabilities":{},"policy":{"state":"disabled"}},
        {"id":"","name":"Invalid","capabilities":{}}
    ]})
}

/// Whether two paths name the same directory, whatever links or `\\?\` prefixes they use
/// (macOS temporary directories live behind a symbolic link).
fn same_directory(a: &str, b: &str) -> bool {
    let plain = |path: &str| {
        let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path));
        canonical
            .to_string_lossy()
            .trim_start_matches(r"\\?\")
            .to_owned()
    };
    plain(a) == plain(b)
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--sleep") {
        nap(args.get(1).and_then(|n| n.parse().ok()).unwrap_or(60));
        return;
    }
    if args == ["login", "--web-flow"] {
        // Records what the login was started with next to the state it is given, and fails
        // when that state holds a `login-failure` file.
        if let Ok(state) = env::var("COPILOT_HOME") {
            let state = PathBuf::from(state);
            if state.join("login-failure").exists() {
                exit(1);
            }
            let _ = std::fs::write(
                state.join("login-receipt"),
                format!(
                    "login\n--web-flow\n{}\n{}\n",
                    home().unwrap_or_default(),
                    state.display()
                ),
            );
        }
        return;
    }
    let cwd = env::current_dir().unwrap();
    let cwd_text = cwd.to_string_lossy().into_owned();
    let copilot_home = env::var("COPILOT_HOME").ok();
    let home = home();
    let token = env::var("COPILOT_SDK_AUTH_TOKEN").ok();
    let mut keys: Vec<String> = env::vars_os()
        .map(|(key, _)| key.to_string_lossy().into_owned())
        .collect();
    keys.sort();
    let mut receipt = vec![json!({
        "environment_keys": keys,
        "arguments": args,
        "pid": std::process::id(),
        "fixture_user_home": home.as_deref()
            == Some(&*Path::new(copilot_home.as_deref().unwrap_or("")).join("test-home").to_string_lossy()),
        "fixture_runtime_home": home.is_some()
            && home == copilot_home
            && home.as_deref().is_some_and(|home| same_directory(home, &cwd_text)),
        "fixture_pat_a": token.as_deref() == Some("fixture-pat-a"),
        "fixture_pat_b": token.as_deref() == Some("fixture-pat-b"),
    })];
    let mut system = String::new();
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    loop {
        let mut length = 0usize;
        loop {
            let mut line = String::new();
            if input.read_line(&mut line).unwrap_or(0) == 0 {
                exit(0);
            }
            if line == "\r\n" || line == "\n" {
                break;
            }
            if let Some((key, value)) = line.split_once(':')
                && key.eq_ignore_ascii_case("content-length")
            {
                length = value.trim().parse().unwrap();
            }
        }
        let mut body = vec![0u8; length];
        input.read_exact(&mut body).unwrap();
        let request: Value = serde_json::from_slice(&body).unwrap();
        let id = request["id"].clone();
        let method = request["method"].as_str().unwrap().to_string();
        let params = request.get("params").cloned().unwrap_or_else(|| json!({}));
        receipt.push(request);
        write_receipt(&receipt);
        let result = match method.as_str() {
            "connect" => json!({"ok":true,"protocolVersion":4,"version":"fixture"}),
            "auth.getStatus" => json!({"isAuthenticated":true}),
            "models.list" => {
                if sibling("model-list-failure").exists() {
                    send_error(&id, -32000, "synthetic catalog failure");
                    continue;
                }
                models()
            }
            "session.create" => {
                // The system message of the session applies to the prompts sent to it.
                system = params["systemMessage"]["content"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                json!({
                    "sessionId": params["sessionId"],
                    "workspacePath": cwd_text,
                })
            }
            "session.options.update" => json!({"success":true}),
            "session.history.importConversation" => json!({}),
            "session.detach" => json!({"success": !sibling("detach-failure").exists()}),
            "session.delete" => json!({"success":true}),
            "session.sendAndWait" => {
                let prompt = params["prompt"].as_str().unwrap().to_string();
                if prompt == "fixture-measure" {
                    for (i,(kind, data)) in [
                        (
                            "session.usage_info",
                            json!({"currentTokens":456,"tokenLimit":32000,"isInitial":false,"messagesLength":2}),
                        ),
                        ("assistant.usage",json!({"apiCallId":"a","inputTokens":10,"outputTokens":2,"cacheWriteTokens":0})),
                        ("assistant.usage",json!({"apiCallId":"b","inputTokens":40,"outputTokens":3,"cacheWriteTokens":1})),
                        (
                            "assistant.usage",
                            json!({"apiCallId":"b","inputTokens":420,"outputTokens":24,"cacheWriteTokens":7,"timeToFirstTokenMs":6.25,"cost":0.5}),
                        ),
                    ].into_iter().enumerate() {
                        send(&json!({"jsonrpc":"2.0","method":"session.event","params":{
                            "sessionId":params["sessionId"],"event":{"id":format!("e{i}"),"timestamp":"2026-01-01T00:00:00Z","type":kind,"data":data}
                        }}));
                    }
                }
                if prompt == "cleanup-abort" || prompt == "cleanup-normal" {
                    let _ = std::fs::write(
                        "synthetic-pat-marker",
                        env::var("COPILOT_SDK_AUTH_TOKEN").unwrap_or_default(),
                    );
                    // The helper is left running on purpose: the tests check that the whole
                    // process tree is ended when the runtime is.
                    #[allow(clippy::zombie_processes)]
                    let helper = Command::new(env::current_exe().unwrap())
                        .args(["--sleep", "60"])
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn()
                        .unwrap();
                    receipt.push(json!({"helper_pid": helper.id()}));
                    write_receipt(&receipt);
                    if prompt == "cleanup-abort" {
                        nap(60);
                    }
                }
                if prompt == "slow" {
                    nap(1);
                }
                if prompt == "timeout" {
                    nap(60);
                }
                if prompt == "synthetic exhausted account" {
                    send_error(&id, -32603, QUOTA);
                    continue;
                }
                if prompt == "failure" {
                    send_error(&id, -32000, "synthetic-secret-error");
                    continue;
                }
                let mut content = if prompt == "fixture-reflect-token" {
                    "fixture-pat-a".to_string()
                } else {
                    "synthetic answer".to_string()
                };
                if prompt.starts_with("Answer according to the instructions in the system message.")
                {
                    match tool_loop_content(&id, &prompt, &system) {
                        Ok(text) => content = text,
                        Err(()) => continue,
                    }
                }
                if prompt.starts_with("Choose a plan, run no tools") {
                    match plan_content(&id, &prompt) {
                        Ok(text) => content = text,
                        Err(()) => continue,
                    }
                }
                if prompt.starts_with("synthetic-host-loop:") {
                    content = host_loop_content(&prompt);
                }
                json!({"aborted":false,"messageId":"u1","response":{
                    "id":"answer","timestamp":"2026-01-01T00:00:00Z",
                    "type":"assistant.message",
                    "data":{"messageId":"a1","originatingMessageId":"u1","content":content}
                }})
            }
            _ => json!({}),
        };
        send(&json!({"jsonrpc":"2.0","id":id,"result":result}));
    }
}
