use std::fmt::Display;
use std::future::Future;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::config::Config;
use crate::ollama::{OllamaClient, OllamaError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderErrorKind {
    Timeout,
    Unavailable,
    InvalidResponse,
    Authentication,
    PermissionDenied,
    RateLimited,
    ServiceUnavailable,
    SafetyBlocked,
    CleanupFailed,
    Other,
}

/// Implementations must keep `Display` safe for the existing API error boundary:
/// no credentials, URLs, prompts, or raw provider response bodies.
pub trait ProviderError: Display {
    fn kind(&self) -> ProviderErrorKind;
}

pub trait LlmProvider {
    type Error: ProviderError;

    fn list_models(&self) -> impl Future<Output = Result<Vec<String>, Self::Error>> + Send;
    fn send(
        &self,
        messages: &[Message],
        tools: &Value,
    ) -> impl Future<Output = Result<Message, Self::Error>> + Send;
}

pub fn ollama(config: &Config) -> Result<impl LlmProvider<Error = OllamaError>, OllamaError> {
    OllamaClient::new(config)
}

pub async fn ollama_overview(config: &Config) -> Result<Vec<String>, OllamaError> {
    OllamaClient::new(config)?.list_models_strict().await
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub role: String,
    #[serde(default)]
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
}

impl Message {
    pub fn new(role: &str, content: impl Into<String>) -> Self {
        Self {
            role: role.to_string(),
            content: content.into(),
            thinking: None,
            tool_calls: Vec::new(),
            tool_name: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    pub function: ToolFunction,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolFunction {
    pub name: String,
    pub arguments: Value,
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct ToolArgumentsError(String);

impl ToolCall {
    pub fn arguments(&self) -> Result<Map<String, Value>, ToolArgumentsError> {
        let value = match &self.function.arguments {
            Value::String(s) => serde_json::from_str(s).map_err(|e| {
                ToolArgumentsError(format!("Ogiltiga argument för {}: {e}", self.function.name))
            })?,
            value => value.clone(),
        };
        value.as_object().cloned().ok_or_else(|| {
            ToolArgumentsError(format!(
                "Argument för {} måste vara ett objekt",
                self.function.name
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tool_arguments_accept_objects_and_json_strings() {
        for arguments in [json!({"query": "hej"}), json!("{\"query\":\"hej\"}")] {
            let call: ToolCall = serde_json::from_value(json!({
                "function": {"name": "find_models", "arguments": arguments}
            }))
            .unwrap();
            assert_eq!(call.arguments().unwrap()["query"], "hej");
        }
    }

    #[test]
    fn tool_arguments_reject_invalid_json_and_non_objects() {
        for arguments in [json!("{"), json!("[1]"), json!(null)] {
            let call: ToolCall = serde_json::from_value(json!({
                "function": {"name": "find_models", "arguments": arguments}
            }))
            .unwrap();
            assert!(call.arguments().is_err());
        }
    }
}
