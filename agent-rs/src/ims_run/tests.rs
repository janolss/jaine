use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Map, Value, json};
use tokio::sync::Notify;

use super::engine;
use super::gate::{Backend, BackendError, Outcome, RunHandle};
use super::store::Store;
use super::*;

const PROJECT: &str = "11111111-1111-4111-8111-111111111111";
const REPO: &str = "22222222-2222-4222-8222-222222222222";
const OTHER: &str = "33333333-3333-4333-8333-333333333333";

fn store() -> Arc<Store> {
    Arc::new(Store::open_memory())
}

fn cmd(key: &str, revision: i64, command: CommandKind) -> Command {
    Command {
        idempotency_key: key.into(),
        expected_revision: revision,
        command,
        decision_id: None,
        checkpoint_id: None,
        note: None,
    }
}

fn args(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

/// A run that is running with an approved mandate on REPO. Returns (run id, epoch).
fn running(store: &Store, repo: &str) -> (String, i64) {
    let (view, _) = store.create_run(PROJECT, &format!("k{}", uuid::Uuid::new_v4()), "m1", "i1").unwrap();
    let epoch = store.claim(&view.run_id).unwrap();
    store
        .request_decision(
            &view.run_id,
            epoch,
            &DecisionRequest {
                title: "Börja skriva".into(),
                summary: "Pilot".into(),
                evidence: vec![],
                repository_id: Some(repo.into()),
                classes: vec![ToolClass::Create, ToolClass::Modify, ToolClass::Lock],
                area: Some("Sälj".into()),
            },
        )
        .unwrap();
    let waiting = store.view(&view.run_id).unwrap().unwrap();
    assert_eq!(waiting.state, RunState::WaitingForDecision);
    let mut approve = cmd(&format!("a{}", uuid::Uuid::new_v4()), waiting.revision, CommandKind::Approve);
    approve.decision_id = Some(waiting.pending_decision.unwrap().decision_id);
    let done = store.command(&view.run_id, &approve).unwrap();
    assert_eq!(done.run.state, RunState::Running);
    let epoch = store.current_epoch(&view.run_id).unwrap();
    (view.run_id, epoch)
}

#[derive(Clone)]
pub(crate) enum Mode {
    Ok,
    Reject,
    Hang,
    /// Waits for the notify before answering.
    Hold(Arc<Notify>, Arc<Notify>),
}

pub(crate) struct Mock {
    pub(crate) calls: Mutex<Vec<(String, Value)>>,
    mode: Mutex<Mode>,
}

impl Mock {
    pub(crate) fn new(mode: Mode) -> Self {
        Self { calls: Mutex::new(vec![]), mode: Mutex::new(mode) }
    }
    pub(crate) fn set(&self, mode: Mode) {
        *self.mode.lock().unwrap() = mode;
    }
    fn count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
}

impl Backend for Mock {
    async fn call(&self, tool: &str, args: Value) -> Result<Value, BackendError> {
        self.calls.lock().unwrap().push((tool.to_owned(), args));
        let mode = self.mode.lock().unwrap().clone();
        match mode {
            Mode::Ok => Ok(json!({"ok": true})),
            Mode::Reject => Err(BackendError::Rejected("invalid".into())),
            Mode::Hang => {
                tokio::time::sleep(Duration::from_secs(3600)).await;
                Ok(json!({}))
            }
            Mode::Hold(entered, release) => {
                entered.notify_one();
                release.notified().await;
                Ok(json!({"ok": true}))
            }
        }
    }
}

fn handle<'a>(store: &'a Arc<Store>, backend: &'a Mock, run: &'a str, epoch: i64) -> RunHandle<'a, Mock> {
    RunHandle { store, backend, run_id: run, epoch, call_timeout: Duration::from_millis(200) }
}

