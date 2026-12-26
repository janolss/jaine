//! Schema calls have their own request-scoped effort. No provider state to undo.
use super::{AgentChoice, engine::Job};
use crate::provider::{LlmProvider, Message, ProviderError};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

pub(super) struct Questions<'a, P> {
    pub provider: &'a P,
    pub job: &'a Job,
    pub agent: &'a AgentChoice,
    pub role: &'a str,
}
pub(super) struct Request<'a> {
    pub messages: &'a [Message],
    pub schema: &'a Value,
    pub max_output: u64,
    pub temperature: Option<f64>,
    pub timeout: Duration,
    pub task: &'a str,
    pub attempt: u64,
    pub effort: Option<&'a str>,
    pub scope: Value,
}

pub(super) fn supported<'a>(configured: Option<&'a str>, meta: &'a Value) -> Option<&'a str> {
    let Some(levels) = meta["supportedReasoningEfforts"].as_array() else {
        return configured;
    };
    let valid = |s: &&str| levels.iter().any(|v| v == *s);
    Some(configured?)
        .filter(valid)
        .or_else(|| meta["defaultReasoningEffort"].as_str().filter(valid))
}

impl<P: LlmProvider> Questions<'_, P> {
    // Reserve before sending. A resumed worker must not spend a second
    // escalation on the same content error. Transport failures never enter here.
    pub fn reserve_raise(
        &self,
        process: &str,
        revision: i64,
        code: &str,
        metadata: &Value,
    ) -> Result<Option<String>, String> {
        let base = supported(self.agent.effort_for(self.role), metadata);
        let Some(level) = super::agent::next_effort(base, metadata) else {
            return Ok(None);
        };
        let reserved = self
            .job
            .store
            .tx(|tx| {
                let count = tx.execute(
                    "INSERT OR IGNORE INTO ims_effort_retry(run_id,process,revision,code)
                 SELECT run_id,?2,?3,?4 FROM runs
                 WHERE run_id=?1 AND worker_epoch=?5 AND state='running'",
                    rusqlite::params![self.job.run_id, process, revision, code, self.job.epoch],
                )?;
                Ok(count == 1)
            })
            .map_err(|e| e.to_string())?;
        Ok(reserved.then_some(level))
    }
    pub async fn ask(&self, r: Request<'_>) -> Result<Message, String> {
        let job = self.job;
        if job.cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        if !self.provider.answers_by_schema() {
            return Err("schema unavailable".into());
        }
        let start = Instant::now();
        let call = self.provider.ask_structured(
            r.messages,
            r.schema,
            r.max_output,
            r.temperature,
            r.effort,
        );
        let result = tokio::select! {
            biased;
            () = job.cancel.cancelled() => Err(("cancelled", None)),
            reply = tokio::time::timeout(r.timeout, call) => match reply {
                Err(_) => Err(("timedOut", None)),
                Ok(Err(e)) => {
                    let kind = e.kind();
                    let outcome = if kind == crate::provider::ProviderErrorKind::Timeout {
                        "timedOut"
                    } else {
                        "providerError"
                    };
                    Err((outcome, Some(format!("{kind:?}"))))
                }
                Ok(Ok(reply)) => Ok(reply),
            }
        };
        let usage = result.as_ref().ok().and_then(|(_, u)| u.as_ref());
        let truncated = result.as_ref().is_ok_and(|(m, _)| m.cut_off);
        let (outcome, error) = result
            .as_ref()
            .err()
            .cloned()
            .unwrap_or(("completed", None));
        let phase = match self.role {
            "design" => "prepare",
            "wrapup" => "build",
            role => role,
        };
        let data = json!({
            "requestId":uuid::Uuid::new_v4(),"task":r.task,"attempt":r.attempt,
            "model":self.agent.model,"provider":self.agent.provider,"scope":r.scope,
            "context":{"phase":phase,"reasoningRole":self.role,
                "configuredEffort":self.agent.effort_for(self.role)},
            "requestedEffort":r.effort,"reportedEffort":usage.and_then(|u|u.reported_effort.as_deref()),
            "measured":{"wallMs":start.elapsed().as_millis() as u64},"providerReported":usage,
            "outputTruncated":truncated,"outcome":outcome,"errorKind":error
        });
        job.store
            .activity(
                &job.run_id,
                job.epoch,
                "structured.finished",
                "Strukturerad fråga",
                data,
            )
            .map_err(|e| e.to_string())?;
        if truncated {
            return Err("truncated".into());
        }
        result.map(|(m, _)| m).map_err(|(s, _)| s.into())
    }
}

