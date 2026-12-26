//! Totals for a run, from the events it already keeps: model calls, tokens, speeds and where
//! the time went. Nothing is stored; the numbers are summed when asked for.
use serde_json::{Value, json};
use std::collections::HashMap;

/// A decision as the statistics see it.
pub(super) struct Wait {
    pub purpose: String,
    pub from: i64,
    pub to: Option<i64>,
}

/// An event as the statistics see it.
pub(super) struct Mark {
    pub at: i64,
    pub kind: String,
    pub data: Value,
}

/// The phases the statistics are given for, in the order they happen.
const PHASES: [&str; 3] = ["prepare", "pilot", "build"];

#[derive(Default)]
struct Sums {
    calls: u64,
    failed: u64,
    input: u64,
    cached: u64,
    output: u64,
    wall_ms: u64,
    prefill_ns: u64,
    prefill_tokens: u64,
    decode_ns: u64,
    decode_tokens: u64,
    tool_ms: u64,
    tools: u64,
    wait_ms: u64,
    stopped_ms: u64,
    cost: f64,
    has_cost: bool,
    nano_aiu: f64,
    has_nano_aiu: bool,
}

impl Sums {
    fn json(&self) -> Value {
        let per_second = |tokens: u64, ns: u64| {
            (ns > 0).then(|| (tokens as f64 / (ns as f64 / 1e9) * 10.0).round() / 10.0)
        };
        let active = self.wall_ms + self.tool_ms;
        json!({
            "modelCalls": self.calls,
            "failedCalls": self.failed,
            "tokensIn": self.input,
            "tokensCached": self.cached,
            "tokensOut": self.output,
            "averageCallSeconds": (self.calls > 0)
                .then(|| (self.wall_ms as f64 / self.calls as f64 / 100.0).round() / 10.0),
            "prefillTokensPerSecond": per_second(self.prefill_tokens, self.prefill_ns),
            "generationTokensPerSecond": per_second(self.decode_tokens, self.decode_ns),
            "toolCalls": self.tools,
            "aiCredits": self.has_nano_aiu.then(|| (self.nano_aiu / 1e9 * 100.0).round() / 100.0),
            "modelFactor": self.has_cost.then(|| (self.cost * 100.0).round() / 100.0),
            "modelMs": self.wall_ms,
            "toolMs": self.tool_ms,
            "activeMs": active,
            "userWaitMs": self.wait_ms,
            "stoppedMs": self.stopped_ms,
            "elapsedMs": active + self.wait_ms + self.stopped_ms,
        })
    }
}

/// The phase a decision's waiting belongs to.
fn phase_of_decision(purpose: &str) -> &'static str {
    match purpose {
        "pilot_review" => "pilot",
        "build_write" | "delivery_review" => "build",
        _ => "prepare",
    }
}

