use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::config::Config;
use crate::fingerprint::PromptFingerprint;
use crate::provider::{
    ContextDescription, ContextValue, InferenceEvent, InferenceObserver, InferenceUsage,
    LlmProvider, Message, ProviderError, ProviderErrorKind, Written,
};

#[derive(Debug, thiserror::Error)]
pub enum OllamaError {
    #[error("Ollama HTTP-fel: {}", http_error_description(.0))]
    Http(reqwest::Error),
    /// `detail` is what the server said, clipped. It is for the IMS run's own record and is never
    /// part of the message shown by `Display`, so the ordinary chat does not pass it on.
    #[error("Ollama {endpoint} HTTP {status}")]
    Response {
        endpoint: &'static str,
        status: u16,
        detail: Option<String>,
    },
    #[error("{0}")]
    InvalidResponse(String),
    /// The conversation is longer than the context the model runs with.
    #[error(
        "Chatten ryms inte i kontexten{}. Starta ny chatt eller höj OLLAMA_CONTEXT_LENGTH (minst {MIN_AGENT_CONTEXT}).",
        limit.map(|tokens| format!(" ({tokens} tokens)")).unwrap_or_default()
    )]
    ContextFull { limit: Option<u64> },
}

/// The context Ollama's documentation asks for at least, for agents.
const MIN_AGENT_CONTEXT: u64 = 64_000;

/// The limit named in Ollama's refusal of a request that does not fit, if it is one.
fn context_refusal(said: &str) -> Option<Option<u64>> {
    let (_, rest) = said.split_once("exceeds the available context size")?;
    Some(
        rest.trim_start()
            .strip_prefix('(')
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|tokens| tokens.parse().ok()),
    )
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

/// Whether the server's text says the model's own tool call could not be read (Ollama's
/// parsers for some models answer 500 then).
fn malformed_tool_call(detail: &str) -> bool {
    let text = detail.to_lowercase();
    let about_a_call = text.contains("tool call") || text.contains("call to tool");
    about_a_call && (text.contains("pars") || text.contains("invalid") || text.contains("repair"))
}

impl ProviderError for OllamaError {
    fn detail(&self) -> Option<String> {
        match self {
            Self::Response { detail, .. } => detail.clone(),
            _ => None,
        }
    }

