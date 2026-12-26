use std::fmt::Display;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::config::Config;
use crate::ollama::{OllamaClient, OllamaError};
use crate::sessions::{self, ModelSelection};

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

    /// What the provider said about the failure, clipped. Only for a run's own record; it never
    /// goes into `Display`.
    fn detail(&self) -> Option<String> {
        None
    }
}

/// How far a reply that is being written has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Written<'a> {
    /// The model is reasoning and has not begun the answer.
    Thinking,
    /// The answer so far.
    Answer(&'a str),
}

/// Optional measurements at the provider's transport boundary.
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InferenceUsage {
    pub total_ns: Option<u64>,
    pub load_ns: Option<u64>,
    pub prefill_ns: Option<u64>,
    pub decode_ns: Option<u64>,
    pub input_tokens: Option<u64>,
    pub cached_input_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    /// The model multiplier the provider bills by.
    pub cost: Option<f64>,
    /// Copilot's own amount for the request, in nano AI units (one AI credit is 1e9).
    pub nano_aiu: Option<f64>,
    pub output_tokens: Option<u64>,
    #[serde(default)]
    pub reported_effort: Option<String>,
    pub reasoning_tokens: Option<u64>,
    pub first_token_ms: Option<f64>,
    pub request_body_bytes: Option<u64>,
    pub finish_reason: Option<String>,
}

/// One source's statement about the context window.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextValue {
    pub tokens: u64,
    pub source: &'static str,
    pub observed_at: i64,
}

impl ContextValue {
    pub fn now(tokens: u64, source: &'static str) -> Self {
        let observed_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |at| at.as_millis() as i64);
        Self {
            tokens,
            source,
            observed_at,
        }
    }
}

/// What is known about a model's context window, kept apart by source. A value
/// that no source reported stays empty. Observation only: nothing is enforced.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextDescription {
    pub model: String,
    pub model_digest: Option<String>,
    pub runner: Option<String>,
    pub server_version: Option<String>,
    /// The most the model itself declares.
    pub declared_maximum: Option<ContextValue>,
    /// A context size stored with the model.
    pub model_parameter: Option<ContextValue>,
    /// What JAIne asked for in the request.
    pub requested: Option<ContextValue>,
    /// What the operator configured for the telemetry.
    pub operator_reported: Option<ContextValue>,
    /// What the server reports for the loaded model.
    pub runtime: Option<ContextValue>,
    /// `loaded`, `notLoaded`, `digestMismatch` or `unavailable`.
    pub runtime_state: Option<&'static str>,
    /// A limit that a test has proven. No provider can fill this in yet.
    pub verified_effective: Option<ContextValue>,
}

pub enum InferenceEvent {
    /// The request as the adapter sends it, without its text.
    Prompt(crate::fingerprint::PromptFingerprint),
    RequestBody {
        bytes: usize,
    },
    ResponseHeaders,
    ResponseData,
    Usage(InferenceUsage),
}

pub type InferenceObserver<'a> = dyn Fn(InferenceEvent) + Send + Sync + 'a;

pub trait LlmProvider {
    type Error: ProviderError;

    fn list_models(&self) -> impl Future<Output = Result<Vec<String>, Self::Error>> + Send;
    fn send(
        &self,
        messages: &[Message],
        tools: &Value,
    ) -> impl Future<Output = Result<Message, Self::Error>> + Send;

    fn reasoning_metadata(&self, _model: &str) -> impl Future<Output = Value> + Send {
        async { Value::Null }
    }

    fn inference_timeout(&self) -> Duration {
        Duration::from_secs(900)
    }

    /// Sets the reasoning level for the requests that follow, where the provider can
    /// change it without a restart. Others keep the level they were started with.
    fn set_effort(&self, effort: Option<&str>) {
        let _ = effort;
    }

    /// Uses another model for the requests that follow, where the provider can do that
    /// without a restart. Reports whether it did.
    fn set_model(&self, model: &str) -> bool {
        let _ = model;
        false
    }

