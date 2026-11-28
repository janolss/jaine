use std::{path::Path, process::Stdio, time::Duration};

use rmcp::{
    ServiceExt,
    model::{
        CallToolRequestParams, ClientCapabilities, ClientConfig, Implementation, ProtocolVersion,
    },
    service::{Peer, QuitReason},
    transport::{
        StreamableHttpClientTransport, streamable_http_client::StreamableHttpClientTransportConfig,
    },
};
use serde_json::{Value, json};
use tokio::{process::Command, sync::Mutex};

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

#[derive(Debug)]
pub struct StdioManager {
    client: Mutex<rmcp::service::RunningService<rmcp::RoleClient, ClientConfig>>,
    child: Mutex<tokio::process::Child>,
    peer: Peer<rmcp::RoleClient>,
    tools: Value,
}

fn client_info() -> ClientConfig {
    ClientConfig::new(
        ClientCapabilities::default(),
        Implementation::new("jaine-agent", env!("CARGO_PKG_VERSION")),
    )
    .with_protocol_version(ProtocolVersion::V_2025_11_25)
}

impl StdioManager {
    pub async fn start(command: &Path, timeout_ms: u64) -> Result<Self, McpError> {
        let timeout = Duration::from_millis(timeout_ms);
        let mut process = Command::new(command);
        process
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("NODE_ENV", "production")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true);
        process.current_dir(
            command
                .parent()
                .ok_or_else(|| McpError::Rpc("modelM8 command has no parent directory".into()))?,
        );
        for name in [
            "TWO_C8_BASE_URL",
            "TWO_C8_API_KEY",
            "KNOWLEDGE_DIR",
            "TWO_C8_ALLOW_WRITES",
            "TWO_C8_ALLOW_DELETES",
            "TWO_C8_WRITE_MODE",
            "TWO_C8_WRITE_REQUIRE_LOCK",
            "TWO_C8_WRITE_AUTO_LOCK_ON_CREATE",
            "TWO_C8_WRITE_UNLOCK_MODE",
            "TWO_C8_WRITE_UNLOCK_PHRASE",
            "TWO_C8_WRITE_DENY_REPOSITORY_IDS",
            "TWO_C8_WRITE_DENY_REPOSITORY_NAMES",
        ] {
            if let Some(value) = std::env::var_os(name) {
                process.env(name, value);
            }
        }
        let mut child = process
            .spawn()
            .map_err(|e| McpError::Rpc(format!("Cannot start modelM8: {e}")))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| McpError::Rpc("modelM8 stdout missing".into()))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| McpError::Rpc("modelM8 stdin missing".into()))?;
        let result = tokio::time::timeout(timeout, async {
            let client = client_info()
                .serve((stdout, stdin))
                .await
                .map_err(|e| McpError::Rpc(format!("modelM8 initialization failed: {e}")))?;
            let discovered = client
                .list_all_tools()
                .await
                .map_err(|e| McpError::Rpc(format!("modelM8 tool discovery failed: {e}")))?;
            let tools: Vec<Value> = discovered
                .into_iter()
                .filter(|tool| crate::tools::is_consume_tool(tool.name.as_ref()))
                .map(|tool| {
                    json!({"type": "function", "function": {
                        "name": tool.name, "description": tool.description,
                        "parameters": tool.input_schema
                    }})
                })
                .collect();
            if !tools
                .iter()
                .any(|tool| tool["function"]["name"] == "list_repositories")
            {
                return Err(McpError::Rpc(
                    "modelM8 does not provide required tool list_repositories".into(),
                ));
            }
            Ok((client, Value::Array(tools)))
        })
        .await
        .map_err(|_| McpError::Timeout(timeout_ms))
        .and_then(|result| result);
        match result {
            Ok((client, tools)) => {
                let peer = client.peer().clone();
                Ok(Self {
                    client: Mutex::new(client),
                    child: Mutex::new(child),
                    peer,
                    tools,
                })
            }
            Err(error) => {
                if let Err(cleanup) = child.kill().await {
                    return Err(McpError::Rpc(format!(
                        "{error}; modelM8 cleanup failed: {cleanup}"
                    )));
                }
                Err(error)
            }
        }
    }

    pub fn tools(&self) -> &Value {
        &self.tools
    }

    pub fn connected(&self) -> bool {
        !self.peer.is_transport_closed()
    }

    pub async fn close(&self) -> Result<(), McpError> {
        let mut client = self.client.lock().await;
        let close = match client
            .close()
            .await
            .map_err(|e| McpError::Rpc(format!("modelM8 cleanup failed: {e}")))
        {
            Ok(QuitReason::Cancelled | QuitReason::Closed) => Ok(()),
            Ok(other) => Err(McpError::Rpc(format!(
                "Unexpected modelM8 shutdown: {other:?}"
            ))),
            Err(error) => Err(error),
        };
        let mut child = self.child.lock().await;
        match tokio::time::timeout(Duration::from_secs(5), child.wait()).await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => return Err(McpError::Rpc(format!("modelM8 wait failed: {error}"))),
            Err(_) => child
                .kill()
                .await
                .map_err(|e| McpError::Rpc(format!("modelM8 termination failed: {e}")))?,
        }
        close
    }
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
        if let Some(manager) = &config.modelm8_process {
            if !manager
                .tools
                .as_array()
                .is_some_and(|tools| tools.iter().any(|tool| tool["function"]["name"] == name))
            {
                return Err(McpError::Rpc(format!(
                    "Tool {name} is unavailable or not permitted"
                )));
            }
            let result = manager
                .peer
                .call_tool(CallToolRequestParams::new(name.to_string()).with_arguments(arguments))
                .await
                .map_err(|e| McpError::Rpc(format!("modelM8 process request failed: {e}")))?;
            return tool_result(name, result);
        }
        if config.modelm8_command.is_some() {
            return Err(McpError::Rpc("modelM8 process is not initialized".into()));
        }
        let http_client = reqwest::Client::builder()
            .timeout(timeout)
            .build()
            .map_err(|e| McpError::Rpc(e.to_string()))?;
        let transport = StreamableHttpClientTransport::with_client(
            http_client,
            StreamableHttpClientTransportConfig::with_uri(config.modelm8_url.clone()),
        );
        let client = client_info()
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
        tool_result(name, result)
    };
    tokio::time::timeout(timeout, operation)
        .await
        .map_err(|_| McpError::Timeout(config.mcp_timeout_ms))?
}