    fn kind(&self) -> ProviderErrorKind {
        match self {
            Self::Response {
                status: 500,
                detail: Some(detail),
                ..
            } if malformed_tool_call(detail) => ProviderErrorKind::InvalidResponse,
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

const MAX_RESPONSE: usize = 32 * 1024 * 1024;
const MAX_LINE: usize = 4 * 1024 * 1024;
const MAX_ERROR: usize = 64 * 1024;

fn check_size(previous: usize, extra: usize, limit: usize) -> Result<(), OllamaError> {
    if previous.saturating_add(extra) > limit {
        return Err(OllamaError::InvalidResponse(
            "Svaret från Ollama är för stort".into(),
        ));
    }
    Ok(())
}

async fn bounded_body(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, OllamaError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        check_size(bytes.len(), chunk.len(), limit)?;
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn bounded_json<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
) -> Result<T, OllamaError> {
    serde_json::from_slice(&bounded_body(response, MAX_RESPONSE).await?)
        .map_err(|_| OllamaError::InvalidResponse("Ollamas svar kunde inte läsas".into()))
}

fn check_lines(pending: usize, chunk: &[u8]) -> Result<(), OllamaError> {
    let mut len = pending;
    for part in chunk.split(|b| *b == b'\n') {
        check_size(len, part.len(), MAX_LINE)?;
        len = 0;
    }
    Ok(())
}

#[test]
fn response_budgets_are_independent() {
    assert!(check_lines(MAX_LINE - 1, b"x\ny").is_ok());
    assert!(check_lines(MAX_LINE, b"x").is_err());
    assert!(check_size(MAX_RESPONSE, 2, MAX_RESPONSE).is_err());
    assert!(check_size(0, MAX_ERROR + 1, MAX_ERROR).is_err());
    assert!(check_size(0, MAX_RESPONSE, MAX_RESPONSE).is_ok());
}

pub struct OllamaClient {
    client: reqwest::Client,
    timeout: Duration,
    base_url: String,
    /// Changeable between two requests, for a run that moves to another model.
    model: std::sync::Mutex<String>,
    /// The thinking setting asked for in the current turn, if any.
    thinking: std::sync::Mutex<Option<String>>,
    /// The most tokens a reply may have, if limited.
    max_output: Option<u64>,
    /// The model's own facts, read once for the lifetime of this client.
    facts: tokio::sync::Mutex<Option<ContextDescription>>,
}

/// Whether a listed model can answer at all, which an embedding model cannot. An
/// older Ollama says nothing about it, and then the model is kept.
fn can_chat(capabilities: &[String]) -> bool {
    capabilities.is_empty() || capabilities.iter().any(|name| name == "completion")
}

/// How long one read of context information may take.
const CONTEXT_TIMEOUT: Duration = Duration::from_secs(2);

/// Whether a listed name is this model. An untagged name means `latest`.
fn same_model(listed: &Value, model: &str) -> bool {
    let tagged = |name: &str| {
        let last = name.rsplit('/').next().unwrap_or(name);
        if last.contains(':') {
            name.to_owned()
        } else {
            format!("{name}:latest")
        }
    };
    listed
        .as_str()
        .is_some_and(|name| tagged(name) == tagged(model))
}

/// The entry for the model in an `/api/tags` or `/api/ps` listing.
fn listed<'a>(listing: &'a Value, model: &str) -> Option<&'a Value> {
    listing["models"]
        .as_array()?
        .iter()
        .find(|entry| same_model(&entry["name"], model) || same_model(&entry["model"], model))
}

fn text(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|text| !text.is_empty() && text.len() <= 128)
        .map(str::to_owned)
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
        let timeout = Duration::from_millis(config.ollama_timeout_ms);
        Ok(Self {
            client: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(30))
                .timeout(timeout)
                .build()?,
            timeout,
            base_url: config.ollama_base_url.clone(),
            model: std::sync::Mutex::new(config.ollama_model.clone()),
            thinking: std::sync::Mutex::new(None),
            max_output: None,
            facts: Default::default(),
        })
    }

    pub fn for_diagnostics(config: &Config, timeout: Duration) -> Result<Self, OllamaError> {
        Ok(Self {
            client: reqwest::Client::builder()
                .timeout(timeout)
                .redirect(reqwest::redirect::Policy::none())
                .no_proxy()
                .build()?,
            timeout,
            base_url: config.ollama_base_url.clone(),
            model: std::sync::Mutex::new(config.ollama_model.clone()),
            thinking: std::sync::Mutex::new(None),
            max_output: None,
            facts: Default::default(),
        })
    }

    /// Applies a setting in the chat's words: `off`, `on` or a level. Without one
    /// the model's own default applies.
    /// Limits how long a reply may be.
    pub fn with_max_output(mut self, tokens: u64) -> Self {
        self.max_output = Some(tokens);
        self
    }

    /// Changes the setting between requests; the model is not reloaded.
    pub fn set_thinking(&self, thinking: Option<&str>) {
        *self
            .thinking
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = thinking.map(str::to_owned);
    }

    fn thinking(&self) -> Option<String> {
        self.thinking
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub fn with_thinking(self, thinking: Option<&str>) -> Self {
        self.set_thinking(thinking);
        self
    }

    fn model(&self) -> String {
        self.model
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Uses another model for the requests that follow.
    pub fn set_model(&self, model: &str) {
        *self
            .model
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = model.to_owned();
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
            Ok(response) if response.status().is_success() => bounded_json(response).await.ok(),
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

    async fn read_json(&self, request: reqwest::RequestBuilder) -> Option<Value> {
        let response = request.timeout(CONTEXT_TIMEOUT).send().await.ok()?;
        if !response.status().is_success() {
            return None;
        }
        bounded_json(response).await.ok()
    }

    async fn get_json(&self, path: &str) -> Option<Value> {
        self.read_json(self.client.get(format!("{}{path}", self.base_url)))
            .await
    }

    /// The facts that do not change while the model stays the same. The flag
    /// says whether both main sources answered, so that they can be kept.
    async fn model_facts(&self) -> (ContextDescription, bool) {
        let show = self.read_json(
            self.client
                .post(format!("{}/api/show", self.base_url))
                .json(&json!({"model": self.model()})),
        );
        let (show, tags, version) = tokio::join!(
            show,
            self.get_json("/api/tags"),
            self.get_json("/api/version")
        );
        let mut facts = ContextDescription {
            model: self.model(),
            ..Default::default()
        };
        facts.server_version = version.and_then(|v| text(&v["version"]));
        let complete = show.is_some() && tags.is_some();
        if let Some(show) = show {
            let info = &show["model_info"];
            facts.declared_maximum = info["general.architecture"]
                .as_str()
                .and_then(|arch| info[format!("{arch}.context_length")].as_u64())
                .map(|tokens| ContextValue::now(tokens, "ollama /api/show model_info"));
            facts.model_parameter = show["parameters"]
                .as_str()
                .and_then(|parameters| {
                    parameters.lines().find_map(|line| {
                        let mut words = line.split_whitespace();
                        (words.next() == Some("num_ctx")).then(|| words.next()?.parse().ok())?
                    })
                })
                .map(|tokens| ContextValue::now(tokens, "ollama /api/show parameters"));
            facts.runner = text(&show["details"]["runner"]);
        }
        facts.model_digest = tags
            .as_ref()
            .and_then(|tags| listed(tags, &self.model()))
            .and_then(|entry| text(&entry["digest"]));
        (facts, complete)
    }

    async fn context_description(&self) -> ContextDescription {
        let mut cached = self.facts.lock().await;
        // Facts read for another model are not this one's.
        if cached
            .as_ref()
            .is_some_and(|facts| facts.model != self.model())
        {
            *cached = None;
        }
        let (mut description, keep) = match cached.clone() {
            Some(facts) => (facts, true),
            None => self.model_facts().await,
        };
        if keep {
            *cached = Some(description.clone());
        }
        // The loaded model can change between requests, so it is always read anew.
        let Some(running) = self
            .get_json("/api/ps")
            .await
            .filter(|v| v["models"].is_array())
        else {
            description.runtime_state = Some("unavailable");
            return description;
        };
        let Some(entry) = listed(&running, &self.model()) else {
            description.runtime_state = Some("notLoaded");
            return description;
        };
        let loaded = text(&entry["digest"]);
        if matches!((&loaded, &description.model_digest), (Some(a), Some(b)) if a != b) {
            // The model was replaced: read its facts again next time.
            *cached = None;
            description.runtime_state = Some("digestMismatch");
            return description;
        }
        description.runtime_state = Some("loaded");
        description.runtime = entry["context_length"]
            .as_u64()
            .map(|tokens| ContextValue::now(tokens, "ollama /api/ps context_length"));
        description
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
                detail: None,
            });
        }
        Ok(response)
    }

    pub async fn list_models_strict(&self) -> Result<Vec<String>, OllamaError> {
        #[derive(Deserialize)]
        struct Model {
            name: String,
            #[serde(default)]
            capabilities: Vec<String>,
        }
        #[derive(Deserialize)]
        struct Models {
            models: Vec<Model>,
        }
        let body: Models = bounded_json(self.models_response().await?).await?;
        if body.models.iter().any(|model| model.name.is_empty()) {
            return Err(OllamaError::InvalidResponse(
                "Ollama /api/tags returned an empty model name".into(),
            ));
        }
        Ok(body
            .models
            .into_iter()
            .filter(|model| can_chat(&model.capabilities))
            .map(|model| model.name)
            .collect())
    }
}