    /// Whether `ask_structured` holds the answer to the schema it is given.
    fn answers_by_schema(&self) -> bool {
        false
    }

    /// One isolated question. Effort applies only to this request. A
    /// provider that can holds the answer to the schema.
    fn ask_structured(
        &self,
        messages: &[Message],
        schema: &Value,
        max_output: u64,
        temperature: Option<f64>,
        effort: Option<&str>,
    ) -> impl Future<Output = Result<(Message, Option<InferenceUsage>), Self::Error>> + Send {
        static NO_TOOLS: Value = Value::Array(Vec::new());
        let _ = (schema, max_output, temperature, effort);
        let call = self.send(messages, &NO_TOOLS);
        async move { call.await.map(|m| (m, None)) }
    }

    fn send_observed(
        &self,
        messages: &[Message],
        tools: &Value,
        timeout: Duration,
        observe: &InferenceObserver<'_>,
    ) -> impl Future<Output = Result<Message, Self::Error>> + Send {
        let _ = (timeout, observe);
        self.send(messages, tools)
    }
    /// What the provider can say about the context window. A source that cannot
    /// be read leaves its value empty and never fails a request.
    fn describe_context(&self) -> impl Future<Output = Option<ContextDescription>> + Send {
        std::future::ready(None)
    }
    /// The context limit the provider runs the model with, if it can say. A local
    /// provider may load the model to find out.
    fn context_window(&self) -> impl Future<Output = Option<u64>> + Send {
        std::future::ready(None)
    }
    /// What the user should know about a context too small for the work, if so.
    fn context_warning(&self) -> impl Future<Output = Option<String>> + Send {
        std::future::ready(None)
    }
    /// Whether the instructions should name the tools, which is redundant for a
    /// provider that writes the catalogue into its own instructions.
    fn needs_tool_names(&self) -> bool {
        true
    }
    /// As `send`, reporting the reply while it is written if the provider can.
    fn send_watched(
        &self,
        messages: &[Message],
        tools: &Value,
        watch: &(dyn Fn(Written<'_>) + Send + Sync),
    ) -> impl Future<Output = Result<Message, Self::Error>> + Send {
        let _ = watch;
        self.send(messages, tools)
    }
    /// What a warm-up has to match to prepare this provider's prompt, if it runs
    /// a local model that can be warmed up.
    fn warm_up_key(&self) -> Option<crate::warmup::Key> {
        None
    }
    /// The tool rounds this provider needs for a configured limit.
    fn tool_rounds(&self, configured: usize) -> usize {
        configured
    }
}

pub fn ollama(config: &Config) -> Result<impl LlmProvider<Error = OllamaError>, OllamaError> {
    OllamaClient::new(config)
}

pub enum AccessError {
    Invalid,
    ModelUnavailable,
    Unavailable,
}

pub struct SessionAuthentication<'a> {
    pub mode: Option<&'a str>,
    pub credential: Option<&'a str>,
}

type ProviderFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, AccessError>> + Send + 'a>>;
type OverviewFuture<'a> = Pin<Box<dyn Future<Output = Value> + Send + 'a>>;
#[derive(Debug, thiserror::Error)]
pub(crate) enum ModelError {
    #[error("{0}")]
    Ollama(#[from] OllamaError),
    #[error("{0}")]
    Copilot(#[from] crate::copilot::PlannerError),
    #[error("{0}")]
    Codex(#[from] crate::codex::Error),
}

impl ProviderError for ModelError {
    fn kind(&self) -> ProviderErrorKind {
        match self {
            Self::Ollama(error) => error.kind(),
            Self::Copilot(error) => error.kind(),
            Self::Codex(error) => error.kind(),
        }
    }

    fn detail(&self) -> Option<String> {
        match self {
            Self::Ollama(error) => error.detail(),
            _ => None,
        }
    }
}

pub(crate) enum ModelClient {
    Ollama(OllamaClient),
    CopilotGrounded(crate::copilot::GroundedPlanner),
    CopilotTools(crate::copilot::ToolLoopPlanner),
    Codex(crate::codex::Planner),
}

impl ModelClient {
    pub(crate) fn check_message(&self, message: &str) -> Result<(), ModelError> {
        match self {
            Self::Ollama(_) => Ok(()),
            Self::CopilotGrounded(planner) => planner.check_message(message).map_err(Into::into),
            Self::CopilotTools(planner) => planner.check_message(message).map_err(Into::into),
            Self::Codex(planner) => planner.check_message(message).map_err(Into::into),
        }
    }
}

impl LlmProvider for ModelClient {
    async fn reasoning_metadata(&self, model: &str) -> Value {
        match self {
            Self::Ollama(client) => client.model_metadata(model).await,
            _ => Value::Null,
        }
    }

    fn set_effort(&self, effort: Option<&str>) {
        if let Self::Ollama(client) = self {
            client.set_thinking(effort);
        }
    }

    fn set_model(&self, model: &str) -> bool {
        if let Self::Ollama(client) = self {
            client.set_model(model);
            return true;
        }
        false
    }

    type Error = ModelError;

    fn answers_by_schema(&self) -> bool {
        matches!(self, Self::Ollama(_))
    }

    async fn ask_structured(
        &self,
        messages: &[Message],
        schema: &Value,
        max_output: u64,
        temperature: Option<f64>,
        effort: Option<&str>,
    ) -> Result<(Message, Option<InferenceUsage>), Self::Error> {
        match self {
            Self::Ollama(client) => client
                .ask_structured(messages, schema, max_output, temperature, effort)
                .await
                .map_err(Into::into),
            _ => {
                static NO_TOOLS: Value = Value::Array(Vec::new());
                self.send(messages, &NO_TOOLS).await.map(|m| (m, None))
            }
        }
    }

    fn inference_timeout(&self) -> Duration {
        match self {
            Self::Ollama(client) => client.inference_timeout(),
            _ => Duration::from_secs(900),
        }
    }

    async fn describe_context(&self) -> Option<ContextDescription> {
        match self {
            Self::Ollama(client) => client.describe_context().await,
            _ => None,
        }
    }

    async fn context_window(&self) -> Option<u64> {
        match self {
            Self::Ollama(client) => client.context_window().await,
            _ => None,
        }
    }

    async fn context_warning(&self) -> Option<String> {
        match self {
            Self::Ollama(client) => client.context_warning().await,
            _ => None,
        }
    }

    async fn send_observed(
        &self,
        messages: &[Message],
        tools: &Value,
        timeout: Duration,
        observe: &InferenceObserver<'_>,
    ) -> Result<Message, Self::Error> {
        match self {
            Self::Ollama(client) => client
                .send_observed(messages, tools, timeout, observe)
                .await
                .map_err(Into::into),
            Self::CopilotTools(client) => client
                .send_observed(messages, tools, timeout, observe)
                .await
                .map_err(Into::into),
            _ => self.send(messages, tools).await,
        }
    }

    async fn list_models(&self) -> Result<Vec<String>, Self::Error> {
        match self {
            Self::Ollama(client) => client.list_models().await.map_err(Into::into),
            Self::CopilotGrounded(client) => client.list_models().await.map_err(Into::into),
            Self::CopilotTools(client) => client.list_models().await.map_err(Into::into),
            Self::Codex(client) => client.list_models().await.map_err(Into::into),
        }
    }

    fn needs_tool_names(&self) -> bool {
        match self {
            Self::Ollama(client) => client.needs_tool_names(),
            Self::CopilotGrounded(client) => client.needs_tool_names(),
            Self::CopilotTools(client) => client.needs_tool_names(),
            Self::Codex(client) => client.needs_tool_names(),
        }
    }

    async fn send_watched(
        &self,
        messages: &[Message],
        tools: &Value,
        watch: &(dyn Fn(Written<'_>) + Send + Sync),
    ) -> Result<Message, Self::Error> {
        match self {
            Self::Ollama(client) => client
                .send_watched(messages, tools, watch)
                .await
                .map_err(Into::into),
            // Copilot's tool replies are JSON envelopes, shown once complete.
            _ => self.send(messages, tools).await,
        }
    }

    fn warm_up_key(&self) -> Option<crate::warmup::Key> {
        match self {
            Self::Ollama(client) => client.warm_up_key(),
            Self::CopilotGrounded(client) => client.warm_up_key(),
            Self::CopilotTools(client) => client.warm_up_key(),
            Self::Codex(client) => client.warm_up_key(),
        }
    }

    fn tool_rounds(&self, configured: usize) -> usize {
        match self {
            Self::Ollama(client) => client.tool_rounds(configured),
            Self::CopilotGrounded(client) => client.tool_rounds(configured),
            Self::CopilotTools(client) => client.tool_rounds(configured),
            Self::Codex(client) => client.tool_rounds(configured),
        }
    }

    async fn send(&self, messages: &[Message], tools: &Value) -> Result<Message, Self::Error> {
        match self {
            Self::Ollama(client) => client.send(messages, tools).await.map_err(Into::into),
            Self::CopilotGrounded(client) => client.send(messages, tools).await.map_err(Into::into),
            Self::CopilotTools(client) => client.send(messages, tools).await.map_err(Into::into),
            Self::Codex(client) => client.send(messages, tools).await.map_err(Into::into),
        }
    }
}

impl ModelClient {
    /// Caps the length of a reply where the provider takes such a cap (Ollama).
    pub fn with_max_output(self, tokens: u64) -> Self {
        match self {
            Self::Ollama(client) => Self::Ollama(client.with_max_output(tokens)),
            other => other,
        }
    }

    /// Applies a turn's thinking setting to Ollama and Codex. Copilot takes its
    /// reasoning level from its configuration.
    pub fn with_thinking(self, thinking: Option<&str>) -> Self {
        match self {
            Self::Ollama(client) => Self::Ollama(client.with_thinking(thinking)),
            Self::Codex(client) => Self::Codex(client.with_thinking(thinking)),
            other => other,
        }
    }
}

pub trait RegisteredProvider: Sync {
    fn id(&self) -> &'static str;
    /// The name users see, instead of the identifier.
    fn display_name(&self) -> &'static str;
    fn requires_binding(&self) -> bool;
    fn requires_login(&self, config: &Config) -> bool;
    fn enabled(&self, config: &Config) -> bool;
    fn visible(&self, config: &Config) -> bool;
    fn session_binding(
        &self,
        config: &Config,
        credential: Option<&str>,
    ) -> Option<sessions::ProviderBinding>;
    fn overview<'a>(&'a self, config: &'a Config) -> OverviewFuture<'a>;
    fn login<'a>(&'a self, config: &'a Config) -> ProviderFuture<'a, ()>;
    fn models<'a>(&'a self, config: &'a Config) -> ProviderFuture<'a, Vec<Value>>;
    fn session_models<'a>(
        &'a self,
        config: &'a Config,
        credential: Option<&'a str>,
    ) -> ProviderFuture<'a, Vec<Value>>;
    fn legacy_text_only(&self) -> bool;
    fn model_client(
        &self,
        config: &Config,
        model: &str,
        credential: Option<&str>,
        grounded: bool,
    ) -> Result<ModelClient, ModelError>;
    fn agent_error(&self, error: &crate::grounded::GroundedError) -> String;
    fn open_session<'a>(
        &'a self,
        config: &'a Config,
        repository: &'a str,
        model: &'a str,
        authentication: SessionAuthentication<'a>,
    ) -> ProviderFuture<'a, String>;
}

struct OllamaProvider;
struct CodexProvider;
struct CopilotProvider {
    id: &'static str,
    needs_tools: bool,
}

static OLLAMA_PROVIDER: OllamaProvider = OllamaProvider;
static CODEX_PROVIDER: CodexProvider = CodexProvider;
static COPILOT_PROVIDER: CopilotProvider = CopilotProvider {
    id: "copilot-2c8-grounded",
    needs_tools: true,
};
static COPILOT_TEXT_PROVIDER: CopilotProvider = CopilotProvider {
    id: "copilot-chat-only",
    needs_tools: false,
};

pub fn registered_provider(id: &str) -> Option<&'static dyn RegisteredProvider> {
    registered_providers()
        .into_iter()
        .chain(std::iter::once(
            &COPILOT_TEXT_PROVIDER as &dyn RegisteredProvider,
        ))
        .find(|provider| provider.id() == id)
}

pub fn registered_providers() -> [&'static dyn RegisteredProvider; 3] {
    [&OLLAMA_PROVIDER, &COPILOT_PROVIDER, &CODEX_PROVIDER]
}

static CODEX_IDENTITY: std::sync::LazyLock<std::sync::RwLock<uuid::Uuid>> =
    std::sync::LazyLock::new(|| std::sync::RwLock::new(uuid::Uuid::new_v4()));

impl RegisteredProvider for CodexProvider {
    fn id(&self) -> &'static str {
        "codex"
    }
    fn display_name(&self) -> &'static str {
        "OpenAI Codex"
    }
    fn requires_binding(&self) -> bool {
        true
    }
    fn requires_login(&self, _: &Config) -> bool {
        true
    }
    fn enabled(&self, _: &Config) -> bool {
        crate::codex::Config::from_environment().is_some()
    }
    fn visible(&self, config: &Config) -> bool {
        self.enabled(config)
    }
    fn session_binding(
        &self,
        _: &Config,
        credential: Option<&str>,
    ) -> Option<sessions::ProviderBinding> {
        if credential.is_some() {
            return None;
        }
        Some(sessions::ProviderBinding::Server(
            *CODEX_IDENTITY.read().ok()?,
        ))
    }
    fn overview<'a>(&'a self, config: &'a Config) -> OverviewFuture<'a> {
        Box::pin(async move {
            serde_json::json!({"id":self.id(),"name":self.display_name(),"enabled":self.enabled(config),"status":"login_required","models":null,"requiresLogin":true})
        })
    }
    fn login<'a>(&'a self, _: &'a Config) -> ProviderFuture<'a, ()> {
        Box::pin(async move {
            let codex = crate::codex::Config::from_environment().ok_or(AccessError::Unavailable)?;
            *CODEX_IDENTITY
                .write()
                .map_err(|_| AccessError::Unavailable)? = uuid::Uuid::new_v4();
            codex.login().await.map_err(|_| AccessError::Unavailable)
        })
    }
    fn models<'a>(&'a self, _: &'a Config) -> ProviderFuture<'a, Vec<Value>> {
        Box::pin(async move {
            crate::codex::Config::from_environment()
                .ok_or(AccessError::Unavailable)?
                .models()
                .await
                .map_err(|_| AccessError::Unavailable)
        })
    }
    fn session_models<'a>(
        &'a self,
        config: &'a Config,
        credential: Option<&'a str>,
    ) -> ProviderFuture<'a, Vec<Value>> {
        if credential.is_some() {
            Box::pin(async { Err(AccessError::Invalid) })
        } else {
            self.models(config)
        }
    }
    fn legacy_text_only(&self) -> bool {
        false
    }
    fn model_client(
        &self,
        config: &Config,
        model: &str,
        credential: Option<&str>,
        grounded: bool,
    ) -> Result<ModelClient, ModelError> {
        if credential.is_some() {
            return Err(crate::codex::Error::unavailable().into());
        }
        let codex =
            crate::codex::Config::from_environment().ok_or(crate::codex::Error::unavailable())?;
        Ok(ModelClient::Codex(crate::codex::Planner::new(
            codex, model, config, grounded,
        )))
    }
    fn agent_error(&self, error: &crate::grounded::GroundedError) -> String {
        error.to_string()
    }
    fn open_session<'a>(
        &'a self,
        config: &'a Config,
        repository: &'a str,
        model: &'a str,
        authentication: SessionAuthentication<'a>,
    ) -> ProviderFuture<'a, String> {
        Box::pin(async move {
            if authentication.credential.is_some()
                || authentication.mode.is_some_and(|mode| mode != "server")
            {
                return Err(AccessError::Invalid);
            }
            let codex = crate::codex::Config::from_environment().ok_or(AccessError::Unavailable)?;
            if !codex.signed_in().await {
                return Err(AccessError::Unavailable);
            }
            let models = codex.models().await.map_err(|_| AccessError::Unavailable)?;
            if !models.iter().any(|entry| entry["id"] == model) {
                return Err(AccessError::ModelUnavailable);
            }
            sessions::create_model_session(
                repository,
                ModelSelection {
                    provider: self.id().into(),
                    model: model.into(),
                },
                self.session_binding(config, None),
            )
            .map_err(|_| AccessError::Unavailable)
        })
    }
}