#[test]
fn create_is_idempotent_and_rejects_a_reused_key() {
    let store = store();
    let (first, created) = store.create_run(PROJECT, "key-1", "m1", "i1").unwrap();
    assert!(created);
    let (again, created) = store.create_run(PROJECT, "key-1", "m1", "i1").unwrap();
    assert!(!created);
    assert_eq!(first.run_id, again.run_id);
    assert_eq!(store.create_run(PROJECT, "key-1", "m2", "i1"), Err(StoreError::KeyReused));
    assert_eq!(store.list(PROJECT).unwrap().len(), 1);
}

#[test]
fn an_exact_retry_is_answered_before_the_revision_check() {
    let store = store();
    let (run, epoch) = running(&store, REPO);
    let view = store.view(&run).unwrap().unwrap();
    let stop = cmd("stop-1", view.revision, CommandKind::Stop);
    let first = store.command(&run, &stop).unwrap();
    assert!(!first.deduplicated);
    assert_eq!(first.run.state, RunState::Stopped);
    // Same key and payload, now with a stale revision: deduplicated, not applied again.
    let retry = store.command(&run, &stop).unwrap();
    assert!(retry.deduplicated);
    assert_eq!(retry.run.revision, first.run.revision);
    // Same key with another payload is rejected.
    let mut other = stop.clone();
    other.note = Some("other".into());
    assert_eq!(store.command(&run, &other), Err(StoreError::KeyReused));
    // A new key with the stale revision is a conflict.
    assert_eq!(store.command(&run, &cmd("stop-2", view.revision, CommandKind::Resume)), Err(StoreError::Stale));
    let _ = epoch;
}

#[tokio::test]
async fn gate_refuses_without_mandate_unknown_tools_and_foreign_repositories() {
    let store = store();
    let backend = Mock::new(Mode::Ok);
    // No decision yet: queued → running without mandate or repository.
    let (view, _) = store.create_run(PROJECT, "k", "m1", "i1").unwrap();
    let epoch = store.claim(&view.run_id).unwrap();
    let h = handle(&store, &backend, &view.run_id, epoch);
    assert!(matches!(h.execute("create_process_model", args(json!({"title": "x"})), true).await, Outcome::Refused { .. }));
    // Reads work in a running run.
    assert!(matches!(h.execute("find_models", args(json!({})), true).await, Outcome::Done { op_id: None, .. }));

    let (run, epoch) = running(&store, REPO);
    let h = handle(&store, &backend, &run, epoch);
    let before = backend.count();
    for (tool, a) in [
        ("delete_model", json!({"repositoryId": REPO})),
        ("execute_relation", json!({"repositoryId": REPO})),
        ("unlock_write_repository", json!({"repositoryId": REPO})),
        ("a_tool_from_the_future", json!({})),
        // Top-level and nested foreign repository ids.
        ("create_process_model", json!({"repositoryId": OTHER, "title": "x"})),
        ("create_process_model", json!({"title": "x", "body": {"nested": [{"targetRepositoryId": OTHER}]}})),
        ("create_process_model", json!({"repositoryId": "not-a-uuid"})),
        ("lock_write_repository", json!({"repositoryId": REPO, "extra": 1})),
    ] {
        let outcome = h.execute(tool, args(a), true).await;
        assert!(matches!(outcome, Outcome::Refused { .. }), "{tool}: {outcome:?}");
    }
    assert_eq!(backend.count(), before, "no refused call may reach the backend");
    // An allowed call gets the bound repository injected and is journaled.
    let ok = h.execute("create_process_model", args(json!({"title": "Sälj"})), true).await;
    assert!(matches!(ok, Outcome::Done { op_id: Some(_), .. }), "{ok:?}");
    let (_, sent) = backend.calls.lock().unwrap().last().cloned().unwrap();
    assert_eq!(sent["repositoryId"], REPO);
    assert!(store.view(&run).unwrap().unwrap().unresolved_operations.is_empty());
}

