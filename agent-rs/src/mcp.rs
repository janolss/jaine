use std::time::Duration;

use rmcp::{
    ServiceExt,
    model::{
        CallToolRequestParams, ClientCapabilities, ClientConfig, Implementation, ProtocolVersion,
    },
    service::QuitReason,
    transport::{
        StreamableHttpClientTransport, streamable_http_client::StreamableHttpClientTransportConfig,
    },
};
use serde_json::Value;

use crate::config::Config;

#[derive(Debug, Clone)]
pub struct McpTextResult {
    pub text: String,
    pub structured: Option<Value>,
}

#[derive(Debug, thiserror::Error)]
pub enum McpError {
    #[error("MCP error: {0}")]
    Rpc(String),
    #[error("MCP request timed out after {0}ms")]
    Timeout(u64),
}

fn text_from_content(content: &Value) -> Result<String, McpError> {
    if let Some(s) = content.as_str() {
        return Ok(s.to_string());
    }
    if let Some(arr) = content.as_array() {
        let parts: Vec<&str> = arr
            .iter()
            .filter(|item| item.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .collect();
        let text = parts.join("\n").trim().to_string();
        if !text.is_empty() {
            return Ok(text);
        }
    }
    serde_json::to_string_pretty(content).map_err(|e| McpError::Rpc(e.to_string()))
}

pub async fn call_modelm8_tool(
    config: &Config,
    name: &str,
    args: Value,
) -> Result<McpTextResult, McpError> {
    let arguments = args
        .as_object()
        .cloned()
        .ok_or_else(|| McpError::Rpc("Tool arguments must be an object".into()))?;
    let timeout = Duration::from_millis(config.mcp_timeout_ms);
    let operation = async {
        let http_client = reqwest::Client::builder()
            .timeout(timeout)
            .build()
            .map_err(|e| McpError::Rpc(e.to_string()))?;
        let transport = StreamableHttpClientTransport::with_client(
            http_client,
            StreamableHttpClientTransportConfig::with_uri(config.modelm8_url.clone()),
        );
        let client_info = ClientConfig::new(
            ClientCapabilities::default(),
            Implementation::new("jaine-agent", env!("CARGO_PKG_VERSION")),
        )
        .with_protocol_version(ProtocolVersion::V_2025_11_25);
        let client = client_info
            .serve(transport)
            .await
            .map_err(|e| McpError::Rpc(e.to_string()))?;
        let result = client
            .call_tool(CallToolRequestParams::new(name.to_string()).with_arguments(arguments))
            .await
            .map_err(|e| McpError::Rpc(e.to_string()));
        let close = client
            .cancel()
            .await
            .map_err(|e| McpError::Rpc(format!("Client cleanup failed: {e}")))
            .and_then(|reason| match reason {
                QuitReason::JoinError(e) => {
                    Err(McpError::Rpc(format!("Client cleanup failed: {e}")))
                }
                QuitReason::Cancelled | QuitReason::Closed => Ok(()),
                other => Err(McpError::Rpc(format!(
                    "Unexpected client shutdown: {other:?}"
                ))),
            });
        let result = match (result, close) {
            (Err(err), Err(close_err)) => {
                tracing::warn!("{close_err}");
                return Err(err);
            }
            (Err(err), _) | (_, Err(err)) => return Err(err),
            (Ok(result), Ok(_)) => result,
        };
        let content =
            serde_json::to_value(&result.content).map_err(|e| McpError::Rpc(e.to_string()))?;
        let text = text_from_content(&content)?;
        if result.is_error.unwrap_or(false) {
            return Err(McpError::Rpc(
                if text.trim().is_empty() || result.content.is_empty() {
                    format!("Tool {name} returned isError")
                } else {
                    text
                },
            ));
        }
        Ok(McpTextResult {
            text,
            structured: result.structured_content,
        })
    };
    tokio::time::timeout(timeout, operation)
        .await
        .map_err(|_| McpError::Timeout(config.mcp_timeout_ms))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn text_from_content_extracts_text_parts() {
        let content = json!([
            {"type": "text", "text": "hello"},
            {"type": "text", "text": "world"},
            {"type": "image", "data": "..."},
        ]);
        assert_eq!(text_from_content(&content).unwrap(), "hello\nworld");
    }

    #[test]
    fn text_from_content_falls_back_to_json_for_non_text_and_empty_text() {
        for content in [
            json!({"foo": "bar"}),
            json!([{"type": "text", "text": " "}]),
        ] {
            assert_eq!(
                text_from_content(&content).unwrap(),
                serde_json::to_string_pretty(&content).unwrap()
            );
        }
    }

    #[tokio::test]
    #[ignore = "requires a running read-only modelM8 and MODELM8_SMOKE_URL"]
    async fn live_modelm8_process_tools() {
        let config = Config {
            port: 0,
            agent_token: String::new(),
            modelm8_url: std::env::var("MODELM8_SMOKE_URL").expect("Set MODELM8_SMOKE_URL"),
            mcp_timeout_ms: 60_000,
            ollama_base_url: String::new(),
            ollama_model: String::new(),
            ollama_timeout_ms: 0,
            use_llm: false,
            max_tool_rounds: 0,
            source_grounded: false,
        };
        fn payload(result: McpTextResult) -> Value {
            result.structured.unwrap_or_else(|| {
                serde_json::from_str(&result.text).expect("Expected JSON tool result")
            })
        }
        let repositories = payload(
            call_modelm8_tool(
                &config,
                "list_repositories",
                json!({
                    "maxResults": "50", "projection": "SIMPLE"
                }),
            )
            .await
            .expect("list_repositories failed"),
        );
        let repos = repositories
            .as_array()
            .or_else(|| repositories["data"].as_array())
            .expect("Expected repository list");
        let mut selected = None;
        for repo in repos {
            let Some(repo_id) = repo["uuid"].as_str().or_else(|| repo["id"].as_str()) else {
                continue;
            };
            let models = payload(
                call_modelm8_tool(
                    &config,
                    "find_models",
                    json!({
                        "repositoryId": repo_id, "maxResults": "50"
                    }),
                )
                .await
                .expect("find_models failed"),
            );
            if let Some(model_id) = models["models"]
                .as_array()
                .and_then(|rows| rows.iter().find_map(|row| row["uuid"].as_str()))
            {
                selected = Some((repo_id.to_string(), model_id.to_string()));
                break;
            }
        }
        let (repository_id, model_id) =
            selected.expect("No process models available for smoke test");
        let args = json!({"repositoryId": repository_id, "modelId": model_id});
        let description = payload(
            call_modelm8_tool(&config, "describe_process", args.clone())
                .await
                .expect("describe_process failed"),
        );
        assert!(
            description.is_object(),
            "Expected process description object"
        );
        assert_eq!(description["overview"]["uuid"], model_id);
        assert!(description["summaryText"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(description["overview"]["modelType"].as_str().is_some_and(|s| {
            let model_type = s.to_lowercase();
            ["process", "swimlane", "simbane"].iter().any(|kind| model_type.contains(kind))
        }));
        let review = payload(
            call_modelm8_tool(&config, "review_process_model", args)
                .await
                .expect("review_process_model failed"),
        );
        assert!(review["findings"].is_array(), "Expected review findings");
    }
}
