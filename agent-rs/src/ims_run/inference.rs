//! Model-attempt telemetry and deadlines shared by IMS providers.

use std::{sync::Mutex, time::Duration};

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{sync::Notify, time::Instant};
use uuid::Uuid;

use crate::fingerprint::{self, PromptFingerprint};
use crate::provider::{
    ContextDescription, ContextValue, InferenceEvent, InferenceUsage, LlmProvider, Message,
    ProviderError, ProviderErrorKind,
};

use super::{AgentChoice, engine::Job, store};

#[derive(Clone, Copy)]
pub(super) struct Trace {
    request_id: Uuid,
    epoch: i64,
    iteration: usize,
    attempt: u8,
    truncated: bool,
}

impl Trace {
    /// Whether the reply stopped at the length limit.
    pub(super) fn truncated(self) -> bool {
        self.truncated
    }

    pub(super) fn fields(self) -> Value {
        json!({
            "requestId": self.request_id,
            "epoch": self.epoch,
            "iteration": self.iteration,
            "attempt": self.attempt,
        })
    }

    pub(super) fn tool(self) -> ToolTrace {
        ToolTrace {
            request: self,
            call_id: Uuid::new_v4(),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ToolTrace {
    request: Trace,
    pub(crate) call_id: Uuid,
}

impl ToolTrace {
    pub(crate) fn attach(self, data: &mut Value) {
        data["inference"] = self.request.fields();
        data["toolCallId"] = json!(self.call_id);
    }
}

/// How long the whole context description may take after an attempt.
const DESCRIBE_TIMEOUT: Duration = Duration::from_secs(5);

/// All values are optional. A model entry overrides its provider's values field by field.
#[derive(Clone, Copy, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Policy {
    pub(crate) total_ms: Option<u64>,
    pub(crate) first_response_ms: Option<u64>,
    pub(crate) idle_ms: Option<u64>,
    pub(crate) context_limit: Option<u64>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ProviderPolicy {
    defaults: Policy,
    models: std::collections::HashMap<String, Policy>,
}

impl Policy {
    pub(super) fn configured(choice: &AgentChoice) -> Result<Self, String> {
        let config = match std::env::var("JAINE_IMS_INFERENCE") {
            Ok(config) => config,
            Err(std::env::VarError::NotPresent) => return Ok(Self::default()),
            Err(_) => return Err("JAINE_IMS_INFERENCE kunde inte läsas.".into()),
        };
        Self::parse(&config, choice)
    }

    fn parse(config: &str, choice: &AgentChoice) -> Result<Self, String> {
        let providers: std::collections::HashMap<String, ProviderPolicy> =
            serde_json::from_str(config)
                .map_err(|_| "JAINE_IMS_INFERENCE innehåller ogiltiga inställningar.".to_owned())?;
        let Some(provider) = providers.get(&choice.provider) else {
            return Ok(Self::default());
        };
        let model = provider
            .models
            .get(&choice.model)
            .copied()
            .unwrap_or_default();
        let resolved = Self {
            total_ms: model.total_ms.or(provider.defaults.total_ms),
            first_response_ms: model
                .first_response_ms
                .or(provider.defaults.first_response_ms),
            idle_ms: model.idle_ms.or(provider.defaults.idle_ms),
            context_limit: model.context_limit.or(provider.defaults.context_limit),
        };
        let valid_timeout = |ms| (1..=86_400_000).contains(&ms);
        if [
            resolved.total_ms,
            resolved.first_response_ms,
            resolved.idle_ms,
        ]
        .into_iter()
        .flatten()
        .any(|ms| !valid_timeout(ms))
            || resolved.context_limit == Some(0)
        {
            return Err(
                "JAINE_IMS_INFERENCE kräver positiva värden och tidsgränser på högst ett dygn."
                    .into(),
            );
        }
        Ok(resolved)
    }

    pub(super) fn total(self, provider: &impl LlmProvider) -> Duration {
        self.total_ms
            .map_or_else(|| provider.inference_timeout(), Duration::from_millis)
    }
}

#[derive(Default)]
struct Observations {
    request_bytes: Option<usize>,
    headers_at: Option<Instant>,
    first_data_at: Option<Instant>,
    last_data_at: Option<Instant>,
    last_activity_event_at: Option<Instant>,
    usage: Option<InferenceUsage>,
    usage_events: usize,
    /// How this request relates to the run's previous one.
    prompt: Option<Value>,
}

pub(super) enum Failure<E> {
    Cancelled,
    Deadline(&'static str),
    Provider(E),
}

impl<E: ProviderError> Failure<E> {
    pub(super) fn retryable(&self) -> bool {
        matches!(self, Self::Provider(error) if matches!(error.kind(),
            ProviderErrorKind::Unavailable | ProviderErrorKind::ServiceUnavailable | ProviderErrorKind::RateLimited))
    }

    /// The model wrote a tool call that the provider could not read. Nothing was done, and the
    /// model can be told to write it again.
    pub(super) fn malformed_call(&self) -> bool {
        matches!(self, Self::Provider(error) if error.kind() == ProviderErrorKind::InvalidResponse
            && error.detail().is_some())
    }

    pub(super) fn description(&self) -> String {
        match self {
            Self::Cancelled => "AI-anropet avbröts.".into(),
            Self::Deadline("firstResponse") => "AI-modellen svarade inte i tid.".into(),
            Self::Deadline("idle") => "AI-modellens svar stannade av.".into(),
            Self::Deadline(_) => "AI-anropet tog för lång tid.".into(),
            Self::Provider(error) => {
                format!("Modellanropet misslyckades ({:?}): {error}", error.kind())
            }
        }
    }

    fn outcome(&self) -> &'static str {
        match self {
            Self::Cancelled => "cancelled",
            Self::Deadline(_) => "timedOut",
            Self::Provider(error) if error.kind() == ProviderErrorKind::Timeout => "timedOut",
            Self::Provider(_) => "providerError",
        }
    }
}

/// Count locally serialized bytes independently of provider formatting. The exact
/// transport body size comes from the adapter when it can measure that boundary.
pub(super) fn composition(
    messages: &[Message],
    tool_count: usize,
    tool_bytes: usize,
    context_limit: Option<u64>,
) -> Value {
    let mut system_bytes = 0;
    let mut user_bytes = 0;
    let mut result_bytes = 0;
    let mut history_bytes = 0;
    for (index, message) in messages.iter().enumerate() {
        let bytes = serde_json::to_vec(message).map_or(0, |bytes| bytes.len());
        match message.role.as_str() {
            "system" => system_bytes += bytes,
            "user" if index == 1 => user_bytes += bytes,
            "tool" => result_bytes += bytes,
            _ => history_bytes += bytes,
        }
    }
    let body_bytes = system_bytes + user_bytes + history_bytes + result_bytes + tool_bytes;
    json!({
        "messageCount": messages.len(),
        "toolCount": tool_count,
        "systemMessageBytes": system_bytes,
        "userBriefBytes": user_bytes,
        "historyMessageBytes": history_bytes,
        "toolResultMessageBytes": result_bytes,
        "toolSchemaBytes": tool_bytes,
        "estimatedInputTokens": body_bytes.div_ceil(4),
        "tokenEstimateMethod": "serializedComponentBytesDividedByFour",
        "configuredContextLimit": context_limit,
    })
}

pub(super) struct Attempt<'a> {
    pub(super) job: &'a Job,
    pub(super) policy: Policy,
    pub(super) deadline: Instant,
    pub(super) iteration: usize,
    pub(super) number: u8,
    pub(super) phase: Option<&'a str>,
    pub(super) agent: &'a AgentChoice,
    pub(super) context: &'a Value,
}

/// The short form kept in the run's event. `previous` is empty when the saved
/// fingerprints could not be read.
fn prompt_overview(
    previous: Option<Option<Value>>,
    saved: &Value,
    print: &PromptFingerprint,
) -> Value {
    let mut overview = json!({
        "representation": print.representation,
        "messages": print.messages.len(),
        "messageBytes": print.messages.iter().map(|p| p.bytes).sum::<usize>(),
    });
    let Some(previous) = previous else {
        overview["compared"] = json!("unavailable");
        return overview;
    };
    let Some(previous) = previous else {
        overview["compared"] = json!("firstRequest");
        return overview;
    };
    overview["previousRequestId"] = previous["requestId"].clone();
    let earlier = serde_json::from_value::<PromptFingerprint>(previous["fingerprint"].clone())
        .ok()
        .filter(|earlier| {
            earlier.representation == print.representation
                && previous["provider"] == saved["provider"]
                && previous["model"] == saved["model"]
        });
    let Some(earlier) = earlier else {
        overview["compared"] = json!("differentModelOrFormat");
        return overview;
    };
    overview["compared"] = json!("previousRequest");
    if let (Some(overview), Ok(Value::Object(comparison))) = (
        overview.as_object_mut(),
        serde_json::to_value(fingerprint::compare(&earlier, print)),
    ) {
        overview.extend(comparison);
    }
    overview
}

/// Report what Ollama measured. Missing cache counts do not imply a cache miss.
fn slow_prefill(report: &Value) -> Option<String> {
    let prefill = report["prefillNs"].as_u64()?;
    let input = report["inputTokens"].as_u64()?;
    let cached = report["cachedInputTokens"].as_u64()?;
    if prefill < 30_000_000_000 || input < 8_192 || cached > input / 10 {
        return None;
    }
    let seconds = prefill as f64 / 1e9;
    let decode = report["decodeNs"]
        .as_u64()
        .map_or_else(String::new, |ns| format!(", svar {:.0} s", ns as f64 / 1e9));
    Some(format!(
        "Ollama läste in {input} tokens på {seconds:.0} s ({cached} återanvända{decode})."
    ))
}

impl Attempt<'_> {
    /// The context window as each source describes it. This only observes: a
    /// failure or a slow source leaves values empty.
    async fn context_limits<P: LlmProvider>(&self, provider: &P) -> Option<ContextDescription> {
        let described = tokio::select! {
            biased;
            () = self.job.cancel.cancelled() => None,
            described = tokio::time::timeout(DESCRIBE_TIMEOUT, provider.describe_context()) => described.ok().flatten(),
        };
        let Some(limit) = self.policy.context_limit else {
            return described;
        };
        let mut described = described.unwrap_or_else(|| ContextDescription {
            model: self.agent.model.clone(),
            ..Default::default()
        });
        described.operator_reported =
            Some(ContextValue::now(limit, "JAINE_IMS_INFERENCE contextLimit"));
        Some(described)
    }

    pub(super) async fn ask<P: LlmProvider>(
        self,
        provider: &P,
        messages: &[Message],
        tools: &Value,
    ) -> Result<(Message, Trace), Failure<P::Error>> {
        let started = Instant::now();
        let started_at = store::now_ms();
        let trace = Trace {
            request_id: Uuid::new_v4(),
            epoch: self.job.epoch,
            iteration: self.iteration,
            attempt: self.number,
            truncated: false,
        };
        let activity = |kind, message, data| {
            self.job
                .store
                .activity(&self.job.run_id, self.job.epoch, kind, message, data)
        };
        let mut start = trace.fields();
        start["startedAt"] = json!(started_at);
        start["phase"] = json!(self.phase);
        start["context"] = json!({
            "systemDigest": self.context["systemDigest"],
            "toolDigest": self.context["toolDigest"],
        });
        if activity("provider.waiting", "Väntar på AI-modellen", start).is_err() {
            return Err(Failure::Cancelled);
        }

        let observed = Mutex::new(Observations::default());
        let changed = Notify::new();
        // Compared and saved as soon as the request is known, so that a restart
        // during the wait still compares with what was last sent.
        let record = |print: PromptFingerprint| {
            let saved = json!({
                "requestId": trace.request_id,
                "provider": self.agent.provider,
                "model": self.agent.model,
                "fingerprint": print,
            });
            let previous =
                self.job
                    .store
                    .swap_prompt_fingerprint(&self.job.run_id, self.job.epoch, &saved);
            let overview = prompt_overview(previous.ok(), &saved, &print);
            if crate::debuglog::enabled() {
                crate::debuglog::log(
                    "ims.prompt",
                    json!({
                        "runId": self.job.run_id,
                        "requestId": trace.request_id,
                        "overview": overview,
                        "fingerprint": print.logged(),
                    }),
                );
            }
            overview
        };
        let observe = |event| {
            let at = Instant::now();
            let status = {
                let mut facts = observed.lock().expect("inference observations");
                match event {
                    InferenceEvent::Prompt(print) => {
                        facts.prompt = Some(record(print));
                        None
                    }
                    InferenceEvent::RequestBody { bytes } => {
                        facts.request_bytes = Some(bytes);
                        None
                    }
                    InferenceEvent::ResponseHeaders => {
                        facts.headers_at = Some(at);
                        Some(("headersReceived", "AI-modellen svarar"))
                    }
                    InferenceEvent::ResponseData => {
                        facts.last_data_at = Some(at);
                        facts.first_data_at.get_or_insert(at);
                        if facts
                            .last_activity_event_at
                            .is_none_or(|last| at - last >= Duration::from_secs(5))
                        {
                            facts.last_activity_event_at = Some(at);
                            Some(("receiving", "Tar emot svar"))
                        } else {
                            None
                        }
                    }
                    InferenceEvent::Usage(usage) => {
                        facts.usage = Some(usage);
                        facts.usage_events += 1;
                        None
                    }
                }
            };
            if let Some((state, message)) = status {
                let mut data = trace.fields();
                data["state"] = json!(state);
                data["startedAt"] = json!(started_at);
                data["observedAt"] = json!(store::now_ms());
                let _ = activity("provider.activity", message, data);
            }
            changed.notify_one();
        };
        let result = {
            let call = provider.send_observed(
                messages,
                tools,
                self.deadline.saturating_duration_since(started),
                &observe,
            );
            tokio::pin!(call);
            loop {
                let (deadline, limit) = {
                    let facts = observed.lock().expect("inference observations");
                    let extra = match facts.last_data_at {
                        Some(at) => self
                            .policy
                            .idle_ms
                            .map(|ms| (at + Duration::from_millis(ms), "idle")),
                        None => self
                            .policy
                            .first_response_ms
                            .map(|ms| (started + Duration::from_millis(ms), "firstResponse")),
                    };
                    extra
                        .filter(|(deadline, _)| *deadline < self.deadline)
                        .unwrap_or((self.deadline, "total"))
                };
                tokio::select! {
                    biased;
                    () = self.job.cancel.cancelled() => break Err(Failure::Cancelled),
                    () = changed.notified() => continue,
                    () = tokio::time::sleep_until(deadline) => break Err(Failure::Deadline(limit)),
                    response = &mut call => break response.map_err(Failure::Provider),
                }
            }
        };
        let wall = started.elapsed();
        let limits = self.context_limits(provider).await;
        let mut facts = observed.lock().expect("inference observations");
        if facts.prompt.is_none() {
            // The adapter cannot show what it sends: measure JAIne's own messages.
            facts.prompt = Some(record(PromptFingerprint::of(
                "jaine messages",
                &json!({"messages": messages, "tools": tools}),
            )));
        }
        let usage = facts.usage.as_ref();
        let ms = |at: Option<Instant>| at.map(|at| at.duration_since(started).as_millis() as u64);
        let from_ns = |ns: Option<u64>| ns.map(|ns| ns as f64 / 1_000_000.0);
        let rate = |count: Option<u64>, ns: Option<u64>| {
            Some(count? as f64 / (ns.filter(|ns| *ns > 0)? as f64 / 1_000_000_000.0))
        };
        let mut terminal = trace.fields();
        let outcome = result
            .as_ref()
            .map_or_else(Failure::outcome, |_| "completed");
        terminal["outcome"] = json!(outcome);
        terminal["provider"] = json!(self.agent.provider);
        terminal["model"] = json!(self.agent.model);
        terminal["phase"] = json!(self.phase);
        terminal["context"] = self.context.clone();
        terminal["requestedEffort"] = self.context["requestedEffort"].clone();
        terminal["reportedEffort"] = json!(usage.and_then(|u| u.reported_effort.as_deref()));
        terminal["task"] = self.context["task"].clone();
        terminal["prompt"] = json!(facts.prompt);
        terminal["contextLimits"] = json!(limits);
        terminal["providerReported"] = json!(usage);
        terminal["providerUsageEvents"] = json!(facts.usage_events);
        terminal["measured"] = json!({
            "requestBodyBytes": facts.request_bytes,
            "wallMs": wall.as_millis() as u64,
            "responseHeadersMs": ms(facts.headers_at),
            "firstResponseDataMs": ms(facts.first_data_at),
        });
        if let Some(usage) = usage {
            // With a reported cache count, use uncached tokens for the reported prefill interval.
            let prefill_count = match usage.cached_input_tokens {
                Some(cached) => usage
                    .input_tokens
                    .and_then(|total| total.checked_sub(cached)),
                None => usage.input_tokens,
            };
            terminal["computed"] = json!({
                "prefillMs": from_ns(usage.prefill_ns),
                "decodeMs": from_ns(usage.decode_ns),
                "prefillTokensPerSecond": rate(prefill_count, usage.prefill_ns),
                "prefillTokenBasis": if usage.cached_input_tokens.is_some() { "reportedUncached" } else { "reportedInput" },
                "decodeTokensPerSecond": rate(usage.output_tokens, usage.decode_ns),
                "wallMinusProviderTotalMs": from_ns(usage.total_ns).map(|total| wall.as_secs_f64() * 1000.0 - total),
            });
        }
        let truncated = usage.is_some_and(|usage| usage.finish_reason.as_deref() == Some("length"));
        terminal["outputTruncated"] = json!(truncated);
        // A completed request teaches what its size costs. One that filled the whole
        // window may have been cut off and teaches nothing.
        if result.is_ok()
            && let Some(tokens) = usage.and_then(|usage| usage.input_tokens)
            && let Some(bytes) = self.context["requestBytes"].as_u64()
        {
            let filled = self.context["budget"]["limit"]
                .as_u64()
                .is_some_and(|limit| tokens >= limit - limit / 100 && tokens <= limit);
            if let Some(likely) = self.context["estimatedInputTokens"]
                .as_u64()
                .filter(|_| tokens > 0)
            {
                terminal["estimateErrorPercent"] =
                    json!(((likely as f64 - tokens as f64) / tokens as f64 * 100.0).round());
            }
            if !filled {
                let _ = self.job.store.add_token_sample(
                    &self.agent.provider,
                    &self.agent.model,
                    bytes,
                    tokens,
                );
            }
        }
        match &result {
            Err(Failure::Deadline(limit)) => terminal["limit"] = json!(limit),
            Err(Failure::Provider(error)) => {
                terminal["errorKind"] = json!(format!("{:?}", error.kind()));
                if let Some(detail) = error.detail() {
                    terminal["errorDetail"] = json!(detail);
                }
            }
            _ => {}
        }
        tracing::debug!(target: crate::timing::TARGET, run_id = %self.job.run_id, telemetry = %terminal, "IMS inference");
        let mut log = terminal.clone();
        log["runId"] = json!(self.job.run_id);
        crate::debuglog::log("ims.inference", log);
        let message = result
            .as_ref()
            .map_or_else(Failure::description, |_| "AI-modellen har svarat.".into());
        let slow_read = (result.is_ok() && self.agent.provider == "ollama")
            .then(|| slow_prefill(&terminal["providerReported"]))
            .flatten();
        if slow_read.is_some() {
            terminal["slowPrefill"] = json!(true);
        }
        let saved = activity(
            "provider.finished",
            slow_read.as_deref().unwrap_or(&message),
            terminal,
        );
        if saved.is_ok()
            && let Some(message) = slow_read.as_deref()
        {
            let _ = activity(
                "step.progress",
                message,
                json!({"requestId":trace.request_id,"phase":self.phase}),
            );
        }
        if saved.is_err() && result.is_ok() {
            return Err(Failure::Cancelled);
        }
        result.map(|reply| (reply, Trace { truncated, ..trace }))
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn ollama_slow_input_requires_measured_time_and_low_reuse() {
        let mut report = json!({"prefillNs": 65_000_000_000_u64,"decodeNs": 4_000_000_000_u64,
            "inputTokens":62_000,"cachedInputTokens":0});
        let message = slow_prefill(&report).unwrap();
        assert!(message.contains("65 s") && message.contains("svar 4 s"));
        report["cachedInputTokens"] = json!(60_000);
        assert!(slow_prefill(&report).is_none());
        report["cachedInputTokens"] = Value::Null;
        assert!(slow_prefill(&report).is_none());
    }

    use std::{future, path::PathBuf, sync::Arc};

    use super::*;
    use crate::ims_run::{
        Command, CommandKind,
        engine::{Cancel, Mode},
    };

    enum Mock {
        Silent,
        StalledAfterData,
        Success,
    }

    #[derive(Debug)]
    struct MockError;

    impl std::fmt::Display for MockError {
        fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            out.write_str("mock error")
        }
    }

    impl ProviderError for MockError {
        fn kind(&self) -> ProviderErrorKind {
            ProviderErrorKind::Authentication
        }
    }

    impl LlmProvider for Mock {
        type Error = MockError;

        async fn list_models(&self) -> Result<Vec<String>, Self::Error> {
            Ok(vec![])
        }

        async fn send(&self, _: &[Message], _: &Value) -> Result<Message, Self::Error> {
            future::pending().await
        }

        async fn send_observed(
            &self,
            _: &[Message],
            _: &Value,
            _: Duration,
            observe: &crate::provider::InferenceObserver<'_>,
        ) -> Result<Message, Self::Error> {
            observe(InferenceEvent::RequestBody { bytes: 42 });
            if matches!(self, Self::StalledAfterData) {
                observe(InferenceEvent::ResponseHeaders);
                observe(InferenceEvent::ResponseData);
            }
            if matches!(self, Self::Success) {
                observe(InferenceEvent::ResponseData);
                observe(InferenceEvent::Usage(InferenceUsage {
                    total_ns: Some(5_000_000),
                    prefill_ns: Some(2_000_000),
                    decode_ns: Some(1_000_000),
                    input_tokens: Some(6),
                    cached_input_tokens: Some(2),
                    output_tokens: Some(3),
                    ..Default::default()
                }));
                return Ok(Message::new("assistant", "klart"));
            }
            future::pending().await
        }
    }

    fn choice() -> AgentChoice {
        AgentChoice {
            provider: "ollama".into(),
            model: "test".into(),
            reasoning_effort: None,
            reasoning_by_phase: Default::default(),
        }
    }

    fn job() -> Job {
        let store = Arc::new(store::Store::open_memory());
        let (run, _) = store
            .create_run("project", "key", "manifest", "v1", &choice())
            .unwrap();
        let epoch = store.claim(&run.run_id).unwrap();
        Job {
            store,
            data: PathBuf::new(),
            run_id: run.run_id,
            epoch,
            mode: Mode::Fresh,
            cancel: Arc::new(Cancel::default()),
        }
    }

    fn attempt<'a>(
        job: &'a Job,
        agent: &'a AgentChoice,
        context: &'a Value,
        policy: Policy,
    ) -> Attempt<'a> {
        Attempt {
            job,
            agent,
            context,
            iteration: 1,
            number: 1,
            phase: Some("inventory"),
            policy,
            deadline: Instant::now() + Duration::from_secs(2),
        }
    }

    #[test]
    fn policy_combines_provider_and_model_defaults_and_rejects_bad_values() {
        let policy = Policy::parse(
            r#"{"ollama":{"defaults":{"totalMs":900000,"firstResponseMs":500000},"models":{"test":{"firstResponseMs":400000,"contextLimit":65536}}}}"#,
            &choice(),
        ).unwrap();
        assert_eq!(policy.total_ms, Some(900000));
        assert_eq!(policy.first_response_ms, Some(400000));
        assert_eq!(policy.context_limit, Some(65536));
        assert!(Policy::parse(r#"{"ollama":{"defaults":{"totalMs":0}}}"#, &choice()).is_err());
        assert!(
            Policy::parse(
                r#"{"ollama":{"defaults":{"fristResponseMs":300000}}}"#,
                &choice()
            )
            .is_err()
        );
    }

    #[tokio::test]
    async fn measured_and_reported_values_are_correlated_without_changing_revision() {
        let job = job();
        let before = job.store.view(&job.run_id).unwrap().unwrap().revision;
        let messages = [
            Message::new("system", "Översikt"),
            Message::new("user", "Ärende"),
        ];
        let context = composition(&messages, 0, 2, None);
        let (message, trace) = attempt(&job, &choice(), &context, Policy::default())
            .ask(&Mock::Success, &messages, &json!([]))
            .await
            .ok()
            .unwrap();
        assert_eq!(message.content, "klart");
        assert!(context["systemMessageBytes"].as_u64().unwrap() > 8);
        let events = job.store.events_after(&job.run_id, 0, 50).unwrap().events;
        let start = events
            .iter()
            .find(|event| event.kind == "provider.waiting")
            .unwrap();
        let finish = events.last().unwrap();
        assert_eq!(finish.kind, "provider.finished");
        assert_eq!(start.data["requestId"], trace.fields()["requestId"]);
        assert_eq!(start.data["requestId"], finish.data["requestId"]);
        assert_eq!(finish.data["measured"]["requestBodyBytes"], 42);
        assert_eq!(finish.data["computed"]["prefillTokensPerSecond"], 2000.0);
        assert_eq!(finish.data["computed"]["decodeTokensPerSecond"], 3000.0);
        let view = job.store.view(&job.run_id).unwrap().unwrap();
        assert_eq!(view.revision, before);
        assert!(view.active_inference.is_none());
    }

    #[tokio::test]
    async fn first_response_idle_and_total_deadlines_are_distinct() {
        for (provider, policy, expected) in [
            (
                Mock::Silent,
                Policy {
                    first_response_ms: Some(10),
                    ..Default::default()
                },
                "firstResponse",
            ),
            (
                Mock::StalledAfterData,
                Policy {
                    idle_ms: Some(10),
                    ..Default::default()
                },
                "idle",
            ),
            (Mock::Silent, Policy::default(), "total"),
        ] {
            let job = job();
            let agent = choice();
            let context = json!({});
            let mut request = attempt(&job, &agent, &context, policy);
            if expected == "total" {
                request.deadline = Instant::now() + Duration::from_millis(10);
            }
            let failure = request.ask(&provider, &[], &json!([])).await;
            assert!(matches!(failure, Err(Failure::Deadline(reason)) if reason == expected));
            let events = job.store.events_after(&job.run_id, 0, 50).unwrap().events;
            assert_eq!(events.last().unwrap().data["outcome"], "timedOut");
            assert_eq!(events.last().unwrap().data["limit"], expected);
        }
    }

    #[tokio::test]
    async fn stop_retires_the_attempt_and_prevents_a_second_terminal_event() {
        let job = job();
        let agent = choice();
        let context = json!({});
        let tools = json!([]);
        let provider = Mock::StalledAfterData;
        let waiting =
            attempt(&job, &agent, &context, Policy::default()).ask(&provider, &[], &tools);
        tokio::pin!(waiting);
        tokio::select! {
            biased;
            _ = &mut waiting => panic!("provider should still be waiting"),
            () = tokio::task::yield_now() => {}
        }
        let view = job.store.view(&job.run_id).unwrap().unwrap();
        assert_eq!(view.active_inference.unwrap()["state"], "receiving");
        job.store
            .command(
                &job.run_id,
                &Command {
                    command: CommandKind::Stop,
                    idempotency_key: "stop".into(),
                    expected_revision: view.revision,
                    decision_id: None,
                    checkpoint_id: None,
                    note: None,
                    repository_id: None,
                },
            )
            .unwrap();
        job.cancel.cancel();
        assert!(matches!(waiting.await, Err(Failure::Cancelled)));
        assert!(
            job.store
                .view(&job.run_id)
                .unwrap()
                .unwrap()
                .active_inference
                .is_none()
        );
        let events = job.store.events_after(&job.run_id, 0, 50).unwrap().events;
        let terminal: Vec<_> = events
            .iter()
            .filter(|event| event.kind == "provider.finished")
            .collect();
        assert_eq!(terminal.len(), 1);
        assert_eq!(terminal[0].data["outcome"], "cancelled");
    }

    #[test]
    fn replay_of_the_same_accepted_tool_call_cannot_send_a_second_write() {
        use crate::ims_run::{
            DecisionRequest, ToolClass,
            store::{OpIntent, OpResult},
        };

        let job = job();
        let repo = Uuid::new_v4().to_string();
        let decision = job
            .store
            .request_decision(
                &job.run_id,
                job.epoch,
                &DecisionRequest {
                    title: "Bygg".into(),
                    summary: "Skriv i målrepot".into(),
                    repository_id: Some(repo.clone()),
                    evidence: vec![],
                    classes: vec![ToolClass::Create],
                    area: None,
                    new_repository: None,
                    languages: vec![],
                    options: Vec::new(),
                },
            )
            .unwrap();
        let current = job.store.view(&job.run_id).unwrap().unwrap();
        job.store
            .command(
                &job.run_id,
                &Command {
                    command: CommandKind::Approve,
                    idempotency_key: "approve".into(),
                    expected_revision: current.revision,
                    decision_id: Some(decision.decision_id),
                    repository_id: Some(repo.clone()),
                    checkpoint_id: None,
                    note: None,
                },
            )
            .unwrap();
        let epoch = job.store.current_epoch(&job.run_id).unwrap();
        let trace = Trace {
            request_id: Uuid::new_v4(),
            epoch,
            iteration: 1,
            attempt: 1,
            truncated: false,
        };
        let call = trace.tool();
        let intent = OpIntent {
            tool: "create_process_model".into(),
            class: ToolClass::Create,
            repository_id: repo,
            target: None,
            args_digest: "digest".into(),
            summary: "create".into(),
            args: json!({}),
        };
        let op = job
            .store
            .begin_operation_traced(&job.run_id, epoch, &intent, Some(call))
            .unwrap();
        job.store
            .finish_operation(&job.run_id, &op, OpResult::Succeeded, json!({}))
            .unwrap();
        assert!(
            job.store
                .begin_operation_traced(&job.run_id, epoch, &intent, Some(call))
                .is_err()
        );
        let next = job
            .store
            .begin_operation_traced(&job.run_id, epoch, &intent, Some(trace.tool()))
            .unwrap();
        assert_ne!(op, next);
    }

    async fn sent(job: &Job, messages: &[Message], policy: Policy) -> Value {
        let (agent, context) = (choice(), json!({}));
        attempt(job, &agent, &context, policy)
            .ask(&Mock::Success, messages, &json!([]))
            .await
            .ok()
            .expect("diagnostics never fail a request");
        let events = job.store.events_after(&job.run_id, 0, 500).unwrap().events;
        events.last().unwrap().data.clone()
    }

    #[tokio::test]
    async fn each_request_is_compared_with_the_run_s_previous_one() {
        let job = job();
        let mut messages = vec![
            Message::new("system", "regler"),
            Message::new("user", "läge ett"),
        ];
        let first = sent(&job, &messages, Policy::default()).await;
        assert_eq!(first["prompt"]["compared"], "firstRequest");
        assert_eq!(first["prompt"]["representation"], "jaine messages");
        assert_eq!(first["contextLimits"], Value::Null);

        // A retry sends the same request.
        let retry = sent(&job, &messages, Policy::default()).await;
        assert_eq!(retry["prompt"]["previousRequestId"], first["requestId"]);
        assert_eq!(retry["prompt"]["commonPrefixMessages"], 2);
        assert_eq!(retry["prompt"]["firstDifference"], Value::Null);

        // A new worker for the same run still has the earlier fingerprints.
        let restarted = Job {
            cancel: Arc::new(Cancel::default()),
            store: job.store.clone(),
            run_id: job.run_id.clone(),
            data: PathBuf::new(),
            epoch: job.epoch,
            mode: Mode::Continue,
        };
        messages[1] = Message::new("user", "läge två");
        let changed = sent(
            &restarted,
            &messages,
            Policy {
                context_limit: Some(65536),
                ..Default::default()
            },
        )
        .await;
        assert_eq!(changed["prompt"]["previousRequestId"], retry["requestId"]);
        assert_eq!(changed["prompt"]["commonPrefixMessages"], 1);
        assert_eq!(changed["prompt"]["firstDifference"]["index"], 1);
        assert_eq!(
            changed["contextLimits"]["operatorReported"]["tokens"],
            65536
        );
        assert_eq!(changed["contextLimits"]["verifiedEffective"], Value::Null);
        assert!(!changed.to_string().contains("läge"));
    }

    #[tokio::test]
    async fn runs_are_compared_apart_and_a_stale_worker_changes_nothing() {
        let one = job();
        let (run, _) = one
            .store
            .create_run("other", "other-key", "manifest", "v1", &choice())
            .unwrap();
        let epoch = one.store.claim(&run.run_id).unwrap();
        let two = Job {
            cancel: Arc::new(Cancel::default()),
            store: one.store.clone(),
            run_id: run.run_id,
            data: PathBuf::new(),
            epoch,
            mode: Mode::Fresh,
        };
        let messages = [Message::new("user", "samma")];
        let first = sent(&one, &messages, Policy::default()).await;
        assert_eq!(
            sent(&two, &messages, Policy::default()).await["prompt"]["compared"],
            "firstRequest"
        );
        let stale = one
            .store
            .swap_prompt_fingerprint(&one.run_id, one.epoch - 1, &json!({}));
        assert!(stale.is_err());
        assert_eq!(
            sent(&one, &messages, Policy::default()).await["prompt"]["previousRequestId"],
            first["requestId"]
        );
    }

    #[test]
    fn another_model_or_unreadable_history_is_not_compared() {
        let print = PromptFingerprint::of("test", &json!({"messages": [], "tools": []}));
        let saved = |model: &str| json!({"requestId": "a", "provider": "ollama", "model": model, "fingerprint": print});
        let compared =
            |previous| prompt_overview(previous, &saved("m"), &print)["compared"].clone();
        assert_eq!(compared(Some(Some(saved("m")))), "previousRequest");
        assert_eq!(compared(Some(Some(saved("n")))), "differentModelOrFormat");
        assert_eq!(
            compared(Some(Some(json!({"fingerprint": "trasig"})))),
            "differentModelOrFormat"
        );
        assert_eq!(compared(None), "unavailable");
    }

    /// Reads from and writes to a running Ollama. Load nothing else while it runs.
    #[tokio::test]
    #[ignore = "needs a local Ollama and JAINE_TEST_OLLAMA_MODEL"]
    async fn live_ollama_reports_context_sources_and_prompt_prefix() {
        let model = std::env::var("JAINE_TEST_OLLAMA_MODEL").expect("JAINE_TEST_OLLAMA_MODEL");
        let mut config =
            crate::integration_tests::test_config("http://127.0.0.1:1", 120_000, true, 1);
        config.ollama_base_url = "http://127.0.0.1:11434".into();
        config.ollama_model = model.clone();
        // Thinking off keeps the replies short.
        let provider = crate::ollama::OllamaClient::new(&config)
            .unwrap()
            .with_thinking(Some("off"));
        let job = job();
        let agent = AgentChoice {
            provider: "ollama".into(),
            model,
            reasoning_effort: None,
            reasoning_by_phase: Default::default(),
        };
        let filler = "En syntetisk rad om en påhittad process. ".repeat(200);
        let mut messages = vec![
            Message::new("system", format!("Svara med ett ord. {filler}")),
            Message::new("user", "Säg klart."),
        ];
        for step in 0..3 {
            if step == 1 {
                messages.push(Message::new("assistant", "klart"));
                messages.push(Message::new("user", "Säg klart igen."));
            }
            if step == 2 {
                messages[1] = Message::new("user", "Säg start.");
            }
            let context = json!({});
            let mut request = attempt(&job, &agent, &context, Policy::default());
            request.deadline = Instant::now() + Duration::from_secs(120);
            request
                .ask(&provider, &messages, &json!([]))
                .await
                .ok()
                .expect("reply");
            let events = job.store.events_after(&job.run_id, 0, 500).unwrap().events;
            let data = &events.last().unwrap().data;
            println!(
                "{}",
                json!({"prompt": data["prompt"], "contextLimits": data["contextLimits"],
                "providerReported": data["providerReported"], "measured": data["measured"]})
            );
        }
    }
}
