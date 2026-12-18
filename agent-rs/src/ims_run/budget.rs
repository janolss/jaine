//! The context budget: what a request is likely to cost in tokens, what fits within the
//! limit the provider is configured with, and what to take out of the history when it
//! does not. The limit comes from the provider; JAIne sets none of its own.

use serde_json::{Value, json};

use crate::provider::Message;

/// Room kept for the model's reply, and the most one reply may be.
pub(super) const REPLY_TOKENS: u64 = 8000;
/// Bytes per token before anything is known about a model.
const LIKELY_BYTES_PER_TOKEN: f64 = 3.0;
const CAUTIOUS_BYTES_PER_TOKEN: f64 = 2.4;
/// The latest turn is never shortened; older messages are kept with it up to this
/// many, and only while they are small.
const KEEP_RECENT: usize = 6;
const KEEP_RECENT_BYTES: usize = 12_000;
/// What a reduction aims at, as a share of the budget. It costs the provider's prompt
/// cache, so it makes room for a long stretch of work.
const TARGET: f64 = 0.65;
/// Call arguments longer than this can be taken out too.
const LARGE_ARGUMENT: usize = 1500;
/// How many of the newest counted requests the estimate rests on.
const RECENT_SAMPLES: usize = 8;
/// Tool results shorter than this are not worth taking out.
const WORTH_MOVING: usize = 600;
const LEFT_OUT: &str = "[Left out to fit the context:";
const SOURCE_READ: &str = "ims_source_read";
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
        // Old extremes do not describe what the history holds now.
        let mut ratios: Vec<f64> = samples
            .iter()
            .filter(|(bytes, tokens)| *bytes > 0 && *tokens > 0)
            .take(RECENT_SAMPLES)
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

// Leave room for the tool envelope and guidance. When history already fills
// the window, provide one small page and let the usual history reduction run.
pub(super) fn inventory_budget(
    bytes: usize,
    calibration: &Calibration,
    limit: Option<u64>,
) -> usize {
    let mut lo = 0;
    let mut hi: usize = 96_000;
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        let size = bytes + mid + 2048;
        if needs_reduction(size, calibration.estimate(size), limit) {
            hi = mid - 1;
        } else {
            lo = mid;
        }
    }
    lo.max(2048)
}

pub(super) fn needs_reduction(bytes: usize, estimate: Estimate, limit: Option<u64>) -> bool {
    match limit {
        Some(limit) => estimate.cautious > input_budget(limit, estimate.calibrated),
        None => bytes > UNKNOWN_LIMIT_BYTES,
    }
}

/// Something taken out of the history. It is kept, and what can be needed again has a
/// reference in its place.
pub(super) struct Moved {
    pub(super) id: String,
    pub(super) tool: String,
    pub(super) content: String,
}

#[derive(Default)]
pub(super) struct Reduction {
    /// Everything taken out, to be stored.
    pub(super) moved: Vec<Moved>,
    pub(super) results: usize,
    pub(super) reasoning: usize,
    pub(super) arguments: usize,
}

impl Reduction {
    /// Adds what a later reduction took out.
    pub(super) fn add(&mut self, other: Reduction) {
        self.moved.extend(other.moved);
        self.results += other.results;
        self.reasoning += other.reasoning;
        self.arguments += other.arguments;
    }

    fn keep(&mut self, tool: &str, content: String) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        self.moved.push(Moved {
            id: id.clone(),
            tool: tool.to_owned(),
            content,
        });
        id
    }
}

pub(super) fn bytes_of(messages: &[Message], tool_bytes: usize) -> usize {
    tool_bytes
        + messages
            .iter()
            .map(|m| serde_json::to_vec(m).map_or(0, |b| b.len()))
            .sum::<usize>()
}

/// How far a reduction goes. The second kind is for a history that still does not fit
/// after the first.
#[derive(Clone, Copy)]
struct Reach {
    keep_recent: usize,
    keep_recent_bytes: usize,
    worth_moving: usize,
    large_argument: usize,
    target: f64,
}

const NORMAL: Reach = Reach {
    keep_recent: KEEP_RECENT,
    keep_recent_bytes: KEEP_RECENT_BYTES,
    worth_moving: WORTH_MOVING,
    large_argument: LARGE_ARGUMENT,
    target: TARGET,
};
const HARD: Reach = Reach {
    keep_recent: 2,
    keep_recent_bytes: 6_000,
    worth_moving: 200,
    large_argument: 400,
    target: 0.5,
};

