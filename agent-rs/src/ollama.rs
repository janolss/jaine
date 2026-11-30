use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::config::Config;
use crate::provider::{LlmProvider, Message, ProviderError, ProviderErrorKind};

#[derive(Debug, thiserror::Error)]
pub enum OllamaError {
    #[error("Ollama HTTP-fel: {}", http_error_description(.0))]
    Http(reqwest::Error),
    #[error("Ollama {endpoint} HTTP {status}")]
    Response { endpoint: &'static str, status: u16 },
    #[error("{0}")]
    InvalidResponse(String),
}

fn http_error_description(error: &reqwest::Error) -> &'static str {
    if error.is_timeout() {
        "tidsgränsen överskreds"
    } else if error.is_connect() {
        "anslutningen misslyckades"
    } else if error.is_decode() {
        "ogiltigt svar"
    } else {
        "förfrågan misslyckades"
    }
}

impl From<reqwest::Error> for OllamaError {
    fn from(error: reqwest::Error) -> Self {
        Self::Http(error.without_url())
    }
}

impl ProviderError for OllamaError {
    fn kind(&self) -> ProviderErrorKind {
        match self {
            Self::Http(error) if error.is_timeout() => ProviderErrorKind::Timeout,
            Self::Http(error) if error.is_connect() => ProviderErrorKind::Unavailable,
            Self::Http(error) if error.is_decode() => ProviderErrorKind::InvalidResponse,
            Self::InvalidResponse(_) => ProviderErrorKind::InvalidResponse,
            Self::Response { status: 401, .. } => ProviderErrorKind::Authentication,
            Self::Response { status: 403, .. } => ProviderErrorKind::PermissionDenied,
            Self::Response { status: 429, .. } => ProviderErrorKind::RateLimited,
            Self::Response {
                status: 502..=504, ..
            } => ProviderErrorKind::ServiceUnavailable,
            _ => ProviderErrorKind::Other,
        }
    }
}

pub struct OllamaClient {
    client: reqwest::Client,
    base_url: String,
    model: String,
    /// The thinking setting asked for in the current turn, if any.
    thinking: Option<String>,
}

/// How long the model list waits for one model's details.
const SHOW_TIMEOUT: Duration = Duration::from_secs(3);

/// The word the chat uses for a thinking setting Ollama declares.
fn thinking_word(value: &Value) -> Option<String> {
    match value {
        Value::Bool(on) => Some(if *on { "on" } else { "off" }.into()),
        Value::String(level)
            if (1..=16).contains(&level.len()) && level.bytes().all(|b| b.is_ascii_lowercase()) =>
        {
            Some(level.clone())
        }
        _ => None,
    }
}

impl OllamaClient {
    pub fn new(config: &Config) -> Result<Self, OllamaError> {
        Ok(Self {
            client: reqwest::Client::builder()
                .timeout(Duration::from_millis(config.ollama_timeout_ms))
                .build()?,
            base_url: config.ollama_base_url.clone(),
            model: config.ollama_model.clone(),
            thinking: None,
        })
    }

    pub fn for_diagnostics(config: &Config, timeout: Duration) -> Result<Self, OllamaError> {
        Ok(Self {
            client: reqwest::Client::builder()
                .timeout(timeout)
                .redirect(reqwest::redirect::Policy::none())
                .no_proxy()
                .build()?,
            base_url: config.ollama_base_url.clone(),
            model: config.ollama_model.clone(),
            thinking: None,
        })
    }

    /// Applies a setting in the chat's words: `off`, `on` or a level. Without one
    /// the model's own default applies.
    pub fn with_thinking(mut self, thinking: Option<&str>) -> Self {
        self.thinking = thinking.map(str::to_owned);
        self
    }

    /// The thinking settings a model offers to choose between, as model metadata.
    /// A model whose details cannot be read offers none.
    pub async fn model_metadata(&self, model: &str) -> Value {
        let request = self
            .client
            .post(format!("{}/api/show", self.base_url))
            .timeout(SHOW_TIMEOUT)
            .json(&json!({"model": model}));
        let details: Option<Value> = match request.send().await {
            Ok(response) if response.status().is_success() => response.json().await.ok(),
            _ => None,
        };
        let Some(details) = details else {
            tracing::warn!(
                ?model,
                "Ollama model details unavailable; no thinking setting is offered"
            );
            return json!({});
        };
        let levels: Vec<String> = details["thinking"]["values"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(thinking_word)
            .collect();
        if levels.len() < 2 {
            return json!({});
        }
        let mut metadata = json!({"supportedReasoningEfforts": levels});
        if let Some(standard) = thinking_word(&details["thinking"]["default"]) {
            metadata["defaultReasoningEffort"] = standard.into();
        }
        metadata
    }

    async fn models_response(&self) -> Result<reqwest::Response, OllamaError> {
        let response = self
            .client
            .get(format!("{}/api/tags", self.base_url))
            .send()
            .await?;
        if !response.status().is_success() {
            return Err(OllamaError::Response {
                endpoint: "/api/tags",
                status: response.status().as_u16(),
            });
        }
        Ok(response)
    }

    pub async fn list_models_strict(&self) -> Result<Vec<String>, OllamaError> {
        #[derive(Deserialize)]
        struct Model {
            name: String,
        }
        #[derive(Deserialize)]
        struct Models {
            models: Vec<Model>,
        }
        let body: Models = self.models_response().await?.json().await?;
        if body.models.iter().any(|model| model.name.is_empty()) {
            return Err(OllamaError::InvalidResponse(
                "Ollama /api/tags returned an empty model name".into(),
            ));
        }
        Ok(body.models.into_iter().map(|model| model.name).collect())
    }
}

impl LlmProvider for OllamaClient {
    type Error = OllamaError;