#[tokio::test]
async fn a_timeout_is_unknown_and_blocks_further_writes_until_reconciled() {
    let store = store();
    let backend = Mock::new(Mode::Hang);
    let (run, epoch) = running(&store, REPO);
    let h = handle(&store, &backend, &run, epoch);
    let outcome = h.execute("create_process_model", args(json!({"title": "A"})), true).await;
    let Outcome::Unknown { op_id, .. } = outcome else { panic!("{outcome:?}") };
    assert_eq!(backend.count(), 1);
    backend.set(Mode::Ok);
    let next = h.execute("create_process_model", args(json!({"title": "A"})), true).await;
    assert!(matches!(next, Outcome::Refused { .. }), "{next:?}");
    assert_eq!(backend.count(), 1, "no resend after an unknown outcome");
    let view = store.view(&run).unwrap().unwrap();
    assert_eq!(view.unresolved_operations.len(), 1);
    assert_eq!(view.unresolved_operations[0].state, "unknown");

    // Stop, then resume: the run reconciles; the old worker can no longer write.
    let stopped = store.command(&run, &cmd("s", view.revision, CommandKind::Stop)).unwrap().run;
    assert_eq!(stopped.state, RunState::Stopped);
    assert_eq!(stopped.stop_info.unwrap().unknown_writes, 1);
    assert!(store.reserved_by(REPO).unwrap().is_some(), "an unknown write keeps the reservation");
    let resumed = store.command(&run, &cmd("r", stopped.revision, CommandKind::Resume)).unwrap().run;
    assert_eq!(resumed.state, RunState::Reconciling);
    let stale = h.execute("create_process_model", args(json!({"title": "B"})), true).await;
    assert!(matches!(stale, Outcome::Refused { .. }));
    let new_epoch = store.current_epoch(&run).unwrap();
    assert!(store.finish_reconcile(&run, new_epoch).is_err(), "unresolved write blocks");
    store.resolve_operation(&run, new_epoch, &op_id, false, json!({"readBack": "model absent"})).unwrap();
    let back = store.finish_reconcile(&run, new_epoch).unwrap();
    assert_eq!(back.state, RunState::Running);
    assert!(back.unresolved_operations.is_empty());
    let h2 = handle(&store, &backend, &run, new_epoch);
    assert!(matches!(
        h2.execute("create_process_model", args(json!({"title": "A"})), true).await,
        Outcome::Done { .. }
    ));
}

#[tokio::test]
async fn stop_during_a_send_waits_for_the_call_and_blocks_the_next_one() {
    let store = store();
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let backend = Arc::new(Mock::new(Mode::Hold(entered.clone(), release.clone())));
    let (run, epoch) = running(&store, REPO);
    let call = {
        let (store, backend, run) = (store.clone(), backend.clone(), run.clone());
        tokio::spawn(async move {
            let h = RunHandle { store: &store, backend: &*backend, run_id: &run, epoch, call_timeout: Duration::from_secs(5) };
            h.execute("create_process_model", args(json!({"title": "A"})), true).await
        })
    };
    entered.notified().await;
    let view = store.view(&run).unwrap().unwrap();
    assert_eq!(view.unresolved_operations.len(), 1);
    let stopping = store.command(&run, &cmd("s", view.revision, CommandKind::Stop)).unwrap().run;
    assert_eq!(stopping.state, RunState::Stopping);
    // The next write is blocked at once, whatever the worker believes.
    let h = handle(&store, &backend, &run, epoch);
    assert!(matches!(h.execute("create_process_model", args(json!({"title": "B"})), true).await, Outcome::Refused { .. }));
    assert_eq!(backend.count(), 1);
    // Not stopped while a call is in flight.
    let (_, stopped) = store.settle_stop(&run, false).unwrap();
    assert!(!stopped);
    release.notify_one();
    assert!(matches!(call.await.unwrap(), Outcome::Done { .. }));
    let (view, stopped) = store.settle_stop(&run, false).unwrap();
    assert!(stopped);
    assert_eq!(view.state, RunState::Stopped);
    assert_eq!(view.stop_info.unwrap().unknown_writes, 0);
    assert!(store.reserved_by(REPO).unwrap().is_none(), "a clean stop releases the repository");
}

