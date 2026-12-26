//! K06. Use the server's own stored graph, never a caller-provided validation.
use super::{
    engine::Job,
    gate::Backend,
    proposal,
    store::proposals::{Derived, Inputs},
};
use serde_json::{Value, json};
use std::time::Duration;

pub(super) fn tool() -> Value {
    json!({"type":"function","function":{
 "name":"ims_review_detail","description":"Run modelM8's local review for the current draft. Optionally correct one named field by id before checking. Re-read the new revision even when validation is unavailable. Never publishes.",
 "parameters":{"type":"object","properties":{
 "processId":{"type":"string"},"baseRevision":{"type":"integer","minimum":1},
 "correction":{"type":"object","properties":{"target":{"type":"string"},"field":{"type":"string"},"replacement":{}},"required":["target","field","replacement"]}},
 "required":["processId","baseRevision"]}}})
}
pub(super) fn correct(job: &Job, process: &str, base: i64, change: &Value) -> Result<(), String> {
    let (_, p) = job
        .store
        .active_proposal(&job.run_id, process)
        .map_err(|e| e.to_string())?
        .ok_or("missing proposal")?;
    let next = proposal::correct(
        &p,
        proposal::Correction {
            revision: base.try_into().map_err(|_| "invalid revision")?,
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

pub(super) async fn review<B: Backend>(
    job: &Job,
    backend: &B,
    timeout: Duration,
    process: &str,
    revision: i64,
) -> Result<Value, String> {
    let store = &job.store;
    let run = &job.run_id;
    let (state, p) = store
        .active_proposal(run, process)
        .map_err(|e| e.to_string())?
        .ok_or("missing proposal")?;
    if state.version != revision {
        return Err("stale-revision".into());
    }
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
    payload["revision"] = json!(revision);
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
        let result = review(&job, &Local, timeout, "p1", 1).await.unwrap();
        assert_eq!(result["ok"], false);
        assert!(review(&job, &Local, timeout, "p1", 2).await.is_err());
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