impl RegisteredProvider for OllamaProvider {
    fn id(&self) -> &'static str {
        "ollama"
    }

    fn display_name(&self) -> &'static str {
        "Ollama"
    }

    fn requires_binding(&self) -> bool {
        false
    }

    fn requires_login(&self, _: &Config) -> bool {
        false
    }

    fn enabled(&self, config: &Config) -> bool {
        config.use_llm
    }

    fn visible(&self, _: &Config) -> bool {
        true
    }

    fn session_binding(&self, _: &Config, _: Option<&str>) -> Option<sessions::ProviderBinding> {
        None
    }

    fn overview<'a>(&'a self, config: &'a Config) -> OverviewFuture<'a> {
        Box::pin(async move {
            let result = if self.enabled(config) {
                Some(ollama_overview(config).await)
            } else {
                None
            };
            let (status, models, present) = match result {
                Some(Ok(models)) => {
                    let present = models.contains(&config.ollama_model);
                    ("reachable", Some(models), Some(present))
                }
                Some(Err(_)) => ("unavailable", None, None),
                None => ("not_checked", None, None),
            };
            serde_json::json!({
                "id": self.id(), "name": self.display_name(), "enabled": self.enabled(config),
                "configuredModel": config.ollama_model, "status": status, "models": models,
                "configuredModelPresent": present, "requiresLogin": self.requires_login(config)
            })
        })
    }

    fn login<'a>(&'a self, _: &'a Config) -> ProviderFuture<'a, ()> {
        Box::pin(async { Err(AccessError::Invalid) })
    }

    fn models<'a>(&'a self, config: &'a Config) -> ProviderFuture<'a, Vec<Value>> {
        Box::pin(async move {
            if !self.enabled(config) {
                return Err(AccessError::Unavailable);
            }
            ollama_models_with_metadata(config)
                .await
                .map_err(|_| AccessError::Unavailable)
        })
    }

    fn legacy_text_only(&self) -> bool {
        false
    }

    fn model_client(
        &self,
        config: &Config,
        model: &str,
        _: Option<&str>,
        _: bool,
    ) -> Result<ModelClient, ModelError> {
        let mut selected = config.clone();
        selected.ollama_model = model.to_string();
        Ok(ModelClient::Ollama(OllamaClient::new(&selected)?))
    }

    fn agent_error(&self, error: &crate::grounded::GroundedError) -> String {
        error.to_string()
    }

    fn session_models<'a>(
        &'a self,
        config: &'a Config,
        credential: Option<&'a str>,
    ) -> ProviderFuture<'a, Vec<Value>> {
        if credential.is_some() {
            Box::pin(async { Err(AccessError::Invalid) })
        } else {
            Box::pin(async move {
                Ok(ollama_overview(config)
                    .await
                    .map_err(|_| AccessError::Unavailable)?
                    .into_iter()
                    .map(|name| serde_json::json!({"id": name, "name": name, "metadata": {}}))
                    .collect())
            })
        }
    }

    fn open_session<'a>(
        &'a self,
        config: &'a Config,
        repository: &'a str,
        model: &'a str,
        authentication: SessionAuthentication<'a>,
    ) -> ProviderFuture<'a, String> {
        Box::pin(async move {
            if authentication.credential.is_some()
                || authentication.mode.is_some_and(|mode| mode != "server")
            {
                return Err(AccessError::Invalid);
            }
            if !config.use_llm {
                return Err(AccessError::Unavailable);
            }
            let models = ollama_overview(config)
                .await
                .map_err(|_| AccessError::Unavailable)?;
            if !models.iter().any(|available| available == model) {
                return Err(AccessError::ModelUnavailable);
            }
            sessions::create_model_session(
                repository,
                ModelSelection {
                    provider: self.id().into(),
                    model: model.into(),
                },
                None,
            )
            .map_err(|_| AccessError::Unavailable)
        })
    }
}

