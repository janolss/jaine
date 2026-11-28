use serde_json::{json, Value};

use crate::config::Config;

#[derive(Debug, Clone)]
pub struct McpTextResult {
    pub text: String,
    pub structured: Option<Value>,
}

#[derive(Debug, thiserror::Error)]
pub enum McpError {
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("MCP error: {0}")]
    Rpc(String),
}

fn text_from_content(content: &Value) -> String {
    if let Some(s) = content.as_str() {
        return s.to_string();
    }
    if let Some(arr) = content.as_array() {
        let mut parts = Vec::new();
        for item in arr {
            if let Some(obj) = item.as_object()
                && obj.get("type").and_then(|v| v.as_str()) == Some("text")
                && let Some(text) = obj.get("text").and_then(|v| v.as_str())
            {
                parts.push(text.to_string());
            }
        }
        if !parts.is_empty() {
            return parts.join("\n").trim().to_string();
        }
    }
    serde_json::to_string_pretty(content).unwrap_or_default()
}

fn parse_sse_or_json(body: &str, content_type: &str) -> Value {
    if content_type.contains("text/event-stream") {
        // Extract the JSON-RPC message payload from the SSE stream.
        let mut last_data: Option<String> = None;
        for line in body.lines() {
            let line = line.trim_end();
            if let Some(data) = line.strip_prefix("data:") {
                let data = data.trim_start();
                if !data.is_empty() {
                    last_data = Some(data.to_string());
                }
            }
        }
        if let Some(data) = last_data
            && let Ok(v) = serde_json::from_str::<Value>(&data)
        {
            return v;
        }
        return json!({});
    }
    serde_json::from_str::<Value>(body).unwrap_or(json!({}))
}

async fn post(client: &reqwest::Client, url: &str, body: &Value) -> Result<(String, String, Value), McpError> {
    let resp = client
        .post(url)
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .json(body)
        .send()
        .await?;
    let status = resp.status();
    let content_type = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let text = resp.text().await?;
    if !status.is_success() {
        return Err(McpError::Rpc(format!("HTTP {}: {}", status.as_u16(), text.chars().take(200).collect::<String>())));
    }
    let parsed = parse_sse_or_json(&text, &content_type);
    Ok((content_type, text, parsed))
}

async fn rpc(client: &reqwest::Client, url: &str, method: &str, params: Value, id: u64, timeout_ms: u64) -> Result<Value, McpError> {
    let body = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    });
    let client = client.clone();
    let result = tokio::time::timeout(std::time::Duration::from_millis(timeout_ms), post(&client, url, &body))
        .await
        .map_err(|_| McpError::Rpc(format!("Request timed out after {}ms", timeout_ms)))??;
    let (_, _, parsed) = result;
    if let Some(err) = parsed.get("error") {
        let message = err.get("message").and_then(|v| v.as_str()).unwrap_or("MCP error").to_string();
        return Err(McpError::Rpc(message));
    }
    Ok(parsed.get("result").cloned().unwrap_or(json!(null)))
}

pub async fn call_modelm8_tool(config: &Config, name: &str, args: serde_json::Value) -> Result<McpTextResult, McpError> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(config.mcp_timeout_ms))
        .build()?;

    // Initialize handshake (one-shot, no session state).
    let init_params = json!({
        "protocolVersion": "2025-11-25",
        "capabilities": {},
        "clientInfo": { "name": "jaine-agent", "version": "0.1.0" },
    });
    let _ = rpc(&client, &config.modelm8_url, "initialize", init_params, 1, config.mcp_timeout_ms).await?;

    // notifications/initialized (fire and forget)
    let _ = rpc(&client, &config.modelm8_url, "notifications/initialized", json!({}), 2, config.mcp_timeout_ms).await;

    let result = rpc(&client, &config.modelm8_url, "tools/call", json!({ "name": name, "arguments": args }), 3, config.mcp_timeout_ms).await?;

    if result.get("isError").and_then(|v| v.as_bool()).unwrap_or(false) {
        let text = text_from_content(result.get("content").unwrap_or(&json!([])));
        return Err(McpError::Rpc(if text.is_empty() { format!("Tool {} returned isError", name) } else { text }));
    }

    let content = result.get("content").cloned().unwrap_or(json!([]));
    let structured = result.get("structuredContent").cloned();
    let text = text_from_content(&content);

    Ok(McpTextResult { text, structured })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_from_content_extracts_text_parts() {
        let content = json!([
            {"type": "text", "text": "hello"},
            {"type": "text", "text": "world"},
            {"type": "image", "data": "..."},
        ]);
        assert_eq!(text_from_content(&content), "hello\nworld");
    }

    #[test]
    fn text_from_content_handles_plain_string() {
        assert_eq!(text_from_content(&json!("plain")), "plain");
    }

    #[test]
    fn text_from_content_falls_back_to_json() {
        let content = json!({"foo": "bar"});
        assert!(text_from_content(&content).contains("foo"));
    }

    #[test]
    fn parse_sse_or_json_extracts_last_data_event() {
        let body = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"a\":1}}\n\n";
        let v = parse_sse_or_json(body, "text/event-stream");
        assert_eq!(v["result"]["a"], 1);
    }

    #[test]
    fn parse_sse_or_json_handles_plain_json() {
        let body = "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"b\":2}}";
        let v = parse_sse_or_json(body, "application/json");
        assert_eq!(v["result"]["b"], 2);
    }
}