// Legacy agent requests still use a mutable client. Restore even on cancellation.
pub(super) struct Temporary<'a, P: LlmProvider>(&'a P, Option<&'a str>);
impl<'a, P: LlmProvider> Temporary<'a, P> {
    pub fn new(provider: &'a P, base: Option<&'a str>, raised: &str) -> Self {
        provider.set_effort(Some(raised));
        Self(provider, base)
    }
}
impl<P: LlmProvider> Drop for Temporary<'_, P> {
    fn drop(&mut self) {
        self.0.set_effort(self.1)
    }
}

#[cfg(test)]
pub(super) fn test_job(agent: &AgentChoice) -> Job {
    let store = std::sync::Arc::new(super::store::Store::open_memory());
    let (view, _) = store
        .create_run("project", "key", "manifest", "v1", agent)
        .unwrap();
    let epoch = store.claim(&view.run_id).unwrap();
    Job {
        store,
        data: Default::default(),
        run_id: view.run_id,
        epoch,
        mode: super::engine::Mode::Fresh,
        cancel: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, Router, routing::post};
    use std::sync::{Arc, Mutex};
    #[tokio::test]
    async fn wire_effort_and_telemetry_are_request_scoped() {
        let log = Arc::new(Mutex::new(Vec::new()));
        let seen = log.clone();
        let chat = post(move |Json(body): Json<Value>| {
            let log = seen.clone();
            async move {
                log.lock().unwrap().push(body.clone());
                if body["think"] == "high" {
                    tokio::time::sleep(Duration::from_secs(2)).await
                }
                Json(json!({
                    "done":true,"message":{"role":"assistant","content":"{}"},
                    "eval_count":9,"prompt_eval_count":17,"prompt_eval_cached_count":4
                }))
            }
        });
        let server = crate::integration_tests::serve(Router::new().route("/api/chat", chat)).await;
        let mut cfg = crate::integration_tests::test_config(&server.url, 5000, true, 1);
        cfg.ollama_model = "same-model".into();
        let agent = AgentChoice {
            provider: "ollama".into(),
            model: cfg.ollama_model.clone(),
            reasoning_effort: Some("low".into()),
            reasoning_by_phase: [
                ("design", "medium"),
                ("pilot", "low"),
                ("build", "minimal"),
                ("wrapup", "low"),
            ]
            .map(|(k, v)| (k.into(), v.into()))
            .into(),
        };
        let client = crate::ollama::OllamaClient::new(&cfg).unwrap();
        let job = test_job(&agent);
        let q = Questions {
            job: &job,
            provider: &client,
            agent: &agent,
            role: "build",
        };
        let meta = json!({"supportedReasoningEfforts":["minimal","low","medium"]});
        assert_eq!(
            q.reserve_raise("p", 1, "missing-evidence", &meta)
                .unwrap()
                .as_deref(),
            Some("low")
        );
        assert!(
            q.reserve_raise("p", 1, "missing-evidence", &meta)
                .unwrap()
                .is_none()
        );
        assert!(
            q.reserve_raise("p", 2, "missing-evidence", &meta)
                .unwrap()
                .is_some()
        );
        for role in ["design", "pilot", "build", "wrapup"] {
            let q = Questions {
                job: &job,
                provider: &client,
                agent: &agent,
                role,
            };
            let schema = json!({"type":"object"});
            let messages = [Message::new("user", "test")];
            let base = agent.effort_for(role);
            client.set_thinking(base);
            // Dropping a pending agent request must restore the phase setting.
            let interrupted = async {
                let _guard = Temporary::new(&client, base, "high");
                std::future::pending::<()>().await
            };
            assert!(
                tokio::time::timeout(Duration::from_millis(5), interrupted)
                    .await
                    .is_err()
            );
            client.send(&messages, &json!([])).await.unwrap();
            let restored = log.lock().unwrap().pop().unwrap();
            assert_eq!(restored["think"], json!(base));
            for effort in [Some("off"), base, Some("high"), base] {
                let result = q
                    .ask(Request {
                        messages: &messages,
                        schema: &schema,
                        temperature: None,
                        effort,
                        attempt: 1,
                        scope: Value::Null,
                        max_output: 80,
                        timeout: Duration::from_millis(if effort == Some("high") {
                            150
                        } else {
                            2000
                        }),
                        task: "test",
                    })
                    .await;
                assert_eq!(result.is_err(), effort == Some("high"));
                let sent = log.lock().unwrap().last().unwrap().clone();
                assert_eq!(sent["model"], agent.model);
                assert_eq!(sent["tools"], json!([]));
                assert_eq!(
                    sent["think"],
                    if effort == Some("off") {
                        json!(false)
                    } else {
                        json!(effort)
                    }
                );
                assert_eq!(sent["format"], schema);
            }
        }
        let events = job.store.events_after(&job.run_id, 0, 100).unwrap().events;
        let calls: Vec<_> = events
            .iter()
            .filter(|v| v.kind == "structured.finished")
            .collect();
        assert_eq!(calls.len(), log.lock().unwrap().len());
        assert_eq!(calls.len(), 16);
        assert_eq!(calls[0].data["providerReported"]["cachedInputTokens"], 4);
        assert!(calls[0].data["reportedEffort"].is_null());
        assert_eq!(calls[2].data["outcome"], "timedOut");
    }
    #[test]
    fn fallback_uses_only_advertised_levels() {
        let meta =
            json!({"supportedReasoningEfforts":["low","high"],"defaultReasoningEffort":"low"});
        assert_eq!(supported(Some("medium"), &meta), Some("low"));
        assert_eq!(supported(Some("high"), &meta), Some("high"));
    }
}

