use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::config::Config;
use crate::mcp::{call_modelm8_tool, McpTextResult};

const MAX_MESSAGE: usize = 8_000;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
pub struct ChatContext {
    pub repository_id: String,
    pub repository_name: Option<String>,
    pub model_id: Option<String>,
    pub model_title: Option<String>,
    pub language_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatRequest {
    pub session_id: Option<String>,
    pub message: String,
    pub context: ChatContext,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatResponse {
    pub session_id: String,
    pub reply: String,
    pub tools_used: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ValidationError {
    #[error("{0}")]
    Message(String),
}

impl ChatRequest {
    pub fn validate(&self) -> Result<(), ValidationError> {
        let msg = self.message.trim();
        if msg.is_empty() {
            return Err(ValidationError::Message("message: String must contain at least 1 character(s)".into()));
        }
        if msg.chars().count() > MAX_MESSAGE {
            return Err(ValidationError::Message(format!("message: String must contain at most {} character(s)", MAX_MESSAGE)));
        }
        if self.context.repository_id.trim().is_empty() {
            return Err(ValidationError::Message("context.repositoryId: String must contain at least 1 character(s)".into()));
        }
        Ok(())
    }
}

fn extract_rows(payload: &Value) -> Vec<Value> {
    if payload.is_null() {
        return Vec::new();
    }
    if let Some(s) = payload.as_str() {
        if let Ok(parsed) = serde_json::from_str::<Value>(s) {
            return extract_rows(&parsed);
        }
        return Vec::new();
    }
    if let Some(arr) = payload.as_array() {
        return arr.clone();
    }
    if let Some(obj) = payload.as_object() {
        if let Some(data) = obj.get("data")
            && let Some(arr) = data.as_array()
        {
            return arr.clone();
        }
        if let Some(repos) = obj.get("repositories")
            && let Some(arr) = repos.as_array()
        {
            return arr.clone();
        }
    }
    Vec::new()
}

fn format_repo_list(structured: Option<&Value>, raw_text: &str, context_repo_id: &str) -> String {
    let mut rows = structured.map(extract_rows).unwrap_or_default();
    if rows.is_empty() {
        rows = extract_rows(&Value::String(raw_text.to_string()));
    }
    if rows.is_empty() {
        return if raw_text.is_empty() { "(tom lista från list_repositories)".to_string() } else { raw_text.to_string() };
    }
    let mut lines = Vec::new();
    for row in rows {
        let id = row.get("uuid").and_then(|v| v.as_str()).or_else(|| row.get("id").and_then(|v| v.as_str())).unwrap_or("?");
        let name = row.get("name").and_then(|v| v.as_str()).unwrap_or("(utan namn)");
        let mark = if id == context_repo_id { " ← context" } else { "" };
        lines.push(format!("- {} ({}){}", name, id, mark));
    }
    format!("Repositorier ({}):\n{}", lines.len(), lines.join("\n"))
}

#[allow(dead_code)]
fn tool_text(result: &McpTextResult) -> String {
    if !result.text.trim().is_empty() {
        return result.text.clone();
    }
    if let Some(structured) = &result.structured {
        return serde_json::to_string_pretty(structured).unwrap_or_else(|_| "(tomt tool-svar)".to_string());
    }
    "(tomt tool-svar)".to_string()
}

async fn handle_chat_rule_based(config: &Config, req: &ChatRequest, session_id: &str) -> ChatResponse {
    let mut tools_used = Vec::new();
    match call_modelm8_tool(config, "list_repositories", json!({
        "maxResults": "50",
        "projection": "SIMPLE",
    })).await {
        Ok(result) => {
            tools_used.push("list_repositories".to_string());
            ChatResponse {
                session_id: session_id.to_string(),
                reply: format_repo_list(result.structured.as_ref(), &result.text, &req.context.repository_id),
                tools_used,
                error: None,
            }
        }
        Err(e) => ChatResponse {
            session_id: session_id.to_string(),
            reply: String::new(),
            tools_used: Vec::new(),
            error: Some(e.to_string()),
        },
    }
}

pub async fn handle_chat(config: &Config, req: &ChatRequest) -> ChatResponse {
    let session_id = req.session_id.clone().unwrap_or_else(|| Uuid::new_v4().to_string());
    if let Err(e) = req.validate() {
        return ChatResponse {
            session_id: session_id.clone(),
            reply: String::new(),
            tools_used: Vec::new(),
            error: Some(format!("__VALIDATION__:{}", e)),
        };
    }
    if !config.use_llm {
        return handle_chat_rule_based(config, req, &session_id).await;
    }
    // Fas 1: LLM path is not implemented yet.
    ChatResponse {
        session_id: session_id.clone(),
        reply: String::new(),
        tools_used: Vec::new(),
        error: Some("LLM path not yet implemented (Fas 2)".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_rows_from_array() {
        let rows = extract_rows(&json!([{"uuid": "a", "name": "repo"}]));
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn extract_rows_from_data_wrapper() {
        let rows = extract_rows(&json!({"data": [{"uuid": "a", "name": "repo"}]}));
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn extract_rows_from_string_payload() {
        let rows = extract_rows(&json!("[{\"uuid\":\"a\",\"name\":\"repo\"}]"));
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn format_repo_list_marks_context() {
        let structured = json!([{"uuid": "abc", "name": "Repo A"}, {"uuid": "def", "name": "Repo B"}]);
        let out = format_repo_list(Some(&structured), "", "abc");
        assert!(out.contains("Repo A (abc) ← context"));
        assert!(out.contains("Repo B (def)"));
        assert!(!out.contains("Repo B (def) ← context"));
    }

    #[test]
    fn format_repo_list_empty() {
        let out = format_repo_list(None, "", "abc");
        assert_eq!(out, "(tom lista från list_repositories)");
    }

    #[test]
    fn validate_rejects_empty_message() {
        let req = ChatRequest {
            session_id: None,
            message: "  ".into(),
            context: ChatContext { repository_id: "abc".into(), repository_name: None, model_id: None, model_title: None, language_id: None },
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn validate_rejects_empty_repository_id() {
        let req = ChatRequest {
            session_id: None,
            message: "hello".into(),
            context: ChatContext { repository_id: "  ".into(), repository_name: None, model_id: None, model_title: None, language_id: None },
        };
        assert!(req.validate().is_err());
    }
}