impl LlmProvider for OllamaClient {
    fn set_effort(&self, effort: Option<&str>) {
        self.set_thinking(effort)
    }
    async fn reasoning_metadata(&self, model: &str) -> Value {
        self.model_metadata(model).await
    }

    type Error = OllamaError;

    async fn list_models(&self) -> Result<Vec<String>, OllamaError> {
        #[derive(Deserialize)]
        struct Model {
            name: Option<String>,
            #[serde(default)]
            capabilities: Vec<String>,
        }
        #[derive(Deserialize)]
        struct Models {
            #[serde(default)]
            models: Vec<Model>,
        }
        let body: Models = bounded_json(self.models_response().await?).await?;
        Ok(body
            .models
            .into_iter()
            .filter(|m| can_chat(&m.capabilities))
            .filter_map(|m| m.name.filter(|n| !n.is_empty()))
            .collect())
    }

    fn warm_up_key(&self) -> Option<crate::warmup::Key> {
        Some((self.model(), self.thinking()))
    }

    async fn send(&self, messages: &[Message], tools: &Value) -> Result<Message, OllamaError> {
        let request = self.request(messages, tools);
        let sent = Instant::now();
        let result = self.post_chat(&request).await;
        self.chat_stats(&result, sent.elapsed()).await;
        self.log_call(&result, None);
        result.map(ChatResponse::into_message)
    }

    fn inference_timeout(&self) -> Duration {
        self.timeout
    }

    fn answers_by_schema(&self) -> bool {
        true
    }

    async fn ask_structured(
        &self,
        messages: &[Message],
        schema: &Value,
        max_output: u64,
        temperature: Option<f64>,
        effort: Option<&str>,
    ) -> Result<(Message, Option<InferenceUsage>), OllamaError> {
        let mut request = self.request(messages, &json!([]));
        let limit = self
            .max_output
            .map_or(max_output, |own| own.min(max_output));
        request["options"] = json!({"num_predict": limit});
        if let Some(temperature) = temperature {
            request["options"]["temperature"] = temperature.into();
        }
        request["format"] = schema.clone();
        // Never mutate the client's phase setting, even when the future is dropped.
        if let Some(level) = effort {
            request["think"] = match level {
                "off" => false.into(),
                "on" => true.into(),
                other => other.into(),
            };
        } else {
            request.as_object_mut().unwrap().remove("think");
        }
        let sent = Instant::now();
        let result = self.post_chat(&request).await;
        self.chat_stats(&result, sent.elapsed()).await;
        self.log_call(&result, None);
        result.map(|reply| {
            let usage = reply.usage.stats();
            (reply.into_message(), Some(usage))
        })
    }

    async fn describe_context(&self) -> Option<ContextDescription> {
        Some(self.context_description().await)
    }

    async fn context_warning(&self) -> Option<String> {
        let description = self.context_description().await;
        // The MLX runner reads past the context it reports.
        if description.runner.as_deref() == Some("mlx") {
            return None;
        }
        let tokens = description.runtime?.tokens;
        (tokens < MIN_AGENT_CONTEXT).then(|| {
            format!("Obs: Ollama har {tokens} tokens kontext. JAIne behöver minst {MIN_AGENT_CONTEXT} (OLLAMA_CONTEXT_LENGTH).")
        })
    }

    async fn context_window(&self) -> Option<u64> {
        let mut description = self.context_description().await;
        if description.runtime_state == Some("notLoaded") {
            // Loading without a prompt uses the server's own settings and shows them.
            let load = self
                .client
                .post(format!("{}/api/generate", self.base_url))
                .timeout(self.timeout)
                .json(&json!({"model": self.model()}));
            if load
                .send()
                .await
                .is_ok_and(|response| response.status().is_success())
            {
                description = self.context_description().await;
            }
        }
        description.runtime.map(|value| value.tokens)
    }

