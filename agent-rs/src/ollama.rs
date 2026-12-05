use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::config::Config;
use crate::provider::{LlmProvider, Message, ProviderError, ProviderErrorKind, Written};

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
        self.log_call(&result, None);
        result.map(|reply| reply.message)
    }

    async fn send_watched(
        &self,
        messages: &[Message],
        tools: &Value,
        watch: &(dyn Fn(Written<'_>) + Send + Sync),
    ) -> Result<Message, OllamaError> {
        let mut request = self.request(messages, tools);
        request["stream"] = true.into();
        let started = crate::timing::Timing::start();
        let mut first_answer = None;
        let result = self
            .stream_chat(&request, |written| {
                if matches!(written, Written::Answer(_)) {
                    first_answer.get_or_insert_with(|| started.elapsed_ms());
                }
                watch(written);
            })
            .await;
        self.log_call(&result, first_answer);
        result.map(|reply| reply.message)
    }
}

#[derive(Deserialize)]
struct ChatResponse {
    message: Message,
    #[serde(flatten)]
    usage: Usage,
}

/// Only logged, so an unexpected value must not reject the reply.
#[derive(Default, Deserialize)]
struct Usage {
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

/// One line of a streamed reply.
#[derive(Deserialize)]
struct StreamPart {
    message: Option<Message>,
    #[serde(default)]
    done: bool,
    error: Option<Value>,
    #[serde(flatten)]
    usage: Usage,
}

/// The reply that the lines of a stream add up to.
struct Streamed {
    message: Message,
}

impl Streamed {
    /// Adds one line, and returns the finished reply after the last one.
    fn add(
        &mut self,
        line: &[u8],
        watch: &mut impl FnMut(Written<'_>),
    ) -> Result<Option<ChatResponse>, OllamaError> {
        if line.iter().all(u8::is_ascii_whitespace) {
            return Ok(None);
        }
        let invalid = |reason: &str| OllamaError::InvalidResponse(reason.into());
        let part: StreamPart = serde_json::from_slice(line)
            .map_err(|_| invalid("Ollama /api/chat returnerade en ogiltig rad"))?;
        // The provider's text is not passed on.
        if part.error.is_some() {
            return Err(invalid("Ollama /api/chat avbröt svaret med ett fel"));
        }
        if let Some(message) = part.message {
            self.message.tool_calls.extend(message.tool_calls);
            if let Some(thinking) = message.thinking.filter(|t| !t.is_empty()) {
                self.message
                    .thinking
                    .get_or_insert_default()
                    .push_str(&thinking);
                if self.message.content.trim().is_empty() {
                    watch(Written::Thinking);
                }
            }
            if !message.content.is_empty() {
                self.message.content.push_str(&message.content);
                // Blank lines alone do not begin an answer.
                if !self.message.content.trim().is_empty() {
                    watch(Written::Answer(&self.message.content));
                }
            }
        }
        Ok(part.done.then(|| ChatResponse {
            message: std::mem::replace(&mut self.message, Message::new("assistant", "")),
            usage: part.usage,
        }))
    }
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
                .and_then(|reply| reply.usage.prompt_eval_duration.as_u64())
                .map(|nanos| nanos / 1_000_000),
            ok = result.is_ok(),
            "Ollama warm-up"
        );
        result.map(|_| ())
    }

    /// One exchange for a job that works on a document: a system message, the turns so far and the
    /// new message, with no tool catalogue and no chat session behind it.
    pub async fn converse(&self, system: &str, turns: &[Message], message: &str) -> Result<String, OllamaError> {
        let mut messages = vec![Message::new("system", system)];
        messages.extend(turns.iter().cloned());
        messages.push(Message::new("user", message));
        let reply = self.post_chat(&self.request(&messages, &json!([]))).await?;
        Ok(reply.message.content)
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

    fn log_call(&self, result: &Result<ChatResponse, OllamaError>, first_answer_ms: Option<u128>) {
        let reply = result.as_ref().ok();
        let usage = reply.map(|reply| &reply.usage);
        // Ollama reports its durations in nanoseconds.
        let ms = |nanos: &Value| nanos.as_u64().map(|nanos| nanos / 1_000_000);
        tracing::debug!(
            target: crate::timing::TARGET,
            model = ?self.model,
            thinking = ?self.thinking.as_deref().unwrap_or("model default"),
            thought = reply.map(|r| r.message.thinking.as_ref().is_some_and(|t| !t.is_empty())),
            load_ms = usage.and_then(|u| ms(&u.load_duration)),
            prompt_tokens = usage.and_then(|u| u.prompt_eval_count.as_u64()),
            prompt_ms = usage.and_then(|u| ms(&u.prompt_eval_duration)),
            output_tokens = usage.and_then(|u| u.eval_count.as_u64()),
            output_ms = usage.and_then(|u| ms(&u.eval_duration)),
            first_answer_ms = first_answer_ms.map(|ms| ms as u64),
            ok = result.is_ok(),
            "Ollama call"
        );
    }

    /// Reads a streamed reply line by line, reporting it as it grows.
    async fn stream_chat(
        &self,
        request: &Value,
        mut watch: impl FnMut(Written<'_>),
    ) -> Result<ChatResponse, OllamaError> {
        let mut response = self.open_chat(request).await?;
        let mut reply = Streamed {
            message: Message::new("assistant", ""),
        };
        let mut pending = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            // Only the new bytes can hold a line's end.
            let mut searched = pending.len();
            pending.extend_from_slice(&chunk);
            while let Some(end) = pending[searched..].iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = pending.drain(..=searched + end).collect();
                searched = 0;
                if let Some(finished) = reply.add(&line, &mut watch)? {
                    return Ok(finished);
                }
            }
        }
        match reply.add(&pending, &mut watch)? {
            Some(finished) => Ok(finished),
            None => Err(OllamaError::InvalidResponse(
                "Ollama /api/chat avslutade svaret i förtid".into(),
            )),
        }
    }

    async fn post_chat(&self, request: &Value) -> Result<ChatResponse, OllamaError> {
        Ok(self.open_chat(request).await?.json().await?)
    }

    async fn open_chat(&self, request: &Value) -> Result<reqwest::Response, OllamaError> {
        let started = std::time::Instant::now();
        crate::debuglog::log(
            "ollama.request",
            json!({"method": "POST", "url": format!("{}/api/chat", self.base_url), "body": request}),
        );
        let response = self
            .client
            .post(format!("{}/api/chat", self.base_url))
            .json(request)
            .send()
            .await
            .map_err(|error| {
                crate::debuglog::log("ollama.error", json!({"url": "/api/chat", "error": error.to_string(), "ms": started.elapsed().as_millis() as u64}));
                error
            })?;
        let status = response.status();
        crate::debuglog::log(
            "ollama.response",
            json!({"url": "/api/chat", "status": status.as_u16(), "ms": started.elapsed().as_millis() as u64}),
        );
        if !status.is_success() {
            return Err(OllamaError::Response {
                endpoint: "/api/chat",
                status: status.as_u16(),
            });
        }
        Ok(response)
    }
}