/// Where the part of the history that is left as it is begins.
fn kept_from(messages: &[Message], reach: Reach) -> usize {
    let len = messages.len();
    let mut from = messages
        .iter()
        .rposition(|m| m.role == "assistant")
        .unwrap_or(len.saturating_sub(1));
    let mut size = bytes_of(&messages[from..], 0);
    while from > 0 && len - from < reach.keep_recent {
        size += bytes_of(&messages[from - 1..from], 0);
        if size > reach.keep_recent_bytes {
            break;
        }
        from -= 1;
    }
    from
}

/// Whether the model sent a placeholder back as if it were the text itself.
pub(super) fn repeats_placeholder(value: &Value) -> bool {
    match value {
        Value::String(text) => text.contains(LEFT_OUT),
        Value::Array(items) => items.iter().any(repeats_placeholder),
        Value::Object(fields) => fields.values().any(repeats_placeholder),
        _ => false,
    }
}

/// What stands where a result was. A source is named, so that it is not taken for unread
/// or missing later.
fn left_out_result(tool: &str, content: &str, id: &str) -> String {
    let source = (tool == SOURCE_READ)
        .then(|| serde_json::from_str::<Value>(content).ok())
        .flatten()
        .and_then(|read| {
            Some((
                read["name"].as_str()?.to_owned(),
                read["offset"].as_u64()?,
                read["nextOffset"].as_u64(),
                read["hasMore"].as_bool().unwrap_or(false),
            ))
        });
    match source {
        Some((name, offset, next, more)) => {
            let onward = match next.filter(|_| more) {
                Some(next) => format!(
                    " The source continues at offset {next}: continue there, not from offset 0, and write down what you need from each page in your notes before you read the next."
                ),
                None => " That was the end of the source.".to_owned(),
            };
            format!(
                "{LEFT_OUT} you read the source {} from offset {offset}.{onward} Read this page again with ims_read_result id={id} if you need it.]",
                json!(name)
            )
        }
        None => format!(
            "{LEFT_OUT} result of {tool}. Read it with ims_read_result id={id} if you need it.]"
        ),
    }
}

/// Makes room when the request no longer fits: earlier reasoning goes first, then older
/// tool results oldest first, then large arguments of older calls, until the history is
/// within its target. Calls and their answers stay paired.
pub(super) fn reduce(
    messages: &mut [Message],
    tool_bytes: usize,
    calibration: &Calibration,
    limit: Option<u64>,
) -> Reduction {
    reduce_to(messages, tool_bytes, calibration, limit, NORMAL)
}

/// The same when the request still does not fit after `reduce`: older results of any
/// size, and recent ones too, go before the request is sent over the limit.
pub(super) fn reduce_hard(
    messages: &mut [Message],
    tool_bytes: usize,
    calibration: &Calibration,
    limit: Option<u64>,
) -> Reduction {
    reduce_to(messages, tool_bytes, calibration, limit, HARD)
}