    async fn send_observed(
        &self,
        messages: &[Message],
        tools: &Value,
        timeout: Duration,
        observe: &InferenceObserver<'_>,
    ) -> Result<Message, OllamaError> {
        let mut response = self
            .open_chat(&self.request(messages, tools), Some((observe, timeout)))
            .await?;
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            if !chunk.is_empty() {
                observe(InferenceEvent::ResponseData);
            }
            check_size(body.len(), chunk.len(), MAX_RESPONSE)?;
            body.extend_from_slice(&chunk);
        }
        if crate::debuglog::enabled() {
            crate::debuglog::log(
                "ollama.reply",
                json!({"url": "/api/chat", "bytes": body.len(), "raw": String::from_utf8_lossy(&body)}),
            );
        }
        let reply: ChatResponse = serde_json::from_slice(&body)
            .map_err(|_| OllamaError::InvalidResponse("Ollamas svar kunde inte läsas".into()))?;
        if reply.done == Some(false) {
            return Err(OllamaError::InvalidResponse(
                "Ollamas svar var ofullständigt".into(),
            ));
        }
        observe(InferenceEvent::Usage(reply.usage.stats()));
        Ok(reply.message)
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
        let sent = Instant::now();
        let mut first_answer = None;
        let result = self
            .stream_chat(&request, |written| {
                if matches!(written, Written::Answer(_)) {
                    first_answer.get_or_insert_with(|| started.elapsed_ms());
                }
                watch(written);
            })
            .await;
        self.chat_stats(&result, sent.elapsed()).await;
        self.log_call(&result, first_answer);
        result.map(ChatResponse::into_message)
    }
}

#[derive(Deserialize)]
struct ChatResponse {
    message: Message,
    done: Option<bool>,
    #[serde(flatten)]
    usage: Usage,
    #[serde(skip)]
    first_token_ms: Option<u64>,
}

impl ChatResponse {
    /// The message, marked if the model ran out of room while writing it.
    fn into_message(mut self) -> Message {
        self.message.cut_off = self.usage.done_reason.as_str() == Some("length");
        self.message
    }
}

/// Only logged, so an unexpected value must not reject the reply.
#[derive(Default, Deserialize)]
struct Usage {
    #[serde(default)]
    reasoning_effort: Value,
    #[serde(default)]
    total_duration: Value,
    #[serde(default)]
    load_duration: Value,
    #[serde(default)]
    prompt_eval_count: Value,
    #[serde(default)]
    prompt_eval_cached_count: Value,
    #[serde(default)]
    prompt_eval_duration: Value,
    #[serde(default)]
    eval_count: Value,
    #[serde(default)]
    eval_duration: Value,
    #[serde(default)]
    done_reason: Value,
}