impl RegisteredProvider for CopilotProvider {
    fn id(&self) -> &'static str {
        self.id
    }

    fn display_name(&self) -> &'static str {
        if self.needs_tools {
            "GitHub Copilot"
        } else {
            "GitHub Copilot (endast text)"
        }
    }

    fn requires_binding(&self) -> bool {
        true
    }

    fn requires_login(&self, config: &Config) -> bool {
        config
            .copilot
            .as_ref()
            .is_some_and(|copilot| copilot.requires_interactive_login())
    }

    fn enabled(&self, config: &Config) -> bool {
        config
            .copilot
            .as_ref()
            .is_some_and(|copilot| !self.needs_tools || copilot.grounded_2c8_enabled())
    }

    fn visible(&self, config: &Config) -> bool {
        config.copilot.is_some()
    }

    fn session_binding(
        &self,
        config: &Config,
        credential: Option<&str>,
    ) -> Option<sessions::ProviderBinding> {
        let copilot = config.copilot.as_ref()?;
        match credential {
            Some(credential) => Some(sessions::ProviderBinding::Credential(
                copilot.identity(),
                crate::copilot::pat_fingerprint(copilot.identity(), credential),
            )),
            None if copilot.has_server_token() => {
                Some(sessions::ProviderBinding::Server(copilot.identity()))
            }
            None => None,
        }
    }

    fn overview<'a>(&'a self, config: &'a Config) -> OverviewFuture<'a> {
        Box::pin(async move {
            serde_json::json!({
                "id": self.id(), "name": self.display_name(), "enabled": self.enabled(config),
                "status": if self.enabled(config) && self.requires_login(config) { "login_required" }
                    else if self.enabled(config) { "available" } else { "not_checked" },
                "models": null, "requiresLogin": self.requires_login(config)
            })
        })
    }

    fn login<'a>(&'a self, config: &'a Config) -> ProviderFuture<'a, ()> {
        Box::pin(async move {
            let copilot = config
                .copilot
                .as_ref()
                .filter(|_| self.enabled(config))
                .ok_or(AccessError::Unavailable)?;
            copilot
                .browser_login()
                .await
                .map_err(|_| AccessError::Unavailable)
        })
    }

    fn models<'a>(&'a self, config: &'a Config) -> ProviderFuture<'a, Vec<Value>> {
        Box::pin(async move {
            let copilot = config
                .copilot
                .as_ref()
                .filter(|_| self.enabled(config))
                .ok_or(AccessError::Unavailable)?;
            copilot
                .browser_models()
                .await
                .map_err(|_| AccessError::Unavailable)?
                .into_iter()
                .map(|model| serde_json::to_value(model).map_err(|_| AccessError::Unavailable))
                .collect()
        })
    }

    fn legacy_text_only(&self) -> bool {
        !self.needs_tools
    }

    fn model_client(
        &self,
        config: &Config,
        model: &str,
        credential: Option<&str>,
        grounded: bool,
    ) -> Result<ModelClient, ModelError> {
        let copilot = config
            .copilot
            .as_ref()
            .ok_or(crate::copilot::PlannerError::Unavailable)?
            .with_model_and_pat(model, credential);
        if grounded {
            Ok(ModelClient::CopilotGrounded(
                crate::copilot::GroundedPlanner::new(copilot, config)?,
            ))
        } else {
            Ok(ModelClient::CopilotTools(
                crate::copilot::ToolLoopPlanner::new(copilot, config)?,
            ))
        }
    }

    fn agent_error(&self, error: &crate::grounded::GroundedError) -> String {
        crate::copilot::classify_grounded_error(error)
            .message()
            .into()
    }

    fn session_models<'a>(
        &'a self,
        config: &'a Config,
        credential: Option<&'a str>,
    ) -> ProviderFuture<'a, Vec<Value>> {
        Box::pin(async move {
            let copilot = config
                .copilot
                .as_ref()
                .filter(|_| self.enabled(config))
                .ok_or(AccessError::Unavailable)?;
            let selected = copilot.with_model_and_pat(copilot.model(), credential);
            selected
                .browser_models()
                .await
                .map_err(|_| AccessError::Unavailable)?
                .into_iter()
                .map(|model| serde_json::to_value(model).map_err(|_| AccessError::Unavailable))
                .collect()
        })
    }

    fn open_session<'a>(
        &'a self,
        config: &'a Config,
        repository: &'a str,
        model: &'a str,
        authentication: SessionAuthentication<'a>,
    ) -> ProviderFuture<'a, String> {
        Box::pin(async move {
            let copilot = config.copilot.as_ref().ok_or(AccessError::Unavailable)?;
            if self.needs_tools && !copilot.grounded_2c8_enabled() {
                return Err(AccessError::Unavailable);
            }
            let binding = match (authentication.mode, authentication.credential) {
                (None | Some("server"), None) if copilot.has_server_token() => {
                    sessions::ProviderBinding::Server(copilot.identity())
                }
                (Some("pat"), Some(credential)) if !model.contains(credential) => {
                    sessions::ProviderBinding::Credential(
                        copilot.identity(),
                        crate::copilot::pat_fingerprint(copilot.identity(), credential),
                    )
                }
                _ => return Err(AccessError::Invalid),
            };
            let selected = copilot.with_model_and_pat(model, authentication.credential);
            let models = selected
                .browser_models()
                .await
                .map_err(|_| AccessError::Unavailable)?;
            if !models.iter().any(|available| available.id == model) {
                return Err(AccessError::ModelUnavailable);
            }
            sessions::create_copilot_session_with_provider(repository, model, binding, self.id())
                .map_err(|_| AccessError::Unavailable)
        })
    }
}