#[cfg(test)]
#[tokio::test]
#[ignore = "runs a synthetic comparison on the explicitly selected local Ollama model"]
async fn live_effort_comparison() {
    let mut cfg = crate::integration_tests::test_config("http://127.0.0.1:11434", 300_000, true, 1);
    cfg.ollama_timeout_ms = 300_000;
    cfg.ollama_model = std::env::var("JAINE_IMS_TEST_MODEL").unwrap();
    let client = crate::ollama::OllamaClient::new(&cfg).unwrap();
    let meta = client.model_metadata(&cfg.ollama_model).await;
    let mut agent = AgentChoice {
        provider: "ollama".into(),
        model: cfg.ollama_model.clone(),
        reasoning_effort: None,
        reasoning_by_phase: Default::default(),
    };
    for level in ["low", "medium"] {
        assert!(
            meta["supportedReasoningEfforts"]
                .as_array()
                .is_some_and(|levels| levels.iter().any(|v| v == level)),
            "{meta}"
        );
        agent
            .reasoning_by_phase
            .insert("design".into(), level.into());
        let job = test_job(&agent);
        let q = Questions {
            job: &job,
            provider: &client,
            agent: &agent,
            role: "design",
        };
        let messages = [Message::new(
            "user",
            "Ange roll och applikation i grundform. Handläggaren registrerar anmälan i Ärendeportalen inom två arbetsdagar efter mottagandet.",
        )];
        let schema = json!({"type":"object","properties":{
            "role":{"type":"string"},"application":{"type":"string"}},
            "required":["role","application"]});
        let reply = q
            .ask(Request {
                task: "extract",
                messages: &messages,
                schema: &schema,
                max_output: 1800,
                temperature: Some(0.0),
                timeout: Duration::from_secs(240),
                attempt: 1,
                effort: agent.effort_for("design"),
                scope: Value::Null,
            })
            .await
            .unwrap();
        let events = job.store.events_after(&job.run_id, 0, 50).unwrap().events;
        let event = &events.last().unwrap().data;
        eprintln!(
            "{} {} ms in={} out={} actual={} {}",
            level,
            event["measured"]["wallMs"],
            event["providerReported"]["inputTokens"],
            event["providerReported"]["outputTokens"],
            event["reportedEffort"],
            reply.content
        );
    }
}