impl Usage {
    fn stats(&self) -> InferenceUsage {
        InferenceUsage {
            reported_effort: thinking_word(&self.reasoning_effort),
            total_ns: self.total_duration.as_u64(),
            load_ns: self.load_duration.as_u64(),
            prefill_ns: self.prompt_eval_duration.as_u64(),
            decode_ns: self.eval_duration.as_u64(),
            input_tokens: self.prompt_eval_count.as_u64(),
            cached_input_tokens: self.prompt_eval_cached_count.as_u64(),
            output_tokens: self.eval_count.as_u64(),
            finish_reason: self
                .done_reason
                .as_str()
                .filter(|reason| {
                    reason.len() <= 32
                        && reason
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                })
                .map(str::to_owned),
            ..Default::default()
        }
    }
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
    started: Instant,
    first_token_ms: Option<u64>,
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
            return Err(invalid("Ollama avbröt svaret med ett fel"));
        }
        if let Some(message) = part.message {
            if !message.tool_calls.is_empty()
                || !message.content.is_empty()
                || message
                    .thinking
                    .as_ref()
                    .is_some_and(|text| !text.is_empty())
            {
                self.first_token_ms
                    .get_or_insert_with(|| self.started.elapsed().as_millis() as u64);
            }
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
            done: Some(true),
            first_token_ms: self.first_token_ms,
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
            model = ?self.model(),
            thinking = ?self.thinking().as_deref().unwrap_or("model default"),
            prompt_ms = result.as_ref().ok()
                .and_then(|reply| reply.usage.prompt_eval_duration.as_u64())
                .map(|nanos| nanos / 1_000_000),
            ok = result.is_ok(),
            "Ollama warm-up"
        );
        result.map(|_| ())
    }

    fn request(&self, messages: &[Message], tools: &Value) -> Value {
        let mut request = json!({
            "model": self.model(),
            "stream": false,
            "messages": messages,
            "tools": tools,
            // Otherwise Ollama drops the oldest messages without saying so.
            "truncate": false,
        });
        if let Some(tokens) = self.max_output {
            request["options"] = json!({"num_predict": tokens});
        }
        if let Some(thinking) = self.thinking() {
            request["think"] = match thinking.as_str() {
                "off" => false.into(),
                "on" => true.into(),
                level => level.into(),
            };
        }
        request
    }

    async fn chat_stats(&self, result: &Result<ChatResponse, OllamaError>, elapsed: Duration) {
        let Ok(reply) = result else { return };
        if !crate::chat_stats::active() {
            return;
        }
        let mut usage = reply.usage.stats();
        usage.first_token_ms = reply.first_token_ms.map(|n| n as f64);

        // Only the loaded runner knows its actual context size. Never load a model to ask.
        let window = if crate::chat_stats::needs_window() {
            tokio::time::timeout(Duration::from_millis(250), self.get_json("/api/ps"))
                .await
                .ok()
                .flatten()
                .and_then(|v| listed(&v, &self.model())?["context_length"].as_u64())
        } else {
            None
        };
        crate::chat_stats::record(elapsed, usage, None, window);
    }

    fn log_call(&self, result: &Result<ChatResponse, OllamaError>, first_answer_ms: Option<u128>) {
        let reply = result.as_ref().ok();
        let usage = reply.map(|reply| &reply.usage);
        // Ollama reports its durations in nanoseconds.
        let ms = |nanos: &Value| nanos.as_u64().map(|nanos| nanos / 1_000_000);
        tracing::debug!(
            target: crate::timing::TARGET,
            model = ?self.model(),
            thinking = ?self.thinking().as_deref().unwrap_or("model default"),
            thought = reply.map(|r| r.message.thinking.as_ref().is_some_and(|t| !t.is_empty())),
            load_ms = usage.and_then(|u| ms(&u.load_duration)),
            prompt_tokens = usage.and_then(|u| u.prompt_eval_count.as_u64()),
            prompt_ms = usage.and_then(|u| ms(&u.prompt_eval_duration)),
            output_tokens = usage.and_then(|u| u.eval_count.as_u64()),
            output_ms = usage.and_then(|u| ms(&u.eval_duration)),
            total_ms = usage.and_then(|u| ms(&u.total_duration)),
            done_reason = ?usage.and_then(|u| u.stats().finish_reason),
            first_token_ms = reply.and_then(|r| r.first_token_ms),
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
        let started = Instant::now();
        let mut response = self.open_chat(request, None).await?;
        let mut reply = Streamed {
            message: Message::new("assistant", ""),
            started,
            first_token_ms: None,
        };
        let mut pending = Vec::new();
        // With debug logging on, every line the server sent is kept, so a reply that
        // came out empty can still be examined.
        let mut raw = crate::debuglog::full().then(Vec::<String>::new);
        let mut raw_bytes = 0usize;
        let log_raw = |raw: &Option<Vec<String>>, outcome: &str| {
            if let Some(lines) = raw {
                crate::debuglog::log(
                    "ollama.stream",
                    json!({"url": "/api/chat", "outcome": outcome, "lines": lines.len(), "raw": lines}),
                );
            }
        };
        let mut total = 0;
        loop {
            let chunk = match response.chunk().await {
                Ok(Some(chunk)) => chunk,
                Ok(None) => break,
                Err(error) => {
                    log_raw(&raw, "read error");
                    return Err(error.into());
                }
            };
            check_size(total, chunk.len(), MAX_RESPONSE)?;
            total += chunk.len();
            check_lines(pending.len(), &chunk)?;
            // Only the new bytes can hold a line's end.
            let mut searched = pending.len();
            pending.extend_from_slice(&chunk);
            while let Some(end) = pending[searched..].iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = pending.drain(..=searched + end).collect();
                searched = 0;
                if let Some(lines) = raw.as_mut()
                    && raw_bytes < 4_000_000
                {
                    raw_bytes += line.len();
                    lines.push(String::from_utf8_lossy(&line).trim_end().to_owned());
                }
                match reply.add(&line, &mut watch) {
                    Ok(Some(finished)) => {
                        log_raw(&raw, "done");
                        return Ok(finished);
                    }
                    Ok(None) => {}
                    Err(error) => {
                        log_raw(&raw, "invalid line");
                        return Err(error);
                    }
                }
            }
        }
        log_raw(&raw, "ended early");
        match reply.add(&pending, &mut watch)? {
            Some(finished) => Ok(finished),
            None => Err(OllamaError::InvalidResponse(
                "Ollama avslutade svaret för tidigt".into(),
            )),
        }
    }

    async fn post_chat(&self, request: &Value) -> Result<ChatResponse, OllamaError> {
        bounded_json(self.open_chat(request, None).await?).await
    }

    async fn open_chat(
        &self,
        request: &Value,
        observed: Option<(&InferenceObserver<'_>, Duration)>,
    ) -> Result<reqwest::Response, OllamaError> {
        let started = Instant::now();
        let builder = self
            .client
            .post(format!("{}/api/chat", self.base_url))
            .json(request);
        let wire_request = match observed {
            Some((_, timeout)) => builder.timeout(timeout).build()?,
            None => builder.build()?,
        };
        if let Some(bytes) = wire_request.body().and_then(reqwest::Body::as_bytes) {
            crate::chat_stats::request_bytes(bytes.len());
            if let Some((observe, _)) = observed {
                observe(InferenceEvent::RequestBody { bytes: bytes.len() });
                observe(InferenceEvent::Prompt(PromptFingerprint::of(
                    "ollama /api/chat",
                    request,
                )));
            }
        }
        let full_log = crate::debuglog::full();
        if full_log && crate::debuglog::enabled() {
            crate::debuglog::log(
                "ollama.request",
                json!({"method": "POST", "url": format!("{}/api/chat", self.base_url), "body": request}),
            );
        }
        let response = self.client.execute(wire_request)
            .await
            .inspect_err(|error| {
                if crate::debuglog::enabled() {
                    crate::debuglog::log("ollama.error", json!({"url": "/api/chat", "error": http_error_description(error), "ms": started.elapsed().as_millis() as u64}));
                }
            })?;
        let status = response.status();
        if let Some((observe, _)) = observed {
            observe(InferenceEvent::ResponseHeaders);
        }
        if crate::debuglog::enabled() {
            crate::debuglog::log(
                "ollama.response",
                json!({"url": "/api/chat", "status": status.as_u16(), "ms": started.elapsed().as_millis() as u64}),
            );
        }
        if !status.is_success() {
            let text =
                String::from_utf8_lossy(&bounded_body(response, MAX_ERROR).await?).into_owned();
            let said = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|body| body["error"].as_str().map(str::to_owned))
                .unwrap_or(text);
            if crate::debuglog::enabled() {
                crate::debuglog::log(
                    "ollama.error",
                    json!({"url": "/api/chat", "status": status.as_u16(), "body": said}),
                );
            }
            if status.as_u16() == 400
                && let Some(limit) = context_refusal(&said)
            {
                return Err(OllamaError::ContextFull { limit });
            }
            let detail = Some(said.chars().take(400).collect::<String>())
                .filter(|text| !text.trim().is_empty());
            return Err(OllamaError::Response {
                endpoint: "/api/chat",
                status: status.as_u16(),
                detail,
            });
        }
        Ok(response)
    }
}