    async fn list_models(&self) -> Result<Vec<String>, OllamaError> {
        #[derive(Deserialize)]
        struct Model {
            name: Option<String>,
        }
        #[derive(Deserialize)]
        struct Models {
            #[serde(default)]
            models: Vec<Model>,
        }
        let body: Models = self.models_response().await?.json().await?;
        Ok(body
            .models
            .into_iter()
            .filter_map(|m| m.name.filter(|n| !n.is_empty()))
            .collect())
    }

    fn warm_up_key(&self) -> Option<crate::warmup::Key> {
        Some((self.model.clone(), self.thinking.clone()))
    }

    async fn send(&self, messages: &[Message], tools: &Value) -> Result<Message, OllamaError> {
        let result = self.post_chat(&self.request(messages, tools)).await;
        let reply = result.as_ref().ok();
        // Ollama reports its durations in nanoseconds.
        let ms = |nanos: &Value| nanos.as_u64().map(|nanos| nanos / 1_000_000);
        tracing::debug!(
            target: crate::timing::TARGET,
            model = ?self.model,
            thinking = ?self.thinking.as_deref().unwrap_or("model default"),
            thought = reply.map(|r| r.message.thinking.as_ref().is_some_and(|t| !t.is_empty())),
            load_ms = reply.and_then(|r| ms(&r.load_duration)),
            prompt_tokens = reply.and_then(|r| r.prompt_eval_count.as_u64()),
            prompt_ms = reply.and_then(|r| ms(&r.prompt_eval_duration)),
            output_tokens = reply.and_then(|r| r.eval_count.as_u64()),
            output_ms = reply.and_then(|r| ms(&r.eval_duration)),
            ok = result.is_ok(),
            "Ollama call"
        );
        result.map(|reply| reply.message)
    }
}

#[derive(Deserialize)]
struct ChatResponse {
    message: Message,
    // Only logged, so an unexpected value must not reject the reply.
    #[serde(default)]
    load_duration: Value,
    #[serde(default)]
    prompt_eval_count: Value,
    #[serde(default)]
    prompt_eval_duration: Value,
    #[serde(default)]
    eval_count: Value,
    #[serde(default)]
    eval_duration: Value,
}

impl OllamaClient {
    /// Has the model read these messages and tools, generating next to nothing.
    pub async fn warm_up(&self, messages: &[Message], tools: &Value) -> Result<(), OllamaError> {
        let mut request = self.request(messages, tools);
        request["options"] = json!({"num_predict": 1});
        let result = self.post_chat(&request).await;
        tracing::debug!(
            target: crate::timing::TARGET,
            model = ?self.model,
            thinking = ?self.thinking.as_deref().unwrap_or("model default"),
            prompt_ms = result.as_ref().ok()
                .and_then(|reply| reply.prompt_eval_duration.as_u64())
                .map(|nanos| nanos / 1_000_000),
            ok = result.is_ok(),
            "Ollama warm-up"
        );
        result.map(|_| ())
    }

    fn request(&self, messages: &[Message], tools: &Value) -> Value {
        let mut request = json!({
            "model": self.model,
            "stream": false,
            "messages": messages,
            "tools": tools,
        });
        if let Some(thinking) = self.thinking.as_deref() {
            request["think"] = match thinking {
                "off" => false.into(),
                "on" => true.into(),
                level => level.into(),
            };
        }
        request
    }

    async fn post_chat(&self, request: &Value) -> Result<ChatResponse, OllamaError> {
        let response = self
            .client
            .post(format!("{}/api/chat", self.base_url))
            .json(request)
            .send()
            .await?;
        let status = response.status();
        if !status.is_success() {
            return Err(OllamaError::Response {
                endpoint: "/api/chat",
                status: status.as_u16(),
            });
        }
        Ok(response.json().await?)
    }
}