pub async fn ollama_overview(config: &Config) -> Result<Vec<String>, OllamaError> {
    OllamaClient::new(config)?.list_models_strict().await
}

/// The models in Ollama's order, each with the settings it offers.
async fn ollama_models_with_metadata(config: &Config) -> Result<Vec<Value>, OllamaError> {
    let names = ollama_overview(config).await?;
    let client = std::sync::Arc::new(OllamaClient::new(config)?);
    let lookups: Vec<_> = names
        .into_iter()
        .map(|name| {
            let client = client.clone();
            tokio::spawn(async move {
                let metadata = client.model_metadata(&name).await;
                serde_json::json!({"id": name, "name": name, "metadata": metadata})
            })
        })
        .collect();
    let mut models = Vec::with_capacity(lookups.len());
    for lookup in lookups {
        models.push(
            lookup
                .await
                .map_err(|_| OllamaError::InvalidResponse("Ollama model lookup failed".into()))?,
        );
    }
    Ok(models)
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
    /// The model ran out of room while writing this reply.
    #[serde(skip)]
    pub cut_off: bool,
}

impl Message {
    pub fn new(role: &str, content: impl Into<String>) -> Self {
        Self {
            role: role.to_string(),
            content: content.into(),
            thinking: None,
            tool_calls: Vec::new(),
            tool_name: None,
            cut_off: false,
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
                ToolArgumentsError(format!(
                    "Ogiltiga uppgifter till {}: {e}",
                    self.function.name
                ))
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