#[cfg(test)]
mod error_detail_tests {
    use super::*;

    #[test]
    fn a_server_error_about_a_tool_call_is_an_invalid_response_and_its_text_stays_out_of_the_message()
     {
        let unreadable = OllamaError::Response {
            endpoint: "/api/chat",
            status: 500,
            detail: Some("gemma4 tool call parsing failed: invalid character ']'".into()),
        };
        assert_eq!(unreadable.kind(), ProviderErrorKind::InvalidResponse);
        assert_eq!(unreadable.to_string(), "Ollama /api/chat HTTP 500");
        assert!(unreadable.detail().unwrap().contains("invalid character"));
        let real = OllamaError::Response {
            endpoint: "/api/chat", status: 500,
            detail: Some("invalid arguments in call to tool \"ims_save_artifact\": invalid character '}' after array element\nrepair failed to produce valid JSON arguments".into()),
        };
        assert_eq!(real.kind(), ProviderErrorKind::InvalidResponse);
        // Through the wrapper the run uses, the text must still be there.
        let wrapped = crate::provider::ModelError::from(real);
        assert!(
            crate::provider::ProviderError::detail(&wrapped)
                .is_some_and(|text| text.contains("call to tool"))
        );
        let other = OllamaError::Response {
            endpoint: "/api/chat",
            status: 500,
            detail: Some("model runner crashed".into()),
        };
        assert_eq!(other.kind(), ProviderErrorKind::Other);
        let bare = OllamaError::Response {
            endpoint: "/api/chat",
            status: 500,
            detail: None,
        };
        assert_eq!(bare.kind(), ProviderErrorKind::Other);
    }
}

#[cfg(test)]
mod inference_tests {
    use std::sync::Mutex;

    use axum::{Router, body::Bytes, routing::post};

    use super::*;

    #[tokio::test]
    async fn chat_uses_loaded_context_and_stream_metrics() {
        let server=crate::integration_tests::serve(Router::new()
            .route("/api/ps",axum::routing::get(|| async {axum::Json(json!({"models":[{"name":"test-model","context_length":4096}]}))}))
            .route("/api/chat",post(||async {axum::Json(json!({"done":true,"message":{"role":"assistant","content":"Hej"},
                "prompt_eval_count":30,"eval_count":3,"done_reason":"length","eval_duration":123000000}))}))).await;
        let mut config = crate::integration_tests::test_config(&server.url, 2000, true, 1);
        config.ollama_base_url = server.url.clone();
        let client = OllamaClient::new(&config).unwrap();
        let response = crate::chat_stats::capture(async {
            let message = client
                .send_watched(&[Message::new("user", "Hej")], &json!([]), &|_| {})
                .await
                .unwrap();
            crate::chat::ChatResponse {
                session_id: "s".into(),
                reply: message.content,
                tools_used: vec![],
                error: None,
            }
        })
        .await;
        let stats = json!(response.stats);
        assert_eq!(stats["windowTokens"], 4096);
        assert_eq!(stats["usedTokens"], 33);
        assert_eq!(stats["estimated"], true);
        assert_eq!(stats["usage"]["finishReason"], "length");
        assert_eq!(stats["usage"]["decodeNs"], 123000000);
        assert!(stats["usage"]["firstTokenMs"].is_number());
    }