fn tool_result(name: &str, result: rmcp::model::CallToolResult) -> Result<McpTextResult, McpError> {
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[cfg(unix)]
    fn mock_command() -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("jaine-mcp-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("server");
        std::fs::write(&path, r#"#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-11-25","capabilities":{"tools":{}},"serverInfo":{"name":"mock","version":"1"}}}\n' "$id" ;;
    *'"tools/list"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"list_repositories","description":"discovered schema","inputSchema":{"type":"object","properties":{"query":{"type":"string"}}}},{"name":"delete_model","inputSchema":{"type":"object"}}]}}\n' "$id" ;;
    *'"tools/call"'*)
      case "$line" in *'"exit"'*) exit 1 ;; *'"delay"'*) sleep 1 ;; esac
      printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"pid:%s agent_token:%s"}]}}\n' "$id" "$$" "${AGENT_TOKEN-unset}" ;;
  esac
done
"#).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stdio_process_reuses_connection_enforces_policy_and_cleans_up() {
        let command = mock_command();
        let manager = std::sync::Arc::new(StdioManager::start(&command, 5000).await.unwrap());
        assert!(manager.connected());
        let schemas = manager.tools().as_array().unwrap();
        assert_eq!(schemas.len(), 1);
        assert_eq!(schemas[0]["function"]["description"], "discovered schema");
        assert_eq!(
            schemas[0]["function"]["parameters"]["properties"]["query"]["type"],
            "string"
        );
        let config = Config {
            port: 0,
            agent_token: "do-not-inherit".into(),
            modelm8_url: String::new(),
            modelm8_command: Some(command.clone()),
            modelm8_process: Some(manager.clone()),
            mcp_timeout_ms: 5000,
            ollama_base_url: String::new(),
            ollama_model: String::new(),
            ollama_timeout_ms: 0,
            use_llm: false,
            max_tool_rounds: 0,
            source_grounded: false,
        };
        let first = call_modelm8_tool(&config, "list_repositories", json!({}))
            .await
            .unwrap();
        let second = call_modelm8_tool(&config, "list_repositories", json!({}))
            .await
            .unwrap();
        assert_eq!(first.text, second.text);
        assert!(first.text.contains("agent_token:unset"));
        assert!(
            call_modelm8_tool(&config, "delete_model", json!({}))
                .await
                .is_err()
        );
        manager.close().await.unwrap();
        assert!(!manager.connected());
        assert!(
            call_modelm8_tool(&config, "list_repositories", json!({}))
                .await
                .is_err()
        );
        std::fs::remove_dir_all(command.parent().unwrap()).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stdio_timeout_and_unexpected_exit_are_reported() {
        let command = mock_command();
        let manager = std::sync::Arc::new(StdioManager::start(&command, 5000).await.unwrap());
        let mut config = Config {
            port: 0,
            agent_token: String::new(),
            modelm8_url: String::new(),
            modelm8_command: Some(command.clone()),
            modelm8_process: Some(manager.clone()),
            mcp_timeout_ms: 50,
            ollama_base_url: String::new(),
            ollama_model: String::new(),
            ollama_timeout_ms: 0,
            use_llm: false,
            max_tool_rounds: 0,
            source_grounded: false,
        };
        assert!(matches!(
            call_modelm8_tool(&config, "list_repositories", json!({"query":"delay"})).await,
            Err(McpError::Timeout(50))
        ));
        tokio::time::sleep(Duration::from_millis(1100)).await;
        config.mcp_timeout_ms = 5000;
        assert!(
            call_modelm8_tool(&config, "list_repositories", json!({"query":"exit"}))
                .await
                .is_err()
        );
        assert!(
            call_modelm8_tool(&config, "list_repositories", json!({}))
                .await
                .is_err()
        );
        manager.close().await.unwrap();
        std::fs::remove_dir_all(command.parent().unwrap()).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn startup_timeout_terminates_the_child() {
        let command = mock_command();
        std::fs::write(
            &command,
            "#!/bin/sh\nprintf '%s' \"$$\" > \"$(dirname \"$0\")/pid\"\nexec /bin/sleep 10\n",
        )
        .unwrap();
        assert!(matches!(
            StdioManager::start(&command, 300).await,
            Err(McpError::Timeout(300))
        ));
        let pid = std::fs::read_to_string(command.parent().unwrap().join("pid")).unwrap();
        let output = std::process::Command::new("/bin/kill")
            .args(["-0", &pid])
            .output()
            .unwrap();
        assert!(!output.status.success(), "timed-out modelM8 child still runs");
        std::fs::remove_dir_all(command.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    #[ignore = "requires JAINE_TEST_MODELM8_COMMAND pointing to an unpacked modelM8 package"]
    async fn packaged_modelm8_stdio_with_mock_backend() {
        const CHILD: &str = "JAINE_PACKAGED_MCP_TEST_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let router = axum::Router::new().route(
                "/api/v1/repositories",
                axum::routing::get(|| async {
                    axum::Json(json!([{"uuid":"test-repo", "name":"Test Repo"}]))
                }),
            );
            let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            let output = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "mcp::tests::packaged_modelm8_stdio_with_mock_backend",
                    "--ignored",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .env("TWO_C8_BASE_URL", format!("http://{address}"))
                .env("TWO_C8_API_KEY", "synthetic-test-key")
                .output()
                .await
                .unwrap();
            server.abort();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let command =
            std::env::var_os("JAINE_TEST_MODELM8_COMMAND").expect("Set JAINE_TEST_MODELM8_COMMAND");
        let manager = std::sync::Arc::new(
            StdioManager::start(Path::new(&command), 10_000)
                .await
                .unwrap(),
        );
        assert!(
            manager
                .tools()
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["function"]["name"] == "list_repositories")
        );
        assert!(
            !manager
                .tools()
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["function"]["name"] == "delete_model")
        );
        let config = Config {
            port: 0,
            agent_token: "integration-token".into(),
            modelm8_url: String::new(),
            modelm8_command: Some(command.into()),
            modelm8_process: Some(manager.clone()),
            mcp_timeout_ms: 10_000,
            ollama_base_url: String::new(),
            ollama_model: String::new(),
            ollama_timeout_ms: 0,
            use_llm: false,
            max_tool_rounds: 0,
            source_grounded: false,
        };
        for _ in 0..2 {
            let result = call_modelm8_tool(
                &config,
                "list_repositories",
                json!({
                    "maxResults": "50", "projection": "SIMPLE"
                }),
            )
            .await
            .unwrap();
            assert!(
                result.text.contains("Test Repo")
                    || result
                        .structured
                        .is_some_and(|v| v.to_string().contains("Test Repo"))
            );
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server =
            tokio::spawn(
                async move { axum::serve(listener, crate::router(config)).await.unwrap() },
            );
        let response = reqwest::Client::new()
            .post(format!("http://{addr}/v1/chat"))
            .bearer_auth("integration-token")
            .json(&json!({"message":"lista repon", "context":{"repositoryId":"test-repo"}}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        let body: Value = response.json().await.unwrap();
        assert!(body["reply"].as_str().unwrap().contains("Test Repo"));
        assert_eq!(body["toolsUsed"], json!(["list_repositories"]));
        server.abort();
        manager.close().await.unwrap();
    }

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
            modelm8_command: None,
            modelm8_process: None,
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
        assert!(
            description["summaryText"]
                .as_str()
                .is_some_and(|s| !s.is_empty())
        );
        assert!(
            description["overview"]["modelType"]
                .as_str()
                .is_some_and(|s| {
                    let model_type = s.to_lowercase();
                    ["process", "swimlane", "simbane"]
                        .iter()
                        .any(|kind| model_type.contains(kind))
                })
        );
        let review = payload(
            call_modelm8_tool(&config, "review_process_model", args)
                .await
                .expect("review_process_model failed"),
        );
        assert!(review["findings"].is_array(), "Expected review findings");
    }
}