pub(super) fn compute(events: &[Mark], waits: &[Wait]) -> Value {
    let mut phases: HashMap<&str, Sums> = PHASES.iter().map(|p| (*p, Sums::default())).collect();
    let mut total = Sums::default();
    // The phase of each model call, so that its tools and its waiting follow it.
    let mut request_phase: HashMap<String, &'static str> = HashMap::new();
    let phase_name = |data: &Value| -> &'static str {
        match data["context"]["phase"].as_str() {
            Some("pilot") => "pilot",
            Some("build") => "build",
            _ => "prepare",
        }
    };
    for event in events.iter().filter(|e| e.kind == "provider.finished") {
        if let Some(id) = event.data["requestId"].as_str() {
            request_phase.insert(id.to_owned(), phase_name(&event.data));
        }
    }
    let mut current = "prepare";
    let mut tool_started: HashMap<String, (i64, &'static str)> = HashMap::new();
    let mut stopped_since: Option<(i64, &'static str)> = None;
    let mut add = |phase: &str, total: &mut Sums, change: &dyn Fn(&mut Sums)| {
        change(total);
        if let Some(sums) = phases.get_mut(phase) {
            change(sums);
        }
    };
    for event in events {
        let data = &event.data;
        match event.kind.as_str() {
            "provider.finished" | "structured.finished" => {
                current = phase_name(data);
                let usage = &data["providerReported"];
                let wall = data["measured"]["wallMs"].as_u64().unwrap_or(0);
                let failed = data["outcome"] != "completed";
                let input = usage["inputTokens"].as_u64();
                let cached = usage["cachedInputTokens"].as_u64().unwrap_or(0);
                let output = usage["outputTokens"].as_u64().unwrap_or(0);
                let prefill = usage["prefillNs"].as_u64().filter(|ns| *ns > 0);
                let decode = usage["decodeNs"].as_u64().filter(|ns| *ns > 0);
                let cost = usage["cost"].as_f64();
                let nano = usage["nanoAiu"].as_f64();
                let change = |s: &mut Sums| {
                    if let Some(cost) = cost {
                        s.cost += cost;
                        s.has_cost = true;
                    }
                    if let Some(nano) = nano {
                        s.nano_aiu += nano;
                        s.has_nano_aiu = true;
                    }
                    s.calls += 1;
                    s.failed += u64::from(failed);
                    s.wall_ms += wall;
                    s.input += input.unwrap_or(0);
                    s.cached += cached;
                    s.output += output;
                    if let (Some(ns), Some(input)) = (prefill, input) {
                        s.prefill_ns += ns;
                        s.prefill_tokens += input.saturating_sub(cached);
                    }
                    if let Some(ns) = decode {
                        s.decode_ns += ns;
                        s.decode_tokens += output;
                    }
                };
                add(current, &mut total, &change);
            }
            "tool.started" => {
                if let Some(id) = data["toolCallId"].as_str() {
                    let phase = data["inference"]["requestId"]
                        .as_str()
                        .and_then(|request| request_phase.get(request).copied())
                        .unwrap_or(current);
                    tool_started.insert(id.to_owned(), (event.at, phase));
                }
            }
            "tool.completed" => {
                if let Some((from, phase)) = data["toolCallId"]
                    .as_str()
                    .and_then(|id| tool_started.remove(id))
                {
                    let ms = u64::try_from(event.at - from).unwrap_or(0);
                    add(phase, &mut total, &|s: &mut Sums| {
                        s.tool_ms += ms;
                        s.tools += 1;
                    });
                }
            }
            "stop.confirmed" | "run.failed" => {
                stopped_since.get_or_insert((event.at, current));
            }
            "resume.requested" | "run.started" => {
                if let Some((from, phase)) = stopped_since.take() {
                    let ms = u64::try_from(event.at - from).unwrap_or(0);
                    add(phase, &mut total, &|s: &mut Sums| s.stopped_ms += ms);
                }
            }
            _ => {}
        }
    }
    for wait in waits {
        if let Some(to) = wait.to {
            let ms = u64::try_from(to - wait.from).unwrap_or(0);
            add(
                phase_of_decision(&wait.purpose),
                &mut total,
                &|s: &mut Sums| s.wait_ms += ms,
            );
        }
    }
    let clock_ms = match (events.first(), events.last()) {
        (Some(first), Some(last)) => u64::try_from(last.at - first.at).unwrap_or(0),
        _ => 0,
    };
    let mut totals = total.json();
    let counted = totals["elapsedMs"].as_u64().unwrap_or(0);
    totals["clockMs"] = json!(clock_ms);
    totals["otherMs"] = json!(clock_ms.saturating_sub(counted));
    json!({
        "totals": totals,
        "phases": PHASES.iter().map(|p| (p.to_string(), phases[p].json())).collect::<serde_json::Map<_, _>>(),
        "note": "Waiting for the user is the time from a decision being asked to it being answered. Phases follow the phase of each model call.",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finished(
        at: i64,
        request: &str,
        phase: &str,
        wall: u64,
        input: u64,
        cached: u64,
        output: u64,
    ) -> Mark {
        Mark {
            at,
            kind: "provider.finished".into(),
            data: json!({
                "requestId": request, "outcome": "completed", "context": {"phase": phase},
                "measured": {"wallMs": wall},
                "providerReported": {"inputTokens": input, "cachedInputTokens": cached, "outputTokens": output,
                    "prefillNs": 2_000_000_000u64, "decodeNs": 4_000_000_000u64},
            }),
        }
    }

    fn mark(at: i64, kind: &str, data: Value) -> Mark {
        Mark {
            at,
            kind: kind.into(),
            data,
        }
    }

    #[test]
    fn copilot_credits_and_factor_are_summed_from_the_calls_that_report_them() {
        let call = |at, nano: f64, cost: f64| Mark {
            at,
            kind: "provider.finished".into(),
            data: json!({"requestId": at.to_string(), "outcome": "completed", "context": {"phase": "build"},
                "measured": {"wallMs": 1000},
                "providerReported": {"inputTokens": 10, "outputTokens": 1, "nanoAiu": nano, "cost": cost}}),
        };
        let stats = compute(
            &[
                call(1, 1_500_000_000.0, 0.33),
                call(2, 2_250_000_000.0, 0.33),
            ],
            &[],
        );
        assert_eq!(stats["totals"]["aiCredits"], 3.75);
        assert_eq!(stats["totals"]["modelFactor"], 0.66);
        assert_eq!(stats["phases"]["build"]["aiCredits"], 3.75);
        assert!(stats["phases"]["prepare"]["aiCredits"].is_null());
    }

    #[test]
    fn totals_and_phases_add_up_and_waiting_is_kept_apart() {
        let events = vec![
            mark(0, "run.created", json!({})),
            finished(10_000, "a", "prepare", 8_000, 1_000, 200, 100),
            mark(
                10_500,
                "tool.started",
                json!({"toolCallId": "t1", "inference": {"requestId": "a"}}),
            ),
            mark(11_500, "tool.completed", json!({"toolCallId": "t1"})),
            mark(60_000, "stop.confirmed", json!({})),
            mark(70_000, "resume.requested", json!({})),
            finished(80_000, "b", "build", 12_000, 3_000, 1_000, 400),
        ];
        let waits = vec![
            Wait {
                purpose: "preparation_review".into(),
                from: 20_000,
                to: Some(50_000),
            },
            Wait {
                purpose: "build_write".into(),
                from: 90_000,
                to: None,
            },
        ];
        let stats = compute(&events, &waits);
        let total = &stats["totals"];
        assert_eq!(total["modelCalls"], 2);
        assert_eq!(total["tokensIn"], 4_000);
        assert_eq!(total["tokensCached"], 1_200);
        assert_eq!(total["tokensOut"], 500);
        assert_eq!(total["averageCallSeconds"], 10.0);
        assert_eq!(total["generationTokensPerSecond"], 62.5);
        // (1000-200 + 3000-1000) uncached input over 4 s of prefill.
        assert_eq!(total["prefillTokensPerSecond"], 700.0);
        assert_eq!(total["modelMs"], 20_000);
        assert_eq!(total["toolMs"], 1_000);
        assert_eq!(total["userWaitMs"], 30_000);
        assert_eq!(total["stoppedMs"], 10_000);
        assert_eq!(total["clockMs"], 80_000);
        assert_eq!(total["otherMs"], 80_000 - (21_000 + 30_000 + 10_000));
        assert_eq!(stats["phases"]["prepare"]["modelCalls"], 1);
        assert_eq!(stats["phases"]["prepare"]["userWaitMs"], 30_000);
        assert_eq!(stats["phases"]["prepare"]["toolMs"], 1_000);
        assert_eq!(stats["phases"]["build"]["tokensOut"], 400);
        assert_eq!(stats["phases"]["build"]["userWaitMs"], 0);
        // Ollama reports no cost, so the figures are left out rather than shown as zero.
        assert!(total["aiCredits"].is_null());
        assert!(total["modelFactor"].is_null());
        assert_eq!(stats["phases"]["pilot"]["modelCalls"], 0);
        assert!(stats["phases"]["pilot"]["averageCallSeconds"].is_null());
    }
}