    #[tokio::test]
    async fn observed_request_measures_the_ollama_body_with_multibyte_text() {
        let wire_bytes = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let capture = wire_bytes.clone();
        let server = crate::integration_tests::serve(Router::new().route(
            "/api/chat",
            post(move |body: Bytes| async move {
                capture.store(body.len(), std::sync::atomic::Ordering::SeqCst);
                axum::Json(json!({
                    "message": {"role":"assistant", "content":"klart"},
                    "done_reason":"stop",
                    "total_duration":8000000,
                    "load_duration":1000000,
                    "prompt_eval_count":17,
                    "prompt_eval_cached_count":5,
                    "prompt_eval_duration":4000000,
                    "eval_count":3,
                    "eval_duration":2000000
                }))
            }),
        ))
        .await;
        let mut config = crate::integration_tests::test_config(&server.url, 2000, true, 1);
        config.ollama_base_url = server.url.clone();
        let client = OllamaClient::new(&config).unwrap();
        let observed = Mutex::new(Vec::new());
        let reply = client
            .send_observed(
                &[Message::new("user", "Granska källorna → 日本語")],
                &json!([]),
                Duration::from_secs(2),
                &|event| observed.lock().unwrap().push(event),
            )
            .await
            .unwrap();
        assert_eq!(reply.content, "klart");
        let facts = observed.into_inner().unwrap();
        assert!(
            matches!(facts[0], InferenceEvent::RequestBody { bytes } if bytes == wire_bytes.load(std::sync::atomic::Ordering::SeqCst))
        );
        let InferenceEvent::Prompt(prompt) = &facts[1] else {
            panic!("missing fingerprint")
        };
        assert_eq!(prompt.representation, "ollama /api/chat");
        assert_eq!(prompt.messages[0].label, "user");
        assert!(matches!(facts[2], InferenceEvent::ResponseHeaders));
        assert!(matches!(facts[3], InferenceEvent::ResponseData));
        let Some(InferenceEvent::Usage(usage)) = facts.last() else {
            panic!("missing usage")
        };
        assert_eq!(usage.total_ns, Some(8_000_000));
        assert_eq!(usage.cached_input_tokens, Some(5));
        assert_eq!(usage.finish_reason.as_deref(), Some("stop"));
    }
}

#[cfg(test)]
mod context_tests {
    use std::sync::{Arc, Mutex};

    use axum::{
        Json, Router,
        routing::{get, post},
    };

    use super::*;

    const MODEL: &str = "inkling-2-mini:26b-a5b-nvfp4";

    #[derive(Clone)]
    struct Answers {
        show: Value,
        tags: Value,
        ps: Value,
    }

    fn mlx() -> Answers {
        Answers {
            show: json!({"model_info": {"general.architecture": "inkling2_loop", "inkling2_loop.context_length": 1048576},
                         "details": {"runner": "mlx"}}),
            tags: json!({"models": [{"name": MODEL, "digest": "d183"}]}),
            ps: json!({"models": [{"name": MODEL, "digest": "d183", "context_length": 65536}]}),
        }
    }

    async fn client(
        answers: Arc<Mutex<Answers>>,
        shows: Arc<Mutex<usize>>,
    ) -> (OllamaClient, crate::integration_tests::TestServer) {
        let (a, b, c) = (answers.clone(), answers.clone(), answers);
        let server = crate::integration_tests::serve(
            Router::new()
                .route(
                    "/api/show",
                    post(move || async move {
                        *shows.lock().unwrap() += 1;
                        Json(a.lock().unwrap().show.clone())
                    }),
                )
                .route(
                    "/api/tags",
                    get(move || async move { Json(b.lock().unwrap().tags.clone()) }),
                )
                .route(
                    "/api/ps",
                    get(move || async move { Json(c.lock().unwrap().ps.clone()) }),
                )
                .route(
                    "/api/version",
                    get(|| async { Json(json!({"version": "0.40.21"})) }),
                ),
        )
        .await;
        let mut config = crate::integration_tests::test_config(&server.url, 2000, true, 1);
        config.ollama_base_url = server.url.clone();
        config.ollama_model = MODEL.into();
        (OllamaClient::new(&config).unwrap(), server)
    }

    fn tokens(value: &Option<ContextValue>) -> Option<u64> {
        value.as_ref().map(|value| value.tokens)
    }

    #[tokio::test]
    async fn the_declared_and_the_running_context_are_both_kept() {
        let shows = Arc::new(Mutex::new(0));
        let (client, _server) = client(Arc::new(Mutex::new(mlx())), shows.clone()).await;
        let described = client.context_description().await;
        assert_eq!(tokens(&described.declared_maximum), Some(1_048_576));
        assert_eq!(tokens(&described.runtime), Some(65_536));
        assert_eq!(described.runner.as_deref(), Some("mlx"));
        assert_eq!(described.model_digest.as_deref(), Some("d183"));
        assert_eq!(described.server_version.as_deref(), Some("0.40.21"));
        assert_eq!(described.runtime_state, Some("loaded"));
        assert!(described.requested.is_none() && described.verified_effective.is_none());
        assert!(described.model_parameter.is_none() && described.operator_reported.is_none());
        client.context_description().await;
        assert_eq!(*shows.lock().unwrap(), 1, "model facts are read once");
    }

