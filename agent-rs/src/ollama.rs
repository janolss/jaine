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

    pub fn for_diagnostics(config: &Config, timeout: Duration) -> Result<Self, OllamaError> {
        Ok(Self {
            client: reqwest::Client::builder()
                .timeout(timeout)
                .redirect(reqwest::redirect::Policy::none())
                .no_proxy()
                .build()?,
            base_url: config.ollama_base_url.clone(),
            model: config.ollama_model.clone(),
        })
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

    async fn send(&self, messages: &[Message], tools: &Value) -> Result<Message, OllamaError> {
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
            return Err(OllamaError::Response {
                endpoint: "/api/chat",
                status: status.as_u16(),
            });
        }
        Ok(response.json::<ChatResponse>().await?.message)
    }
}
