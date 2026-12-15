//! Measurements belong to a single chat turn, including across approval pauses.
//! Only provider calls are timed. No messages, tool arguments or raw events are kept.
use crate::{chat::ChatResponse, provider::InferenceUsage, sessions::TurnRole};
use serde::{Deserialize, Serialize};
use std::{
    future::Future,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ChatTurnStats {
    provider: String,
    model: String,
    model_calls: usize,
    tool_calls: usize,
    model_time_ms: u64,
    usage: InferenceUsage,
    used_tokens: Option<u64>,
    window_tokens: Option<u64>,
    estimated: bool,
}

impl ChatTurnStats {
    fn add(
        &mut self,
        elapsed: Duration,
        mut sample: InferenceUsage,
        used: Option<u64>,
        window: Option<u64>,
    ) {
        self.model_time_ms = self
            .model_time_ms
            .saturating_add(elapsed.as_millis() as u64);
        self.window_tokens = window.filter(|v| *v > 0).or(self.window_tokens);
        self.estimated = used.is_none();
        self.used_tokens = used.or_else(|| sample.input_tokens?.checked_add(sample.output_tokens?));
        if self.model_calls > 0 {
            let prev = &self.usage;
            // Do not display a partial count as a total.
            macro_rules! sum {
                ($($field:ident),*) => { $(sample.$field = prev.$field.zip(sample.$field).and_then(|(a,b)| a.checked_add(b));)* };
            }
            sum!(
                input_tokens,
                cached_input_tokens,
                cache_write_tokens,
                output_tokens,
                reasoning_tokens,
                request_body_bytes,
                total_ns,
                load_ns,
                prefill_ns,
                decode_ns
            );
            sample.cost = prev
                .cost
                .zip(sample.cost)
                .map(|(a, b)| a + b)
                .filter(|v| v.is_finite());
            sample.nano_aiu = prev
                .nano_aiu
                .zip(sample.nano_aiu)
                .map(|(a, b)| a + b)
                .filter(|v| v.is_finite());
            sample.first_token_ms = prev.first_token_ms.or(sample.first_token_ms);
        }
        self.model_calls += 1;
        self.usage = sample;
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Default)]
struct Turn {
    sent: u64,
    finished: Option<u64>,
    request_bytes: Option<u64>,
    stats: ChatTurnStats,
}
tokio::task_local! { static TURN: Arc<Mutex<Turn>>; }

pub(crate) struct Response {
    pub chat: ChatResponse,
    pub sent_at: u64,
    pub created_at: u64,
    pub stats: Option<ChatTurnStats>,
}

pub(crate) fn capture(work: impl Future<Output = ChatResponse>) -> impl Future<Output = Response> {
    capture_inner(Box::pin(work))
}
async fn capture_inner(work: impl Future<Output = ChatResponse>) -> Response {
    let state = Arc::new(Mutex::new(Turn {
        sent: now(),
        ..Default::default()
    }));
    let chat = TURN.scope(state.clone(), work).await;
    let turn = state.lock().unwrap_or_else(|e| e.into_inner());
    Response {
        chat,
        sent_at: turn.sent,
        created_at: turn.finished.unwrap_or_else(now),
        stats: (turn.stats.model_calls > 0).then(|| turn.stats.clone()),
    }
}

// Provider workers run in a separate Tokio task. Carry only this turn's recorder.
pub(crate) fn worker<F: Future>(work: F) -> impl Future<Output = F::Output> {
    let work = Box::pin(work);
    let recorder = TURN.try_with(Arc::clone).ok();
    async move {
        match recorder {
            Some(state) => TURN.scope(state, work).await,
            None => work.await,
        }
    }
}

fn update<T>(f: impl FnOnce(&mut Turn) -> T) -> Option<T> {
    TURN.try_with(|s| f(&mut s.lock().unwrap_or_else(|e| e.into_inner())))
        .ok()
}

pub(crate) fn select(provider: &str, model: &str) {
    update(|t| {
        t.stats.provider = provider.to_owned();
        t.stats.model = model.to_owned();
    });
}

pub(crate) fn request_bytes(bytes: usize) {
    update(|t| t.request_bytes = Some(bytes as u64));
}

pub(crate) fn active() -> bool {
    TURN.try_with(|_| ()).is_ok()
}

pub(crate) fn needs_window() -> bool {
    update(|t| t.stats.model_calls == 0).unwrap_or(false)
}

pub(crate) fn record(
    elapsed: Duration,
    usage: InferenceUsage,
    used: Option<u64>,
    window: Option<u64>,
) {
    update(|t| {
        let mut usage = usage;
        usage.request_body_bytes = usage.request_body_bytes.or(t.request_bytes.take());
        t.stats.add(elapsed, usage, used, window);
    });
}

pub(crate) fn tools(count: usize) {
    update(|t| t.stats.tool_calls = count);
}

pub(crate) fn metadata(role: &TurnRole) -> (Option<u64>, Option<ChatTurnStats>) {
    update(|t| match role {
        TurnRole::User => (Some(t.sent), None),
        TurnRole::Assistant => {
            t.finished = Some(now());
            (
                t.finished,
                (t.stats.model_calls > 0).then(|| t.stats.clone()),
            )
        }
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sums_calls_but_context_is_only_the_last_call() {
        let mut stats = ChatTurnStats::default();
        for n in [10, 20] {
            stats.add(
                Duration::from_millis(n),
                InferenceUsage {
                    input_tokens: Some(n),
                    cached_input_tokens: Some(5),
                    output_tokens: Some(4),
                    cost: Some(0.5),
                    first_token_ms: Some(n as f64),
                    decode_ns: Some(n * 1000),
                    prefill_ns: (n == 10).then_some(900),
                    ..Default::default()
                },
                None,
                Some(100),
            );
        }
        assert_eq!(stats.model_calls, 2);
        assert_eq!(stats.usage.input_tokens, Some(30));
        assert_eq!(stats.usage.cached_input_tokens, Some(10));
        assert_eq!(stats.usage.cost, Some(1.0));
        assert_eq!(stats.usage.decode_ns, Some(30000));
        assert_eq!(stats.usage.prefill_ns, None);
        assert_eq!(stats.usage.first_token_ms, Some(10.));
        assert_eq!(stats.model_time_ms, 30);
        assert_eq!(stats.used_tokens, Some(24));
        assert!(stats.estimated);
    }
}