    #[tokio::test]
    async fn cold_start_replaced_model_and_missing_fields_stay_empty() {
        let mut first = mlx();
        first.ps = json!({"models": [{"name": "another:latest", "context_length": 4096}]});
        let answers = Arc::new(Mutex::new(first));
        let shows = Arc::new(Mutex::new(0));
        let (client, _server) = client(answers.clone(), shows.clone()).await;
        let cold = client.context_description().await;
        assert_eq!(cold.runtime_state, Some("notLoaded"));
        assert!(cold.runtime.is_none() && cold.declared_maximum.is_some());

        answers.lock().unwrap().ps =
            json!({"models": [{"name": MODEL, "digest": "beef", "context_length": 4096}]});
        let replaced = client.context_description().await;
        assert_eq!(replaced.runtime_state, Some("digestMismatch"));
        assert!(replaced.runtime.is_none());

        *answers.lock().unwrap() = Answers {
            show: json!({"parameters": "temperature 1\nnum_ctx    8192"}),
            tags: json!({}),
            ps: json!({"unexpected": true}),
        };
        let bare = client.context_description().await;
        assert_eq!(*shows.lock().unwrap(), 2, "a replaced model is read again");
        assert!(
            bare.declared_maximum.is_none() && bare.runner.is_none() && bare.model_digest.is_none()
        );
        assert_eq!(tokens(&bare.model_parameter), Some(8192));
        assert_eq!(bare.runtime_state, Some("unavailable"));
    }

    #[tokio::test]
    async fn an_unreachable_or_silent_server_only_leaves_values_empty() {
        let silent =
            crate::integration_tests::serve(Router::new().fallback(std::future::pending::<()>))
                .await;
        for url in ["http://127.0.0.1:1".to_owned(), silent.url.clone()] {
            let mut config = crate::integration_tests::test_config(&url, 60_000, true, 1);
            config.ollama_base_url = url;
            let started = Instant::now();
            let described = OllamaClient::new(&config)
                .unwrap()
                .context_description()
                .await;
            assert_eq!(described.runtime_state, Some("unavailable"));
            assert!(described.runtime.is_none() && described.declared_maximum.is_none());
            assert!(started.elapsed() < CONTEXT_TIMEOUT * 3);
        }
    }

    #[test]
    fn a_refusal_for_length_names_the_limit_and_says_what_to_do() {
        let said = "request (8472 tokens) exceeds the available context size (2048 tokens), try increasing it";
        assert_eq!(context_refusal(said), Some(Some(2048)));
        assert_eq!(context_refusal("model requires more system memory"), None);
        let error = OllamaError::ContextFull { limit: Some(2048) }.to_string();
        assert!(
            error.contains("(2048 tokens)") && error.contains("OLLAMA_CONTEXT_LENGTH"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn history_is_never_dropped_silently() {
        let sent = Arc::new(Mutex::new(Value::Null));
        let seen = sent.clone();
        let server = crate::integration_tests::serve(Router::new().route(
            "/api/chat",
            post(move |Json(body): Json<Value>| async move {
                *seen.lock().unwrap() = body;
                (
                    axum::http::StatusCode::BAD_REQUEST,
                    Json(json!({"error": "request (9 tokens) exceeds the available context size (4 tokens), try increasing it"})),
                )
            }),
        ))
        .await;
        let mut config = crate::integration_tests::test_config(&server.url, 2000, true, 1);
        config.ollama_base_url = server.url.clone();
        let error = OllamaClient::new(&config)
            .unwrap()
            .send(&[Message::new("user", "hej")], &json!([]))
            .await
            .unwrap_err();
        assert!(
            matches!(error, OllamaError::ContextFull { limit: Some(4) }),
            "{error:?}"
        );
        assert_eq!(sent.lock().unwrap()["truncate"], false);
    }

    #[tokio::test]
    async fn a_model_that_cannot_chat_is_not_listed() {
        let mut answers = mlx();
        answers.tags = json!({"models": [
            {"name": "talks", "capabilities": ["completion", "tools"]},
            {"name": "embeds", "capabilities": ["embedding"]},
            {"name": "from-an-older-ollama"}
        ]});
        let shows = Arc::new(Mutex::new(0));
        let (client, _server) = client(Arc::new(Mutex::new(answers)), shows).await;
        let expected = ["talks", "from-an-older-ollama"];
        assert_eq!(client.list_models().await.unwrap(), expected);
        assert_eq!(client.list_models_strict().await.unwrap(), expected);
    }

    #[tokio::test]
    async fn a_small_context_is_pointed_out_unless_the_runner_ignores_it() {
        for (runner, context, warns) in [
            ("llamacpp", 4096, true),
            ("llamacpp", 131_072, false),
            ("mlx", 4096, false),
        ] {
            let mut answers = mlx();
            answers.show["details"]["runner"] = json!(runner);
            answers.ps =
                json!({"models": [{"name": MODEL, "digest": "d183", "context_length": context}]});
            let shows = Arc::new(Mutex::new(0));
            let (client, _server) = client(Arc::new(Mutex::new(answers)), shows).await;
            let warning = client.context_warning().await;
            assert_eq!(warning.is_some(), warns, "{runner} {context}: {warning:?}");
        }
    }

    #[test]
    fn an_untagged_name_means_latest() {
        assert!(same_model(&json!("gemma:latest"), "gemma"));
        assert!(same_model(
            &json!("host:5000/team/gemma:latest"),
            "host:5000/team/gemma"
        ));
        assert!(!same_model(&json!("gemma:12b"), "gemma"));
    }
}