#[test]
fn giving_up_on_a_stop_marks_calls_in_flight_unknown() {
    let store = store();
    let (run, epoch) = running(&store, REPO);
    let intent = store::OpIntent {
        tool: "create_process_model".into(),
        class: ToolClass::Create,
        repository_id: REPO.into(),
        target: None,
        args_digest: "d".into(),
        summary: "x".into(),
    };
    store.begin_operation(&run, epoch, &intent).unwrap();
    let view = store.view(&run).unwrap().unwrap();
    store.command(&run, &cmd("s", view.revision, CommandKind::Stop)).unwrap();
    let (view, stopped) = store.settle_stop(&run, true).unwrap();
    assert!(stopped);
    assert_eq!(view.stop_info.unwrap().unknown_writes, 1);
    assert_eq!(view.unresolved_operations[0].state, "unknown");
}

#[test]
fn restart_after_intent_never_resumes_a_writing_run_by_itself() {
    let store = store();
    let (run, epoch) = running(&store, REPO);
    let intent = store::OpIntent {
        tool: "create_process_model".into(),
        class: ToolClass::Create,
        repository_id: REPO.into(),
        target: None,
        args_digest: "d".into(),
        summary: "x".into(),
    };
    store.begin_operation(&run, epoch, &intent).unwrap();
    assert_eq!(store.recover_on_start().unwrap(), vec![run.clone()]);
    let view = store.view(&run).unwrap().unwrap();
    assert_eq!(view.state, RunState::Stopped);
    assert_eq!(view.unresolved_operations[0].state, "unknown");
    assert_eq!(view.stop_info.unwrap().unknown_writes, 1);
    // Nothing is active any more: a second start does not touch it.
    assert!(store.recover_on_start().unwrap().is_empty());
    assert!(store.begin_operation(&run, epoch, &intent).is_err());
}

