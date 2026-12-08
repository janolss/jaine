//! The context budget: what a request is likely to cost in tokens, what fits within the
//! limit the provider is configured with, and what to take out of the history when it
//! does not. The limit comes from the provider; JAIne sets none of its own.

use serde_json::{Value, json};

use crate::provider::Message;

/// Room kept for the model's reply, and the most one reply may be.
pub(super) const REPLY_TOKENS: u64 = 4000;
/// Bytes per token before anything is known about a model.
const LIKELY_BYTES_PER_TOKEN: f64 = 3.0;
const CAUTIOUS_BYTES_PER_TOKEN: f64 = 2.4;
/// Messages at the end of the history that are never shortened.
const KEEP_RECENT: usize = 6;
/// Tool results shorter than this are not worth taking out.
const WORTH_MOVING: usize = 600;
/// Used only when the limit is unknown.
const UNKNOWN_LIMIT_BYTES: usize = 600_000;

#[derive(Clone, Copy, Debug)]
pub(super) struct Estimate {
    pub(super) likely: u64,
    pub(super) cautious: u64,
    pub(super) calibrated: bool,
}

/// Tokens per byte seen for one provider and model, newest first.
pub(super) struct Calibration {
    ratios: Vec<f64>,
}

impl Calibration {
    /// `samples` are (request bytes, input tokens the provider reported).
    pub(super) fn from(samples: &[(u64, u64)]) -> Self {
        let mut ratios: Vec<f64> = samples
            .iter()
            .filter(|(bytes, tokens)| *bytes > 0 && *tokens > 0)
            .map(|(bytes, tokens)| *tokens as f64 / *bytes as f64)
            .collect();
        ratios.sort_by(f64::total_cmp);
        Self { ratios }
    }

    pub(super) fn estimate(&self, bytes: usize) -> Estimate {
        let tokens = |ratio: f64| (bytes as f64 * ratio).ceil() as u64;
        let Some(highest) = self.ratios.last() else {
            return Estimate {
                likely: tokens(1.0 / LIKELY_BYTES_PER_TOKEN),
                cautious: tokens(1.0 / CAUTIOUS_BYTES_PER_TOKEN),
                calibrated: false,
            };
        };
        Estimate {
            likely: tokens(self.ratios[self.ratios.len() / 2]),
            cautious: tokens(*highest),
            calibrated: true,
        }
    }
}

/// What the input may cost within `limit`. The margin is smaller once the estimate
/// rests on what the provider has counted before.
pub(super) fn input_budget(limit: u64, calibrated: bool) -> u64 {
    let margin = if calibrated { limit / 50 } else { limit / 10 };
    limit.saturating_sub(REPLY_TOKENS + margin)
}

/// A tool result taken out of the history, to be kept for reading again.
pub(super) struct Moved {
    pub(super) id: String,
    pub(super) tool: String,
    pub(super) content: String,
}

pub(super) fn bytes_of(messages: &[Message], tool_bytes: usize) -> usize {
    tool_bytes + messages.iter().map(|m| serde_json::to_vec(m).map_or(0, |b| b.len())).sum::<usize>()
}

/// Replaces older tool results with references until the history is within its target:
/// four fifths of the budget, so that it is not done again at once. Calls and their
/// answers stay paired; only the answer's text changes. Returns what was taken out.
pub(super) fn reduce(
    messages: &mut [Message],
    tool_bytes: usize,
    calibration: &Calibration,
    limit: Option<u64>,
) -> Vec<Moved> {
    let bytes = bytes_of(messages, tool_bytes);
    // How many bytes have to go, if any.
    let mut excess = match limit {
        Some(limit) => {
            let estimate = calibration.estimate(bytes);
            let budget = input_budget(limit, estimate.calibrated);
            if estimate.cautious <= budget {
                return Vec::new();
            }
            let per_byte = estimate.cautious as f64 / bytes.max(1) as f64;
            bytes.saturating_sub((budget as f64 * 0.8 / per_byte) as usize)
        }
        None if bytes > UNKNOWN_LIMIT_BYTES => bytes - UNKNOWN_LIMIT_BYTES * 4 / 5,
        None => return Vec::new(),
    };
    let end = messages.len().saturating_sub(KEEP_RECENT);
    let mut moved = Vec::new();
    for message in messages.iter_mut().take(end) {
        if excess == 0 {
            break;
        }
        if message.role != "tool" || message.content.len() <= WORTH_MOVING {
            continue;
        }
        let id = uuid::Uuid::new_v4().to_string();
        let tool = message.tool_name.clone().unwrap_or_default();
        let reference = format!(
            "[The earlier result of {tool} was left out to fit the context. Read it with ims_read_result id={id} if you need it.]"
        );
        let content = std::mem::replace(&mut message.content, reference);
        excess = excess.saturating_sub(content.len().saturating_sub(message.content.len()));
        moved.push(Moved { id, tool, content });
    }
    moved
}

/// What the run records about a request's budget.
pub(super) fn report(estimate: Estimate, limit: Option<u64>) -> Value {
    let budget = limit.map(|limit| input_budget(limit, estimate.calibrated));
    json!({
        "limit": limit,
        "inputBudget": budget,
        "replyReserve": REPLY_TOKENS,
        "likelyTokens": estimate.likely,
        "cautiousTokens": estimate.cautious,
        "calibrated": estimate.calibrated,
        "overBudget": budget.map(|budget| estimate.cautious > budget),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counted_requests_replace_the_rule_of_thumb() {
        let cold = Calibration::from(&[]).estimate(2400);
        assert_eq!((cold.likely, cold.cautious, cold.calibrated), (800, 1000, false));
        let known = Calibration::from(&[(1000, 380), (1000, 400), (1000, 390)]).estimate(10_000);
        assert_eq!((known.likely, known.cautious, known.calibrated), (3900, 4000, true));
        assert_eq!(input_budget(65_536, true), 65_536 - 4000 - 1310);
        assert_eq!(input_budget(65_536, false), 65_536 - 4000 - 6553);
    }

    #[test]
    fn older_results_leave_the_history_only_when_it_does_not_fit() {
        let mut messages = vec![Message::new("system", "s"), Message::new("user", "brief")];
        for number in 0..10 {
            let mut message = Message::new("tool", format!("{number}:{}", "x".repeat(3000)));
            message.tool_name = Some("ims_source_read".into());
            messages.push(message);
        }
        let calibration = Calibration::from(&[(1000, 400)]);
        assert!(reduce(&mut messages, 0, &calibration, Some(65_536)).is_empty());
        let moved = reduce(&mut messages, 0, &calibration, Some(14_000));
        assert!(!moved.is_empty());
        assert!(moved[0].content.starts_with("0:"), "the oldest goes first");
        assert!(messages[2].content.contains(&moved[0].id));
        assert_eq!(messages.len(), 12);
        let kept = &messages[messages.len() - KEEP_RECENT..];
        assert!(kept.iter().all(|m| m.content.len() > 3000));
        assert!(reduce(&mut messages, 0, &calibration, None).is_empty());
    }
}
