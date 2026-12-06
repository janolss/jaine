//! Offline App Server double for provider protocol tests.
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};

fn main() {
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let Ok(request) = serde_json::from_str::<Value>(&line) else {
            break;
        };
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let response = match request["method"].as_str().unwrap_or("") {
            "initialize" => Some(json!({"id":id,"result":{}})),
            "initialized" => None,
            "windowsSandbox/readiness" => Some(json!({"id":id,"result":{"status":"ready"}})),
            "account/read" => Some(
                json!({"id":id,"result":{"account":{"type":"chatgpt"},"requiresOpenaiAuth":true}}),
            ),
            "model/list" => Some(
                json!({"id":id,"result":{"data":[{"model":"test-model","displayName":"Test","supportedReasoningEfforts":[{"reasoningEffort":"high"}]}],"nextCursor":null}}),
            ),
            "thread/start" => Some(json!({"id":id,"result":{"thread":{"id":"t"}}})),
            "turn/start" => {
                writeln!(
                    stdout,
                    "{}",
                    json!({"id":id,"result":{"turn":{"id":"turn"}}})
                )
                .unwrap();
                if request["params"]["input"][0]["text"]
                    .as_str()
                    .is_some_and(|text| text.contains("trigger_tool"))
                {
                    writeln!(stdout, "{}", json!({"method":"item/started","params":{"turnId":"turn","item":{"type":"commandExecution"}}})).unwrap();
                    stdout.flush().unwrap();
                    continue;
                }
                let prompt = request["params"]["input"][0]["text"].as_str().unwrap_or("");
                let answer = if prompt.contains("Bygg Säljprocessen.") && prompt.contains("källtext") {
                    json!({"role":"assistant","content":"","tool_calls":[{"name":"ims_block","arguments":{"reason":"Källan lästes av JAIne"}}]})
                } else if prompt.contains("Bygg Säljprocessen.") {
                    json!({"role":"assistant","content":"","tool_calls":[{"name":"ims_source_list","arguments":{}}]})
                } else if prompt.contains("tool_result") {
                    json!({"role":"assistant","content":"done","tool_calls":[]})
                } else {
                    json!({"role":"assistant","content":"","tool_calls":[{"name":"ims_read","arguments":{"id":"a"}}]})
                }.to_string();
                writeln!(stdout, "{}", json!({"method":"item/completed","params":{"turnId":"turn","item":{"type":"agentMessage","text":answer}}})).unwrap();
                Some(
                    json!({"method":"turn/completed","params":{"turn":{"id":"turn","status":"completed"}}}),
                )
            }
            _ => Some(json!({"id":id,"error":{"message":"synthetic private data"}})),
        };
        if let Some(response) = response {
            writeln!(stdout, "{response}").unwrap();
        }
        stdout.flush().unwrap();
    }
}