#[test]
fn a_decision_survives_restart_and_is_bound_to_the_run() {
    let dir = std::env::temp_dir().join(format!("ims-run-test-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("runs.sqlite3");
    let run = {
        let store = Store::open(&path).unwrap();
        let (view, _) = store.create_run(PROJECT, "k", "m1", "i1").unwrap();
        let epoch = store.claim(&view.run_id).unwrap();
        store
            .request_decision(&view.run_id, epoch, &DecisionRequest {
                title: "G3".into(), summary: "Godkänn piloten".into(), evidence: vec!["a1".into()],
                repository_id: Some(REPO.into()), classes: vec![ToolClass::Modify], area: None,
            })
            .unwrap();
        view.run_id
    };
    let store = Store::open(&path).unwrap();
    assert_eq!(store.recover_on_start().unwrap(), vec![run.clone()]);
    let view = store.view(&run).unwrap().unwrap();
    assert_eq!(view.state, RunState::WaitingForDecision, "a pending decision keeps waiting");
    let mut approve = cmd("a", view.revision, CommandKind::Approve);
    approve.decision_id = Some("wrong".into());
    assert_eq!(store.command(&run, &approve), Err(StoreError::Stale));
    approve.decision_id = Some(view.pending_decision.unwrap().decision_id);
    approve.idempotency_key = "a2".into();
    let done = store.command(&run, &approve).unwrap();
    assert_eq!(done.run.state, RunState::Running);
    assert_eq!(done.run.mandate.unwrap().classes, vec![ToolClass::Modify]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn only_one_run_may_reserve_a_repository() {
    let store = store();
    let (first, _) = running(&store, REPO);
    let (view, _) = store.create_run(PROJECT, "k2", "m1", "i1").unwrap();
    let epoch = store.claim(&view.run_id).unwrap();
    let denied = store.request_decision(&view.run_id, epoch, &DecisionRequest {
        title: "Skriv".into(), summary: "x".into(), evidence: vec![], repository_id: Some(REPO.into()),
        classes: vec![ToolClass::Create], area: None,
    });
    assert_eq!(denied, Err(StoreError::Reserved(first)));
}

#[test]
fn request_changes_opens_only_a_bounded_revision_mandate() {
    let store = store();
    let (view, _) = store.create_run(PROJECT, "k", "m1", "i1").unwrap();
    let epoch = store.claim(&view.run_id).unwrap();
    let decision = store
        .request_decision(&view.run_id, epoch, &DecisionRequest {
            title: "G3".into(), summary: "Pilot".into(), evidence: vec![], repository_id: Some(REPO.into()),
            classes: vec![ToolClass::Create, ToolClass::Modify], area: Some("Sälj".into()),
        })
        .unwrap();
    let waiting = store.view(&view.run_id).unwrap().unwrap();
    let mut change = cmd("c", waiting.revision, CommandKind::RequestChanges);
    change.decision_id = Some(decision.decision_id.clone());
    assert!(store.command(&view.run_id, &change).is_err(), "a note is required");
    change.note = Some("Byt namn på rollerna".into());
    let done = store.command(&view.run_id, &change).unwrap().run;
    let mandate = done.mandate.unwrap();
    assert!(mandate.revision_only);
    assert_eq!(mandate.classes, vec![ToolClass::Modify]);
    assert_eq!(store.latest_decision_note(&view.run_id).unwrap().unwrap().1, "Byt namn på rollerna");
}

#[tokio::test]
async fn fork_from_a_checkpoint_leaves_the_source_run_and_its_repository_alone() {
    let store = store();
    let backend = Mock::new(Mode::Ok);
    let (run, epoch) = running(&store, REPO);
    store.save_artifact(&run, epoch, "pilot-design", "design", "{\"v\":1}", &json!(["s1"])).unwrap();
    let h = handle(&store, &backend, &run, epoch);
    assert!(matches!(h.execute("create_process_model", args(json!({"title": "A"})), true).await, Outcome::Done { .. }));
    let cp = store.save_checkpoint(&run, epoch, "Pilot klar", true).unwrap();
    assert!(cp.verified);
    store.save_artifact(&run, epoch, "pilot-design", "design", "{\"v\":2}", &json!(["s1"])).unwrap();
    let source = store.view(&run).unwrap().unwrap();
    let mut fork = cmd("f", source.revision, CommandKind::ForkFromCheckpoint);
    fork.checkpoint_id = Some(cp.checkpoint_id.clone());
    let outcome = store.command(&run, &fork).unwrap();
    let forked = outcome.forked.unwrap();
    assert_eq!(forked.state, RunState::Queued);
    assert_eq!(forked.repository_id, None, "the branch gets no repository and no mandate");
    assert!(forked.mandate.is_none());
    assert_eq!(forked.forked_from.unwrap().checkpoint_id, cp.checkpoint_id);
    assert_eq!(forked.artifacts.len(), 1);
    let (_, content, _) = store.artifact(&forked.run_id, &forked.artifacts[0].artifact_id).unwrap().unwrap();
    assert_eq!(content, "{\"v\":1}", "the branch gets the checkpoint's design, not later edits");
    let after = store.view(&run).unwrap().unwrap();
    assert_eq!(after.repository_id.as_deref(), Some(REPO));
    assert_eq!(after.state, RunState::Running);
    // A retry returns the same new run.
    let retry = store.command(&run, &fork).unwrap();
    assert!(retry.deduplicated);
    assert_eq!(retry.forked.unwrap().run_id, forked.run_id);
    assert_eq!(store.list(PROJECT).unwrap().len(), 2);
}

#[test]
fn events_follow_a_cursor_and_report_a_gap() {
    let store = store();
    let (run, epoch) = running(&store, REPO);
    store.report_step(&run, epoch, "Inventerar").unwrap();
    let all = store.events_after(&run, 0, 100).unwrap();
    assert!(all.events.windows(2).all(|w| w[0].seq + 1 == w[1].seq));
    let view = store.view(&run).unwrap().unwrap();
    assert_eq!(all.next_after, view.event_seq);
    assert_eq!(all.snapshot_revision, view.revision);
    assert!(!all.gap);
    let tail = store.events_after(&run, all.next_after, 100).unwrap();
    assert!(tail.events.is_empty());
    assert!(store.events_after(&run, all.next_after + 50, 100).unwrap().gap);
    assert!(all.events.iter().any(|e| e.kind == "step.changed"));
}

#[test]
fn a_replaced_worker_cannot_report() {
    let store = store();
    let (run, epoch) = running(&store, REPO);
    let view = store.view(&run).unwrap().unwrap();
    store.command(&run, &cmd("s", view.revision, CommandKind::Stop)).unwrap();
    assert!(store.report_step(&run, epoch, "late").is_err());
    assert!(store.complete(&run, epoch, "done").is_err());
}

/// A scripted agent: asks for a decision, then writes one model and completes.
pub(crate) struct Scripted {
    pub(crate) backend: Arc<Mock>,
    pub(crate) repository: String,
}

impl engine::AgentFactory for Scripted {
    fn start(&self, job: engine::Job) -> engine::BoxFuture {
        let backend = self.backend.clone();
        let repository = self.repository.clone();
        Box::pin(async move {
            let store = &job.store;
            let (run, epoch) = (job.run_id.as_str(), job.epoch);
            match job.mode {
                engine::Mode::Fresh => {
                    let _ = store.report_step(run, epoch, "Läser uppdraget");
                    let _ = store.save_artifact(run, epoch, "pilot-design", "design", "{\"processes\":[]}", &json!(["s1"]));
                    let _ = store.request_decision(
                        run,
                        epoch,
                        &DecisionRequest {
                            title: "Börja bygga piloten".into(),
                            summary: "Designen är klar.".into(),
                            evidence: vec![],
                            repository_id: Some(repository),
                            classes: vec![ToolClass::Create, ToolClass::Modify],
                            area: Some("Sälj".into()),
                        },
                    );
                }
                engine::Mode::Continue => {
                    let _ = store.report_step(run, epoch, "Bygger piloten");
                    let h = RunHandle { store, backend: &*backend, run_id: run, epoch, call_timeout: Duration::from_secs(5) };
                    let outcome = h.execute("create_process_model", args(json!({"title": "Sälj"})), true).await;
                    if matches!(outcome, Outcome::Done { .. }) && !job.cancel.is_cancelled() {
                        let _ = store.record_model(run, epoch, "m-1", "Sälj", true);
                        let _ = store.save_checkpoint(run, epoch, "Pilot klar", true);
                        let _ = store.complete(run, epoch, "Piloten är byggd och verifierad");
                    }
                }
                engine::Mode::Reconcile => {
                    let _ = store.block(run, epoch, "Inte skriptad", json!({}));
                }
            }
        })
    }
}

fn fixtures_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ims_run")
}

/// Contract guard: the fixtures B builds against must deserialize into the real types.
#[test]
fn contract_fixtures_deserialize_into_the_run_types() {
    let dir = fixtures_dir();
    for name in ["run-active", "run-waiting-for-decision", "run-unknown-write", "run-stopped", "run-forked"] {
        let text = std::fs::read_to_string(dir.join(format!("{name}.json"))).unwrap();
        let view: RunView = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(serde_json::to_value(&view).unwrap(), serde_json::from_str::<Value>(&text).unwrap(), "{name} round trip");
    }
    let page: EventPage = serde_json::from_str(&std::fs::read_to_string(dir.join("events-page.json")).unwrap()).unwrap();
    assert!(!page.events.is_empty());
}

/// Regenerates the fixtures: `UPDATE_IMS_FIXTURES=1 cargo test generate_ims_fixtures`.
#[tokio::test]
async fn generate_ims_fixtures() {
    if std::env::var_os("UPDATE_IMS_FIXTURES").is_none() {
        return;
    }
    fn stable(mut value: Value) -> Value {
        // Fixed times and ids make the files reviewable.
        fn walk(value: &mut Value, ids: &mut std::collections::HashMap<String, String>) {
            match value {
                Value::Object(map) => {
                    for (key, inner) in map.iter_mut() {
                        if matches!(key.as_str(), "createdAt" | "updatedAt" | "at" | "requestedAt" | "confirmedAt") && inner.is_number() {
                            *inner = json!(1_780_000_000_000_i64);
                        } else {
                            walk(inner, ids);
                        }
                    }
                }
                Value::Array(items) => items.iter_mut().for_each(|i| walk(i, ids)),
                Value::String(text) if uuid::Uuid::parse_str(text).is_ok() => {
                    let n = ids.len() + 1;
                    let fixed = ids.entry(text.clone()).or_insert_with(|| format!("00000000-0000-4000-8000-{n:012}")).clone();
                    *text = fixed;
                }
                _ => {}
            }
        }
        walk(&mut value, &mut Default::default());
        value
    }
    let write = |name: &str, value: Value| {
        let dir = fixtures_dir();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{name}.json")), serde_json::to_string_pretty(&stable(value)).unwrap() + "\n").unwrap();
    };
    let store = store();
    let backend = Mock::new(Mode::Ok);

    let (active, epoch) = running(&store, REPO);
    store.report_step(&active, epoch, "Bygger piloten: Sälj").unwrap();
    store.save_artifact(&active, epoch, "pilot-design", "design", "{}", &json!(["src-1"])).unwrap();
    handle(&store, &backend, &active, epoch).execute("create_process_model", args(json!({"title": "Sälj"})), true).await;
    store.record_model(&active, epoch, "model-1", "Sälj", true).unwrap();
    store.save_checkpoint(&active, epoch, "Pilot klar", true).unwrap();
    write("events-page", json!(store.events_after(&active, 0, 100).unwrap()));
    write("run-active", json!(store.view(&active).unwrap().unwrap()));

    let (view, _) = store.create_run(PROJECT, "w", "m1", "i1").unwrap();
    let e = store.claim(&view.run_id).unwrap();
    store.report_step(&view.run_id, e, "Piloten är byggd").unwrap();
    store.request_decision(&view.run_id, e, &DecisionRequest {
        title: "Godkänn piloten (G3)".into(), summary: "Sälj-piloten har byggts och verifierats.".into(),
        evidence: vec!["artifact:pilot-design".into()], repository_id: Some(OTHER.into()),
        classes: vec![ToolClass::Create, ToolClass::Modify], area: Some("Sälj".into()),
    }).unwrap();
    write("run-waiting-for-decision", json!(store.view(&view.run_id).unwrap().unwrap()));

    let hanging = Mock::new(Mode::Hang);
    let other_repo = "44444444-4444-4444-8444-444444444444";
    let (unknown, e) = running(&store, other_repo);
    handle(&store, &hanging, &unknown, e).execute("create_process_model", args(json!({"title": "Support"})), true).await;
    let v = store.view(&unknown).unwrap().unwrap();
    let stopped = store.command(&unknown, &cmd("s", v.revision, CommandKind::Stop)).unwrap().run;
    write("run-unknown-write", json!(stopped));

    let (clean, e) = running(&store, "55555555-5555-4555-8555-555555555555");
    store.save_checkpoint(&clean, e, "Före utbyggnad", true).unwrap();
    let v = store.view(&clean).unwrap().unwrap();
    let stopped = store.command(&clean, &cmd("s", v.revision, CommandKind::Stop)).unwrap().run;
    write("run-stopped", json!(stopped));
    let mut fork = cmd("f", stopped.revision, CommandKind::ForkFromCheckpoint);
    fork.checkpoint_id = Some(stopped.last_checkpoint.unwrap().checkpoint_id);
    let forked = store.command(&clean, &fork).unwrap().forked.unwrap();
    write("run-forked", json!(forked));
}
