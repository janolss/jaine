//! K06. Use the server's own stored graph, never a caller-provided validation.
use super::{
    engine::Job,
    gate::{Backend, Outcome, RunHandle},
    proposal,
    store::{
        Store,
        proposals::{Derived, Inputs, ResultVersion},
    },
};
use serde_json::{Value, json};
use std::time::Duration;

pub(super) fn tool() -> Value {
    json!({"type":"function","function":{
 "name":"ims_review_detail","description":"Run modelM8's local review for the saved draft of one detail. Optionally correct one named field by id first. JAIne always uses the latest draft. Never publishes.",
 "parameters":{"type":"object","properties":{
 "processId":{"type":"string"},
 "correction":{"type":"object","properties":{"target":{"type":"string"},"field":{"type":"string"},"replacement":{}},"required":["target","field","replacement"]}},
 "required":["processId"]}}})
}
pub(super) fn correct(job: &Job, process: &str, change: &Value) -> Result<(), String> {
    let (state, p) = job
        .store
        .active_proposal(&job.run_id, process)
        .map_err(|e| e.to_string())?
        .ok_or("missing proposal")?;
    let next = proposal::correct(
        &p,
        proposal::Correction {
            revision: state.version.try_into().map_err(|_| "invalid revision")?,
            target: proposal::field(change, "target"),
            field: proposal::field(change, "field"),
            replacement: change
                .get("replacement")
                .ok_or("missing replacement")?
                .clone(),
        },
    )?;
    job.store
        .save_proposal(&job.data, &job.run_id, job.epoch, &next)
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Reviews the latest draft. Which version that is, is JAIne's to know and never the agent's.
pub(super) async fn review<B: Backend>(
    job: &Job,
    backend: &B,
    timeout: Duration,
    process: &str,
) -> Result<Value, String> {
    let store = &job.store;
    let run = &job.run_id;
    let (state, p) = store
        .active_proposal(run, process)
        .map_err(|e| e.to_string())?
        .ok_or("missing proposal")?;
    let node = format!("review/detail/{process}");
    let base = store
        .ims_result(run, &node)
        .map_err(|e| e.to_string())?
        .map_or(0, |s| s.version);
    let request = backend.call("validate_ims_proposal", json!({"proposal":p}));
    let reply = tokio::select! {
    biased;
    ()=job.cancel.cancelled()=>return Err("cancelled".into()),
    result=tokio::time::timeout(timeout,request)=>result.map_err(|_|"validation timed out")?.map_err(|_|"modelM8 validation unavailable")?
    };
    let report = reply.get("data").unwrap_or(&reply);
    let findings = report["findings"].as_array().ok_or("missing findings")?;
    if findings.iter().any(|f| {
        !matches!(f["severity"].as_str(), Some("error" | "review" | "warning"))
            || !f["code"].is_string()
            || !f["path"].is_string()
            || !f["expected"].is_string()
            || !f["evidence"].is_array()
            || !f["fixes"].is_array()
    }) || report["ok"] != !findings.iter().any(|f| f["severity"] == "error")
        || report["needsReview"] != findings.iter().any(|f| f["severity"] == "review")
    {
        return Err("invalid validation report".into());
    }
    let mut payload = report.clone();
    payload["revision"] = json!(state.version);
    payload["processId"] = json!(process);
    store
        .save_result(
            run,
            job.epoch,
            Derived {
                node: &node,
                base,
                payload: &payload,
                inputs: &Inputs::from([(format!("ims-v1/{process}"), state.fingerprint)]),
            },
        )
        .map_err(|e| e.to_string())?;
    Ok(payload)
}

pub(super) fn draw_tool() -> Value {
    json!({"type":"function","function":{
 "name":"ims_draw_detail","description":"Draw and verify the current reviewed detail in its bound model. Create an empty process model only if none is bound.",
 "parameters":{"type":"object","properties":{},"additionalProperties":false,"required":[]}}})
}

/// The latest draft, when nothing in it holds a drawing back.
pub(super) fn ready(
    store: &Store,
    run: &str,
    process: &str,
) -> Result<(ResultVersion, Value), String> {
    let err = |e: super::StoreError| e.to_string();
    let (state, p) = store
        .active_proposal(run, process)
        .map_err(err)?
        .ok_or("missing proposal")?;
    if !reviewed_state(store, run, process, &state)? {
        return Err(
            "the draft has errors: run ims_review_detail, correct what it names and draw again"
                .into(),
        );
    }
    if let Some(open) = proposal::list(&p, "openQuestions")
        .iter()
        .find(|q| q["blocking"] != false)
    {
        return Err(format!(
            "an open question holds the drawing back: {}",
            proposal::field(open, "question")
        ));
    }
    Ok((state, p))
}

/// Whether the latest draft itself has passed its review.
pub(super) fn reviewed(store: &Store, run: &str, process: &str) -> Result<bool, String> {
    let err = |e: super::StoreError| e.to_string();
    let Some((state, _)) = store.active_proposal(run, process).map_err(err)? else {
        return Ok(false);
    };
    reviewed_state(store, run, process, &state)
}

fn reviewed_state(
    store: &Store,
    run: &str,
    process: &str,
    state: &ResultVersion,
) -> Result<bool, String> {
    let err = |e: super::StoreError| e.to_string();
    Ok(store
        .ims_result(run, &format!("review/detail/{process}"))
        .map_err(err)?
        .is_some_and(|r| {
            r.current
                && r.inputs.get(&format!("ims-v1/{process}")) == Some(&state.fingerprint)
                && r.payload["ok"] == true
                && r.payload["revision"] == state.version
        }))
}

/// Only the latest draft is drawn, and only when its own review passed. The mandate, the
/// repository and the model are then checked by the same gate as every other write.
pub(super) async fn draw<B: Backend>(
    handle: &RunHandle<'_, B>,
    process: &str,
    model: &str,
) -> Result<Outcome, String> {
    let (store, run) = (handle.store, handle.run_id);
    let err = |e: super::StoreError| e.to_string();
    let (state, p) = ready(store, run, process)?;
    let revision = state.version;
    let node = format!("model/{process}");
    let drawn = store.ims_result(run, &node).map_err(err)?;
    let mut args = json!({"proposal":p,"modelId":model});
    // The symbols of an earlier drawing are used again, whatever their titles are now.
    if let Some(old) = drawn.as_ref().filter(|d| d.payload["modelId"] == model)
        && let Some(symbols) = old.payload["symbols"].as_object()
    {
        let known: std::collections::BTreeSet<&str> = ["activities", "objects", "gateways"]
            .iter()
            .flat_map(|k| proposal::list(&p, k))
            .map(|n| proposal::field(n, "id"))
            .chain([process])
            .collect();
        args["symbols"] = symbols
            .iter()
            .filter(|(id, _)| known.contains(id.as_str()))
            .map(|(id, s)| (id.clone(), s.clone()))
            .collect::<serde_json::Map<_, _>>()
            .into();
    }
    if let Some(old) = drawn
        .as_ref()
        .filter(|d| d.payload["modelId"] == model && d.payload["ok"] == true)
        && old.payload["descriptions"].is_object()
    {
        args["previousDescriptions"] = old.payload["descriptions"].clone();
    }
    let mut snapshot = json!({});
    for a in proposal::list(&p, "activities") {
        if let Some(text) = a["description"].as_str() {
            let id = proposal::field(a, "id");
            snapshot[id] = a["descriptions"]
                .as_object()
                .cloned()
                .unwrap_or_default()
                .into();
            snapshot[id][proposal::field(&p, "language")] = json!(text);
        }
    }
    let args = args.as_object().cloned().unwrap_or_default();
    let outcome = handle.execute("draw_ims_proposal", args, true).await;
    if let Outcome::Done { result, .. } = &outcome {
        let result = match result {
            Value::String(text) => serde_json::from_str(text).unwrap_or(Value::Null),
            other => other.clone(),
        };
        let data = result.get("data").unwrap_or(&result);
        let verified = data["ok"] == true
            && data["modelId"] == model
            && data["revision"] == revision
            && data["symbols"].is_object()
            && data["findings"].as_array().is_some_and(|f| f.is_empty());
        store
            .save_result(
                run,
                handle.epoch,
                Derived {
                    node: &node,
                    base: drawn.map_or(0, |d| d.version),
                    payload: &json!({"modelId":model,"revision":revision,"symbols":data["symbols"],
                        "processId":process,"descriptions":snapshot,"ok":verified,"findings":data["findings"]}),
                    inputs: &Inputs::from([(format!("ims-v1/{process}"), state.fingerprint)]),
                },
            )
            .map_err(err)?;
        if !verified {
            return Err(format!(
                "Återläsningen av {} stämmer inte. Kontrollera modellen före ny ritning. {}",
                proposal::field(&p, "title"),
                data["findings"]
            ));
        }
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ims_run::{self, AgentChoice, ToolClass, gate};
    struct Local;
    impl Backend for Local {
        async fn call(&self, name: &str, args: Value) -> Result<Value, gate::BackendError> {
            assert_eq!(name, "validate_ims_proposal");
            assert_eq!(gate::classify(name), Some(ToolClass::Read));
            assert_eq!(args["proposal"]["revision"], 1);
            Ok(
                json!({"ok":false,"needsReview":false,"findings":[{"code":"activity-io","severity":"error","path":"p1/relations","observed":0,"expected":"FLOW","fixes":["Add activity"],"evidence":[]}]}),
            )
        }
    }
    #[tokio::test]
    async fn review_is_bound_to_the_actual_revision() {
        let job = ims_run::structured::test_job(&AgentChoice {
            provider: "ollama".into(),
            model: "test".into(),
            reasoning_effort: None,
            reasoning_by_phase: Default::default(),
        });
        let p = json!({"schemaVersion":1,"processId":"p1","revision":1,"language":"sv_SE","title":"Test","sources":[],"activities":[],"relations":[],"objects":[],"openQuestions":[]});
        job.store
            .save_test_proposal(&job.run_id, job.epoch, &p)
            .unwrap();
        let timeout = Duration::from_secs(3);
        let result = review(&job, &Local, timeout, "p1").await.unwrap();
        assert_eq!(result["ok"], false);
        let p = proposal::correct(
            &p,
            proposal::Correction {
                target: "p1",
                revision: 1,
                field: "title",
                replacement: "Nytt".into(),
            },
        )
        .unwrap();
        job.store
            .save_test_proposal(&job.run_id, job.epoch, &p)
            .unwrap();
        assert!(
            !job.store
                .ims_result(&job.run_id, "review/detail/p1")
                .unwrap()
                .unwrap()
                .current
        );
    }
    #[tokio::test]
    async fn only_the_reviewed_revision_is_drawn_and_only_with_a_mandate() {
        use crate::ims_run::tests::{Mock, Mode, REPO, running};
        fn reply(tool: &str, args: &Value) -> Value {
            match tool {
                "validate_ims_proposal" => {
                    let bad = args["proposal"]["title"] == "Trasig";
                    let found = if bad {
                        json!([{"code":"activity-io","severity":"error","path":"a1/relations","expected":"","fixes":[],"evidence":[]}])
                    } else {
                        json!([])
                    };
                    json!({"ok":!bad,"needsReview":false,"findings":found})
                }
                "draw_ims_proposal" => {
                    json!({"data":{"modelId":args["modelId"],"revision":args["proposal"]["revision"],"symbols":{"a1":REPO,"gone":REPO},"ok":true,"findings":[]}})
                }
                other => panic!("{other}"),
            }
        }
        let store = std::sync::Arc::new(super::super::store::Store::open_memory());
        let (run, epoch) = running(&store, REPO);
        let job = Job {
            store: store.clone(),
            data: Default::default(),
            run_id: run.clone(),
            epoch,
            mode: ims_run::engine::Mode::Fresh,
            cancel: Default::default(),
        };
        let backend = Mock::new(Mode::Answer(reply));
        let timeout = Duration::from_secs(3);
        let handle = RunHandle {
            store: &store,
            backend: &backend,
            run_id: &run,
            epoch,
            call_timeout: timeout,
        };
        let sent = || {
            backend
                .calls
                .lock()
                .unwrap()
                .iter()
                .filter(|c| c.0 == "draw_ims_proposal")
                .count()
        };
        let mut p = json!({"schemaVersion":1,"processId":"p1","revision":1,"language":"sv_SE","title":"Trasig",
            "sources":[],"activities":[{"id":"a1","title":"Granska","evidence":[]}],"relations":[],"objects":[],"openQuestions":[]});
        let save = |p: &Value| store.save_manifest_proposal(&run, epoch, p, "m1").unwrap();
        save(&p);
        assert!(draw(&handle, "p1", REPO).await.is_err(), "never reviewed");
        review(&job, &backend, timeout, "p1").await.unwrap();
        assert!(
            draw(&handle, "p1", REPO).await.is_err(),
            "review has errors"
        );
        p["title"] = "Hel".into();
        p["revision"] = json!(2);
        p["openQuestions"] =
            json!([{"id":"q","target":"a1","field":"evidence","question":"Vem beslutar?"}]);
        save(&p);
        assert!(
            draw(&handle, "p1", REPO).await.is_err(),
            "the review was of revision 1"
        );
        review(&job, &backend, timeout, "p1").await.unwrap();
        assert!(
            draw(&handle, "p1", REPO)
                .await
                .unwrap_err()
                .contains("Vem beslutar?")
        );
        p["revision"] = json!(3);
        p["openQuestions"][0]["blocking"] = json!(false);
        save(&p);
        review(&job, &backend, timeout, "p1").await.unwrap();
        assert_eq!(sent(), 0);
        for _ in 0..2 {
            assert!(matches!(
                draw(&handle, "p1", REPO).await.unwrap(),
                Outcome::Done { .. }
            ));
        }
        let last = backend.calls.lock().unwrap().last().unwrap().1.clone();
        assert_eq!(last["repositoryId"], REPO);
        assert_eq!(
            last["symbols"],
            json!({"a1":REPO}),
            "only what the draft still has"
        );
        // Without a mandate nothing is sent, however good the draft is.
        let job = ims_run::structured::test_job(&AgentChoice {
            provider: "ollama".into(),
            model: "test".into(),
            reasoning_effort: None,
            reasoning_by_phase: Default::default(),
        });
        p["revision"] = json!(1);
        job.store
            .save_test_proposal(&job.run_id, job.epoch, &p)
            .unwrap();
        review(&job, &backend, timeout, "p1").await.unwrap();
        let handle = RunHandle {
            store: &job.store,
            backend: &backend,
            run_id: &job.run_id,
            epoch: job.epoch,
            call_timeout: timeout,
        };
        assert!(matches!(
            draw(&handle, "p1", REPO).await.unwrap(),
            Outcome::Refused { .. }
        ));
        assert_eq!(sent(), 2);
    }

    #[tokio::test]
    #[ignore = "requires local modelM8 build"]
    async fn live_ims_validation() {
        let command = std::env::var("JAINE_MODEL_M8_TEST_COMMAND").unwrap();
        let backend = ims_run::agent::RunBackend {
            reader: std::sync::Arc::new(
                crate::mcp::StdioManager::start(std::path::Path::new(&command), 60000)
                    .await
                    .unwrap(),
            ),
            writer: None,
            deleter: None,
        };
        let mut p = proposal::cases()["valid"].clone();
        for valid in [true, false] {
            if !valid {
                p["relations"][3]["type"] = "FLOW".into();
            }
            let result = backend
                .call("validate_ims_proposal", json!({"proposal":p}))
                .await
                .unwrap();
            let data = result.get("data").unwrap_or(&result);
            assert_eq!(data["ok"], valid, "{data}");
            if !valid {
                assert_eq!(data["findings"][0]["code"], "wrong-relation")
            }
        }
    }
}
