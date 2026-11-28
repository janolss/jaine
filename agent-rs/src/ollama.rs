use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::config::Config;

#[derive(Debug, thiserror::Error)]
pub enum OllamaError {
    #[error("Ollama HTTP-fel: {0}")]
    Http(#[from] reqwest::Error),
    #[error("{0}")]
    Response(String),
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

impl ToolCall {
    pub fn arguments(&self) -> Result<Map<String, Value>, OllamaError> {
        let value = match &self.function.arguments {
            Value::String(s) => serde_json::from_str(s).map_err(|e| {
                OllamaError::Response(format!("Ogiltiga argument för {}: {e}", self.function.name))
            })?,
            value => value.clone(),
        };
        value.as_object().cloned().ok_or_else(|| {
            OllamaError::Response(format!(
                "Argument för {} måste vara ett objekt",
                self.function.name
            ))
        })
    }
}

pub struct OllamaClient {
    client: reqwest::Client,
    base_url: String,
    model: String,
}

impl OllamaClient {
    pub fn new(config: &Config) -> Result<Self, OllamaError> {
        Ok(Self {
            client: reqwest::Client::builder()
                .timeout(Duration::from_millis(config.ollama_timeout_ms))
                .build()?,
            base_url: config.ollama_base_url.clone(),
            model: config.ollama_model.clone(),
        })
    }

    pub async fn list_models(&self) -> Result<Vec<String>, OllamaError> {
        #[derive(Deserialize)]
        struct Model {
            name: Option<String>,
        }
        #[derive(Deserialize)]
        struct Models {
            #[serde(default)]
            models: Vec<Model>,
        }
        let response = self
            .client
            .get(format!("{}/api/tags", self.base_url))
            .send()
            .await?;
        if !response.status().is_success() {
            return Err(OllamaError::Response(format!(
                "Ollama /api/tags HTTP {}",
                response.status().as_u16()
            )));
        }
        let body: Models = response.json().await?;
        Ok(body
            .models
            .into_iter()
            .filter_map(|m| m.name.filter(|n| !n.is_empty()))
            .collect())
    }

    pub async fn chat(&self, messages: &[Message], tools: &Value) -> Result<Message, OllamaError> {
        #[derive(Deserialize)]
        struct ChatResponse {
            message: Message,
        }
        let response = self
            .client
            .post(format!("{}/api/chat", self.base_url))
            .json(&json!({
                "model": self.model,
                "stream": false,
                "messages": messages,
                "tools": tools,
            }))
            .send()
            .await?;
        let status = response.status();
        if !status.is_success() {
            let text = response.text().await?;
            return Err(OllamaError::Response(format!(
                "Ollama /api/chat HTTP {}: {}",
                status.as_u16(),
                text.chars().take(200).collect::<String>()
            )));
        }
        Ok(response.json::<ChatResponse>().await?.message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