fn reduce_to(
    messages: &mut [Message],
    tool_bytes: usize,
    calibration: &Calibration,
    limit: Option<u64>,
    reach: Reach,
) -> Reduction {
    let mut done = Reduction::default();
    let bytes = bytes_of(messages, tool_bytes);
    // How many bytes have to go, if any.
    let estimate = calibration.estimate(bytes);
    if !needs_reduction(bytes, estimate, limit) {
        return done;
    }
    let mut excess = match limit {
        Some(limit) => {
            let budget = input_budget(limit, estimate.calibrated);
            let per_byte = estimate.cautious as f64 / bytes.max(1) as f64;
            bytes.saturating_sub((budget as f64 * reach.target / per_byte) as usize)
        }
        None => bytes - UNKNOWN_LIMIT_BYTES * 4 / 5,
    };
    let end = kept_from(messages, reach);
    for message in messages.iter_mut().take(end) {
        if let Some(thinking) = message.thinking.take() {
            excess = excess.saturating_sub(thinking.len());
            done.reasoning += 1;
            done.keep("reasoning", thinking);
        }
    }
    for message in messages.iter_mut().take(end) {
        if excess == 0 {
            break;
        }
        if message.role != "tool"
            || message.content.len() <= reach.worth_moving
            || message.content.starts_with(LEFT_OUT)
        {
            continue;
        }
        let tool = message.tool_name.clone().unwrap_or_default();
        let content = std::mem::take(&mut message.content);
        let length = content.len();
        let id = uuid::Uuid::new_v4().to_string();
        message.content = left_out_result(&tool, &content, &id);
        done.moved.push(Moved { id, tool, content });
        excess = excess.saturating_sub(length.saturating_sub(message.content.len()));
        done.results += 1;
    }
    for call in messages
        .iter_mut()
        .take(end)
        .flat_map(|m| m.tool_calls.iter_mut())
    {
        let tool = call.function.name.clone();
        let Value::Object(arguments) = &mut call.function.arguments else {
            continue;
        };
        // A saved artifact is read by its name; there is no id for the model to copy.
        let artifact = (tool == "ims_save_artifact")
            .then(|| {
                arguments
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .flatten();
        for value in arguments.values_mut() {
            if excess == 0 {
                return done;
            }
            let content = value
                .as_str()
                .map_or_else(|| value.to_string(), str::to_owned);
            if content.len() <= reach.large_argument {
                continue;
            }
            let length = content.len();
            let id = done.keep(&tool, content);
            let reference = match &artifact {
                Some(name) => format!(
                    "{LEFT_OUT} this text is saved in the artifact {}; read it with ims_read_artifact. Never send this line.]",
                    json!(name)
                ),
                None => format!(
                    "{LEFT_OUT} argument of {tool}. Read it with ims_read_result id={id}; never send this line.]"
                ),
            };
            excess = excess.saturating_sub(length.saturating_sub(reference.len()));
            *value = Value::String(reference);
            done.arguments += 1;
        }
    }
    done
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
    #[test]
    fn a_left_out_source_page_says_where_it_continues() {
        let page = r#"{"sourceId":"s","name":"Doc.docx","offset":8000,"text":"x","nextOffset":16000,"hasMore":true}"#;
        let text = super::left_out_result("ims_source_read", page, "id1");
        assert!(
            text.contains("from offset 8000")
                && text.contains("continues at offset 16000")
                && text.contains("not from offset 0")
        );
        let last = r#"{"sourceId":"s","name":"Doc.docx","offset":16000,"text":"x","nextOffset":17000,"hasMore":false}"#;
        assert!(
            super::left_out_result("ims_source_read", last, "id2").contains("end of the source")
        );
    }

    use super::*;

    #[test]
    fn inventory_fits_the_remaining_context_after_schemas_and_reply_reserve() {
        let c = Calibration::from(&[(1000, 400)]);
        let room = inventory_budget(1000, &c, Some(32000));
        assert!(room > 24000 && room < 96000);
        let size = 1000 + room + 2048;
        assert!(!needs_reduction(size, c.estimate(size), Some(32000)));
        assert!(inventory_budget(12000, &c, Some(32000)) < room);
        assert_eq!(inventory_budget(1000, &c, Some(200000)), 96000);
    }

    #[test]
    fn counted_requests_replace_the_rule_of_thumb() {
        let cold = Calibration::from(&[]).estimate(2400);
        assert_eq!(
            (cold.likely, cold.cautious, cold.calibrated),
            (800, 1000, false)
        );
        let known = Calibration::from(&[(1000, 380), (1000, 400), (1000, 390)]).estimate(10_000);
        assert_eq!(
            (known.likely, known.cautious, known.calibrated),
            (3900, 4000, true)
        );
        assert_eq!(input_budget(65_536, true), 65_536 - 8000 - 1310);
        assert_eq!(input_budget(65_536, false), 65_536 - 8000 - 6553);
    }

    fn turn(number: usize, size: usize) -> [Message; 2] {
        let mut call = Message::new("assistant", "");
        call.thinking = Some("t".repeat(500));
        call.tool_calls = vec![serde_json::from_value(json!({"function": {"name": "ims_save_artifact", "arguments": {"name": "n", "content": "c".repeat(2000)}}})).unwrap()];
        let mut result = Message::new("tool", format!("{number}:{}", "x".repeat(size)));
        result.tool_name = Some("ims_source_read".into());
        [call, result]
    }

    #[test]
    fn the_history_is_reduced_only_when_it_does_not_fit() {
        let mut messages = vec![Message::new("system", "s"), Message::new("user", "brief")];
        for number in 0..10 {
            messages.extend(turn(number, 3000));
        }
        let calibration = Calibration::from(&[(1000, 400)]);
        assert!(
            reduce(&mut messages, 0, &calibration, Some(65_536))
                .moved
                .is_empty()
        );
        let done = reduce(&mut messages, 0, &calibration, Some(14_000));
        assert!(done.results > 0 && done.reasoning > 0);
        let first = done
            .moved
            .iter()
            .find(|m| m.tool == "ims_source_read")
            .unwrap();
        assert!(
            first.content.starts_with("0:"),
            "the oldest result goes first"
        );
        assert!(messages[3].content.contains(&first.id));
        assert!(messages[2].thinking.is_none());
        assert_eq!(messages.len(), 22);
        // The latest turn is untouched.
        assert!(messages[20].thinking.is_some() && messages[21].content.len() > 3000);
        assert_eq!(
            messages[20].tool_calls[0].function.arguments["content"]
                .as_str()
                .unwrap()
                .len(),
            2000
        );
        assert!(
            reduce(&mut messages, 0, &calibration, None)
                .moved
                .is_empty()
        );
    }

    #[test]
    fn large_arguments_go_last_and_a_large_recent_result_does_not_stay_for_its_age() {
        let mut messages = vec![Message::new("system", "s"), Message::new("user", "brief")];
        messages.extend(turn(0, 100));
        messages.extend(turn(1, 20_000));
        messages.extend(turn(2, 100));
        let done = reduce(
            &mut messages,
            0,
            &Calibration::from(&[(1000, 400)]),
            Some(8_000),
        );
        assert_eq!(
            done.results, 1,
            "the large result before the latest turn is moved"
        );
        assert!(done.arguments > 0);
        assert!(
            messages[2].tool_calls[0].function.arguments["content"]
                .as_str()
                .unwrap()
                .starts_with(LEFT_OUT)
        );
        assert_eq!(messages[2].tool_calls[0].function.arguments["name"], "n");
        let reference = &messages[2].tool_calls[0].function.arguments["content"];
        assert!(
            reference.as_str().unwrap().contains("ims_read_artifact")
                && !reference.as_str().unwrap().contains("id=")
        );
        assert!(repeats_placeholder(
            &json!({"processes": [{"name": reference}]})
        ));
        assert!(!repeats_placeholder(
            &json!({"content": "Left out of scope"})
        ));
    }

    #[test]
    fn a_source_that_was_taken_out_is_still_named() {
        let mut messages = vec![Message::new("system", "s"), Message::new("user", "brief")];
        let mut read = Message::new("tool", json!({"sourceId": "id-1", "name": "Styrning/Direktiv.pdf", "offset": 8000, "text": "x".repeat(20_000)}).to_string());
        read.tool_name = Some(SOURCE_READ.into());
        messages.push(read);
        messages.extend(turn(1, 100));
        reduce(
            &mut messages,
            0,
            &Calibration::from(&[(1000, 400)]),
            Some(8_000),
        );
        assert!(
            messages[2]
                .content
                .contains("\"Styrning/Direktiv.pdf\" from offset 8000"),
            "{}",
            messages[2].content
        );
    }

    #[test]
    fn a_history_that_still_does_not_fit_gives_up_more_in_the_second_pass() {
        let big = |n: usize| "x".repeat(n);
        let build = || {
            let mut messages = vec![Message::new("system", "s"), Message::new("user", "u")];
            for i in 0..8 {
                let mut call = Message::new("assistant", "");
                call.tool_calls = vec![];
                messages.push(call);
                let mut result = Message::new("tool", big(500));
                result.tool_name = Some(format!("tool{i}"));
                messages.push(result);
            }
            messages
        };
        let calibration = Calibration::from(&[(1000, 400)]);
        let mut normal = build();
        let mut hard = build();
        let limit = Some(5_000);
        let a = reduce(&mut normal, 0, &calibration, limit);
        let b = reduce_hard(&mut hard, 0, &calibration, limit);
        assert!(
            a.results < b.results,
            "normal {} hard {}",
            a.results,
            b.results
        );
    }
}
