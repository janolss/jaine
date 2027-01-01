use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Map, Value, json};
use tokio::sync::Notify;

use super::engine;
use super::gate::{Backend, BackendError, Outcome, RunHandle};
use super::store::Store;
use super::*;

const PROJECT: &str = "11111111-1111-4111-8111-111111111111";
pub(crate) const REPO: &str = "22222222-2222-4222-8222-222222222222";
const OTHER: &str = "33333333-3333-4333-8333-333333333333";

fn agent() -> AgentChoice {
    AgentChoice {
        provider: "ollama".into(),
        model: "test".into(),
        reasoning_effort: None,
        reasoning_by_phase: Default::default(),
    }
}

fn store() -> Arc<Store> {
    Arc::new(Store::open_memory())
}

#[test]
fn retry_respects_the_actual_model_scale() {
    let next = super::agent::next_effort;
    let binary = json!({"supportedReasoningEfforts":["on","off"],"defaultReasoningEffort":"off"});
    assert_eq!(next(None, &binary).as_deref(), Some("on"));
    assert_eq!(next(Some("off"), &binary).as_deref(), Some("on"));
    assert_eq!(next(Some("on"), &binary), None);
    assert_eq!(next(Some("low"), &binary), None);
    assert_eq!(next(Some("low"), &json!({})), None);
    let meta = json!({"supportedReasoningEfforts":["high","low"]});
    assert_eq!(next(Some("low"), &meta).as_deref(), Some("high"));
    assert_eq!(next(Some("high"), &meta), None);
    assert_eq!(next(None, &meta), None);
    assert_eq!(
        next(
            Some("low"),
            &json!({"supportedReasoningEfforts":["low","custom","high"]})
        ),
        None
    );
}

#[test]
fn a_template_may_be_excluded_after_it_was_read() {
    let store = store();
    let (run, _) = store
        .create_run(PROJECT, "templates", "m1", "ims-plan-v3", &agent())
        .unwrap();
    let id = &run.run_id;
    let epoch = store.claim(id).unwrap();
    let sources: Vec<_> = [
        ("t", "Stöd/Mall Beslutsunderlag.docx"),
        ("r", "Stöd/Rutin.docx"),
    ]
    .map(|(source_id, name)| inventory::SourceEntry {
        source_id: source_id.into(),
        name: name.into(),
        status: "readable".into(),
        chars: 80,
    })
    .into();
    store.remember_manifest(id, epoch, &sources).unwrap();
    for source in &sources {
        store
            .set_source_progress(
                id,
                &source.source_id,
                inventory::Progress::default().after(0, None),
            )
            .unwrap();
    }
    store
        .exclude_source(id, epoch, "t", Some("Mall utan arbete"))
        .unwrap();
    let refused = store
        .exclude_source(id, epoch, "r", Some("Mall"))
        .unwrap_err();
    assert!(refused.to_string().contains("noFlows"), "{refused}");
    let c = json!(store.coverage(id).unwrap());
    assert_eq!(c["excluded"], 1);
    assert_eq!(c["started"], 1);
}

#[test]
fn manifest_counts_survive_resume_and_distinguish_exceptions_from_inventory() {
    let store = store();
    let (run, _) = store
        .create_run(PROJECT, "coverage", "m1", "ims-plan-v3", &agent())
        .unwrap();
    let id = &run.run_id;
    let epoch = store.claim(id).unwrap();
    assert!(store.coverage(id).unwrap().is_none());
    let sources: Vec<_> = (0..253)
        .map(|i| inventory::SourceEntry {
            source_id: i.to_string(),
            name: format!("dokument-{i}.pdf"),
            status: "readable".into(),
            chars: 80,
        })
        .collect();
    store.remember_manifest(id, epoch, &sources).unwrap();
    assert!(
        store
            .exclude_source(id, epoch, "unknown", Some("Mall"))
            .is_err()
    );
    assert!(store.exclude_source(id, epoch, "1", Some(" ")).is_err());
    for (i, s) in sources.iter().enumerate() {
        if i >= 248 {
            store
                .exclude_source(id, epoch, &s.source_id, Some("Tom mall"))
                .unwrap();
            continue;
        }
        store
            .set_source_progress(
                id,
                &s.source_id,
                inventory::Progress::default().after(0, None),
            )
            .unwrap();
        let flows = if i < 69 {
            vec![inventory::Flow {
                id: i.to_string(),
                name: "Rutin".into(),
                start: "A".into(),
                end: "B".into(),
                steps: vec!["A".into(), "B".into()],
                roles: vec![],
                section: String::new(),
                documents: vec![],
            }]
        } else {
            vec![]
        };
        store
            .save_inventory(
                id,
                &inventory::Inventoried {
                    source_id: s.source_id.clone(),
                    name: s.name.clone(),
                    flows,
                    no_flows: if i < 69 { String::new() } else { "Krav".into() },
                },
            )
            .unwrap();
    }
    store.remember_manifest(id, epoch, &sources).unwrap();
    let c = &store.statistics(id).unwrap()["sourceCoverage"];
    assert_eq!(c["withFlows"], 69);
    assert_eq!(c["withoutFlows"], 179);
    assert_eq!(c["inventoried"], 248);
    assert_eq!(c["accounted"], 253);
    assert_eq!(c["excluded"], 5);
    assert_eq!(c["exceptions"][4]["name"], "dokument-252.pdf");
    store.exclude_source(id, epoch, "252", None).unwrap();
    assert_eq!(json!(store.coverage(id).unwrap())["pending"], 1);
    store
        .set_source_progress(id, "251", inventory::Progress::default().after(0, Some(12)))
        .unwrap();
    assert!(
        store
            .exclude_source(id, epoch, "251", Some("Mall"))
            .is_err()
    );
    let c = json!(store.coverage(id).unwrap());
    assert_eq!(c["started"], 1);
    assert_eq!(c["excluded"], 3);
    let request = DecisionRequest {
        title: "Granska".into(),
        summary: "Klart".into(),
        evidence: vec![],
        repository_id: None,
        classes: vec![],
        area: None,
        new_repository: None,
        languages: vec![],
        options: vec![],
    };
    let refused = store
        .request_decision_with_identity(id, epoch, &request, None, Some("preparation_review"))
        .unwrap_err();
    assert!(
        refused.to_string().contains("ims_source_coverage"),
        "{refused}"
    );
    let sources = store
        .save_artifact(id, epoch, "sources", "analysis", "Källor", &json!([]))
        .unwrap();
    store
        .record_plan_evidence(id, epoch, "sources", &sources.artifact_id)
        .unwrap();
    let details = store
        .current_source_details(id, &sources.artifact_id)
        .unwrap()
        .unwrap();
    assert!(details.contains("dokument-250.pdf") && !details.contains("dokument-251.pdf"));
    assert_eq!(
        store.artifact(id, &sources.artifact_id).unwrap().unwrap().1,
        "Källor"
    );
}

#[test]
fn process_coverage_requires_the_requested_rows_and_reachable_models() {
    let id = "44444444-4444-4444-8444-444444444444";
    let expected = json!([{"title":"Pilot"}]);
    let result = json!({"data":{"allPass":true,"total":1,"rows":[{"expected":{"title":"Pilot"},"pass":true,"covered":true,"reachableFromRoot":true,"matches":[{"modelId":id}]}]}});
    assert_eq!(
        super::agent::process_coverage_of(&result, &expected, id),
        Some((1, vec![id.to_owned()], true))
    );
    assert!(super::agent::process_coverage_of(&result, &json!([{"title":"Annan"}]), id).is_none());
    let mut inconsistent = result.clone();
    inconsistent["data"]["allPass"] = json!(false);
    assert!(super::agent::process_coverage_of(&inconsistent, &expected, id).is_none());
    let mut failed = result.clone();
    failed["data"]["rows"][0]["covered"] = json!(false);
    assert!(
        !super::agent::process_coverage_of(&failed, &expected, id)
            .unwrap()
            .2
    );
    let mut exception = result.clone();
    exception["data"]["allPass"] = json!(false);
    exception["data"]["rows"][0]["pass"] = json!(false);
    exception["data"]["rows"][0]["reachableFromRoot"] = json!(false);
    assert!(
        super::agent::process_coverage_of(&exception, &expected, id)
            .unwrap()
            .2,
        "unreachable covered models are handled by explicit navigation exceptions"
    );
}

#[test]
fn navigation_exceptions_need_a_model_and_a_reason() {
    let reachable = vec!["model-a".to_owned()];
    assert!(store::navigation_model_covered(&reachable, &[], "model-a"));
    assert!(!store::navigation_model_covered(&reachable, &[], "model-b"));
    assert!(!store::navigation_model_covered(
        &reachable,
        &[json!({"modelId":"model-b","reason":" "})],
        "model-b"
    ));
    assert!(store::navigation_model_covered(
        &reachable,
        &[json!({"modelId":"model-b","reason":"Källunderlag saknas"})],
        "model-b"
    ));
}

#[test]
fn navigation_review_requires_the_requested_root_and_valid_tree() {
    let root = "44444444-4444-4444-8444-444444444444";
    let child = "55555555-5555-4555-8555-555555555555";
    let valid =
        json!({"data":{"roots":[{"modelId":root,"children":[{"modelId":child,"children":[]}]}]}});
    assert_eq!(
        super::agent::navigation_models_of(&valid, root).unwrap(),
        vec![root.to_owned(), child.to_owned()]
    );
    assert!(super::agent::navigation_models_of(&valid, child).is_none());
    assert!(
        super::agent::navigation_models_of(&json!({"data":{"roots":[{"modelId":root}]}}), root)
            .is_none()
    );
}

#[test]
fn document_review_requires_complete_nonempty_multilingual_evidence() {
    let valid = json!({"data":{"allPass":true,"truncated":false,"documentCount":2,"languageIds":["sv","en"],"checkedCount":4,"rootCount":1}});
    assert_eq!(super::agent::document_review_of(&valid), (true, 2, 2));
    for (field, value) in [
        ("checkedCount", json!(3)),
        ("truncated", json!(true)),
        ("allPass", json!(false)),
        ("rootCount", json!(0)),
        ("languageIds", json!(["sv", "sv"])),
    ] {
        let mut invalid = valid.clone();
        invalid["data"][field] = value;
        assert!(!super::agent::document_review_of(&invalid).0, "{field}");
    }
    assert!(!super::agent::document_review_of(&json!({"data":{"allPass":true}})).0);
}

#[test]
fn plan_evidence_tracks_current_artifact_and_blocks_incomplete_delivery() {
    let store = store();
    let (run, _) = store
        .create_run(PROJECT, "plan-items", "m1", "ims-plan-v2", &agent())
        .unwrap();
    let epoch = store.claim(&run.run_id).unwrap();
    assert_eq!(
        store.view(&run.run_id).unwrap().unwrap().plan_items.len(),
        11
    );
    assert!(store.complete(&run.run_id, epoch, "klar").is_err());
    let first = store
        .save_artifact(
            &run.run_id,
            epoch,
            "källor",
            "analysis",
            "Inventering",
            &json!(["source-1"]),
        )
        .unwrap();
    let view = store
        .record_plan_evidence(&run.run_id, epoch, "sources", &first.artifact_id)
        .unwrap();
    assert_eq!(view.plan_items[0].status, "done");
    store
        .save_artifact(
            &run.run_id,
            epoch,
            "källor",
            "analysis",
            "Uppdaterad inventering",
            &json!(["source-1"]),
        )
        .unwrap();
    assert_eq!(
        store.view(&run.run_id).unwrap().unwrap().plan_items[0].status,
        "stale"
    );
    assert!(
        store
            .record_plan_evidence(&run.run_id, epoch, "sources", &first.artifact_id)
            .is_err()
    );
    assert!(store.complete(&run.run_id, epoch, "klar").is_err());
}

#[test]
fn pilot_write_requires_current_preparation_approval() {
    let store = store();
    let (run, _) = store
        .create_run(PROJECT, "pilot-gates", "m1", "ims-plan-v3", &agent())
        .unwrap();
    let epoch = store.claim(&run.run_id).unwrap();
    let mut ids = Vec::new();
    for item in [
        "sources",
        "register",
        "preparation",
        "design",
        "pilot_scope",
    ] {
        let artifact = store
            .save_artifact(&run.run_id, epoch, item, "analysis", "underlag", &json!([]))
            .unwrap();
        store
            .record_plan_evidence(&run.run_id, epoch, item, &artifact.artifact_id)
            .unwrap();
        ids.push(artifact.artifact_id);
    }
    let pilot = DecisionRequest {
        title: "Pilot".into(),
        summary: "Skriv pilot".into(),
        evidence: ids[3..5].to_vec(),
        repository_id: Some(REPO.into()),
        classes: vec![ToolClass::Create],
        area: None,
        new_repository: None,
        languages: vec![],
        options: Vec::new(),
    };
    assert!(
        store
            .request_decision_with_identity(&run.run_id, epoch, &pilot, None, Some("pilot_write"))
            .is_err()
    );
    let review = DecisionRequest {
        title: "Underlag".into(),
        summary: "Granska".into(),
        evidence: ids.clone(),
        repository_id: None,
        classes: vec![],
        area: None,
        new_repository: None,
        languages: vec![],
        options: Vec::new(),
    };
    let decision = store
        .request_decision_with_identity(
            &run.run_id,
            epoch,
            &review,
            None,
            Some("preparation_review"),
        )
        .unwrap();
    let waiting = store.view(&run.run_id).unwrap().unwrap();
    let mut approve = cmd("approve-prep", waiting.revision, CommandKind::Approve);
    approve.decision_id = Some(decision.decision_id);
    store.command(&run.run_id, &approve).unwrap();
    let epoch = store.current_epoch(&run.run_id).unwrap();
    store
        .save_artifact(
            &run.run_id,
            epoch,
            "preparation",
            "analysis",
            "ändrat",
            &json!([]),
        )
        .unwrap();
    assert!(
        store
            .request_decision_with_identity(&run.run_id, epoch, &pilot, None, Some("pilot_write"))
            .is_err()
    );
}

#[test]
fn a_preparation_review_that_also_creates_the_repository_counts_as_both() {
    let store = store();
    let (run, _) = store
        .create_run(PROJECT, "review-and-create", "m1", "ims-plan-v3", &agent())
        .unwrap();
    let mut epoch = store.claim(&run.run_id).unwrap();
    let mut ids = Vec::new();
    for item in [
        "sources",
        "register",
        "preparation",
        "design",
        "pilot_scope",
    ] {
        let content = if item == "pilot_scope" {
            r#"{"pilotTitle":"Pilot"}"#
        } else {
            "underlag"
        };
        let artifact = store
            .save_artifact(&run.run_id, epoch, item, "analysis", content, &json!([]))
            .unwrap();
        store
            .record_plan_evidence(&run.run_id, epoch, item, &artifact.artifact_id)
            .unwrap();
        ids.push(artifact.artifact_id);
    }
    let new = NewRepository {
        name: "Nytt IMS".into(),
        primary_locale: "sv_SE".into(),
        secondary_locale: None,
    };
    store
        .remember_manifest(
            &run.run_id,
            epoch,
            &[
                inventory::SourceEntry {
                    source_id: "s1".into(),
                    name: "Mall.pdf".into(),
                    status: "readable".into(),
                    chars: 100,
                },
                inventory::SourceEntry {
                    source_id: "s2".into(),
                    name: "Skadad.pdf".into(),
                    status: "unreadable".into(),
                    chars: 0,
                },
            ],
        )
        .unwrap();
    store
        .exclude_source(&run.run_id, epoch, "s1", Some("Tom mall"))
        .unwrap();
    let both = DecisionRequest {
        title: "Förberedelse".into(),
        summary: "Granska och skapa".into(),
        evidence: ids.clone(),
        repository_id: None,
        classes: vec![],
        area: None,
        new_repository: Some(new),
        languages: vec!["sv_SE".into()],
        options: Vec::new(),
    };
    let decision = store
        .request_decision_with_identity(&run.run_id, epoch, &both, None, Some("preparation_review"))
        .unwrap();
    assert!(decision.summary.contains("0 av 2 inventerade"));
    assert!(decision.summary.contains("1 undantagna, 1 oläsbara"));
    assert!(decision.summary.contains("Mall.pdf") && decision.summary.contains("Skadad.pdf"));
    let mut approve = cmd(
        "both",
        store.view(&run.run_id).unwrap().unwrap().revision,
        CommandKind::Approve,
    );
    approve.decision_id = Some(decision.decision_id);
    store.command(&run.run_id, &approve).unwrap();
    assert!(store.pending_provision(&run.run_id).unwrap().is_some());
    epoch = store.current_epoch(&run.run_id).unwrap();
    let pilot = DecisionRequest {
        title: "Pilot".into(),
        summary: "Skapa".into(),
        evidence: ids[3..].to_vec(),
        repository_id: Some(REPO.into()),
        classes: vec![ToolClass::Create, ToolClass::Modify],
        area: None,
        new_repository: None,
        languages: vec![],
        options: Vec::new(),
    };
    store
        .request_decision_with_identity(&run.run_id, epoch, &pilot, None, Some("pilot_write"))
        .unwrap();
}

/// A run whose pilot write has been approved.
fn template_source() -> inventory::SourceEntry {
    inventory::SourceEntry {
        source_id: "t".into(),
        name: "Stöd/Mall GSPR checklista v1.0.docx".into(),
        status: "readable".into(),
        chars: 80,
    }
}

/// A modelM8 that answers each tool as the filing of documents expects.
#[derive(Default)]
struct FilingBackend {
    calls: std::sync::Mutex<Vec<(String, Value)>>,
    /// The next link_document is refused, as when the connection to 2c8 is lost once.
    lose_one: std::sync::atomic::AtomicBool,
}

impl FilingBackend {
    fn tools(&self) -> Vec<String> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .map(|(tool, _)| tool.clone())
            .collect()
    }
}

impl Backend for FilingBackend {
    async fn call(&self, tool: &str, args: Value) -> Result<Value, BackendError> {
        if tool == "list_languages" {
            return Ok(json!({"data": [
                {"uuid": "en", "name": "English"},
                {"uuid": "sv", "name": "Svenska", "defaultLanguage": true},
            ]}));
        }
        self.calls.lock().unwrap().push((tool.to_owned(), args));
        if tool == "link_document"
            && self
                .lose_one
                .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            return Err(BackendError::Rejected("the connection was lost".into()));
        }
        Ok(match tool {
            "list_document_types" => {
                json!({"data": {"documentTypes": [{"uuid": "policy", "title": "Policy"}]}})
            }
            "create_document_type" => json!({"data": {"uuid": "template"}}),
            "link_document" => json!({"data": {"documentId": "doc"}}),
            "apply_model_proposal" => json!({"data": {"modelId": MODEL_A, "placed": [
                {"title": "GSPR checklista", "objectType": "core_document", "symbolId": "d1", "kind": "usedBy"},
                {"title": "Okänd blankett", "objectType": "core_document", "symbolId": "d2", "kind": "usedBy"},
            ]}}),
            "review_process_model" => {
                json!({"modelId": MODEL_A, "summary": {"errorCount": 0, "warningCount": 0}})
            }
            _ => json!({"ok": true}),
        })
    }
}

fn approved_pilot(key: &str) -> (Arc<Store>, String, i64) {
    approved_pilot_in(key, &[])
}

/// A run with the five items the preparation decision rests on, the pilot "Pilot" chosen.
fn prepared(key: &str) -> (Arc<Store>, String, i64, Vec<String>) {
    let store = store();
    let (run, _) = store
        .create_run(PROJECT, key, "m1", "ims-plan-v3", &agent())
        .unwrap();
    let epoch = store.claim(&run.run_id).unwrap();
    let mut ids = Vec::new();
    for item in [
        "sources",
        "register",
        "preparation",
        "design",
        "pilot_scope",
    ] {
        let content = if item == "pilot_scope" {
            r#"{"pilotTitle":"Pilot"}"#
        } else {
            "underlag"
        };
        let artifact = store
            .save_artifact(&run.run_id, epoch, item, "analysis", content, &json!([]))
            .unwrap();
        store
            .record_plan_evidence(&run.run_id, epoch, item, &artifact.artifact_id)
            .unwrap();
        ids.push(artifact.artifact_id);
    }
    (store, run.run_id, epoch, ids)
}

fn approve_pending(store: &Store, run: &str, key: &str) {
    let view = store.view(run).unwrap().unwrap();
    let mut approve = cmd(key, view.revision, CommandKind::Approve);
    approve.decision_id = view.pending_decision.map(|d| d.decision_id);
    store.command(run, &approve).unwrap();
}

fn pilot_mandate(store: &Store, run: &str) -> Option<Value> {
    let view = store.view(run).unwrap().unwrap();
    let mandate = view.mandate?;
    store
        .decision_history(run)
        .unwrap()
        .into_iter()
        .find(|d| d["decision"]["decisionId"] == mandate.decision_id.as_str())
}

#[test]
fn the_preparation_needs_the_design_and_the_pilot() {
    let (store, run, epoch, ids) = prepared("prep-without-pilot");
    let request = DecisionRequest {
        title: "Förberedelse".into(),
        summary: "Granska".into(),
        evidence: ids[..3].to_vec(),
        repository_id: Some(REPO.into()),
        classes: vec![],
        area: None,
        new_repository: None,
        languages: vec!["sv_SE".into()],
        options: Vec::new(),
    };
    let refused = store
        .request_decision_with_identity(&run, epoch, &request, None, Some("preparation_review"))
        .unwrap_err();
    assert!(refused.to_string().contains("current evidence for design"));
}

#[test]
fn approving_the_preparation_lets_the_pilot_be_built_in_the_new_repository() {
    let (store, run, epoch, ids) = prepared("prep-with-new-repository");
    let request = DecisionRequest {
        title: "Förberedelse".into(),
        summary: "**Omfattning**\n- allt".into(),
        evidence: ids.clone(),
        repository_id: None,
        classes: vec![],
        area: None,
        new_repository: Some(NewRepository {
            name: "T7-6".into(),
            primary_locale: "sv_SE".into(),
            secondary_locale: None,
        }),
        languages: vec!["sv_SE".into()],
        options: Vec::new(),
    };
    let decision = store
        .request_decision_with_identity(&run, epoch, &request, None, Some("preparation_review"))
        .unwrap();
    assert_eq!(decision.pilot_title.as_deref(), Some("Pilot"));
    assert!(decision.summary.starts_with(
        "Godkänner du förberedelserna, att repot T7-6 skapas och att piloten \"Pilot\" byggs?"
    ));
    approve_pending(&store, &run, "prep-new");
    // Nothing may be written before the repository exists.
    assert!(store.view(&run).unwrap().unwrap().mandate.is_none());
    let epoch = store.current_epoch(&run).unwrap();
    assert_eq!(
        store
            .finish_provision(&run, epoch, REPO)
            .unwrap()
            .as_deref(),
        Some("Pilot")
    );
    let granted = pilot_mandate(&store, &run).expect("the pilot may be built");
    assert_eq!(granted["status"], "approved");
    assert_eq!(granted["decision"]["purpose"], "pilot_write");
    assert_eq!(granted["decision"]["pilotTitle"], "Pilot");
    assert_eq!(granted["decision"]["repositoryId"], REPO);
    let view = store.view(&run).unwrap().unwrap();
    assert!(
        view.phases
            .iter()
            .any(|p| p.id == "preparation" && p.status == "done")
    );
    assert!(
        view.phases
            .iter()
            .any(|p| p.id == "pilot_review" && p.status == "current")
    );
    // The pilot is not asked about a second time.
    let again = DecisionRequest {
        title: "Pilot".into(),
        summary: "Skapa".into(),
        evidence: ids[3..].to_vec(),
        repository_id: Some(REPO.into()),
        classes: vec![ToolClass::Create, ToolClass::Modify],
        area: None,
        new_repository: None,
        languages: vec![],
        options: Vec::new(),
    };
    let refused = store
        .request_decision_with_identity(&run, epoch, &again, None, Some("pilot_write"))
        .unwrap_err();
    assert!(refused.to_string().contains("already covers"), "{refused}");
}

#[test]
fn approving_the_preparation_lets_the_pilot_be_built_in_an_existing_repository() {
    let (store, run, epoch, ids) = prepared("prep-with-repository");
    let request = DecisionRequest {
        title: "Förberedelse".into(),
        summary: "**Omfattning**\n- allt".into(),
        evidence: ids,
        repository_id: Some(REPO.into()),
        classes: vec![],
        area: None,
        new_repository: None,
        languages: vec!["sv_SE".into()],
        options: Vec::new(),
    };
    let decision = store
        .request_decision_with_identity(&run, epoch, &request, None, Some("preparation_review"))
        .unwrap();
    assert!(
        decision
            .summary
            .starts_with("Godkänner du förberedelserna och att piloten \"Pilot\" byggs?")
    );
    approve_pending(&store, &run, "prep-existing");
    let granted = pilot_mandate(&store, &run).expect("the pilot may be built");
    assert_eq!(granted["decision"]["purpose"], "pilot_write");
    assert_eq!(
        store
            .pilot_to_set_up(&run, granted["decision"]["decisionId"].as_str().unwrap())
            .unwrap()
            .as_deref(),
        Some("Pilot")
    );
}

fn approved_pilot_in(key: &str, languages: &[&str]) -> (Arc<Store>, String, i64) {
    approved_pilot_at(key, languages, REPO, "Pilot", None)
}

fn approved_pilot_at(
    key: &str,
    languages: &[&str],
    repository: &str,
    pilot_title: &str,
    register: Option<&Value>,
) -> (Arc<Store>, String, i64) {
    let store = store();
    let (run, _) = store
        .create_run(PROJECT, key, "m1", "ims-plan-v3", &agent())
        .unwrap();
    let mut epoch = store.claim(&run.run_id).unwrap();
    let mut ids = Vec::new();
    for item in [
        "sources",
        "register",
        "preparation",
        "design",
        "pilot_scope",
    ] {
        let content = if item == "pilot_scope" {
            json!({"pilotTitle": pilot_title}).to_string()
        } else if item == "register" {
            register.map_or_else(|| "underlag".to_owned(), Value::to_string)
        } else {
            "underlag".to_owned()
        };
        let artifact = store
            .save_artifact(&run.run_id, epoch, item, "analysis", &content, &json!([]))
            .unwrap();
        store
            .record_plan_evidence(&run.run_id, epoch, item, &artifact.artifact_id)
            .unwrap();
        ids.push(artifact.artifact_id);
    }
    let prep = DecisionRequest {
        title: "Förberedelse".into(),
        summary: "Granska".into(),
        evidence: ids.clone(),
        repository_id: None,
        classes: vec![],
        area: None,
        new_repository: None,
        languages: languages.iter().map(|l| (*l).to_owned()).collect(),
        options: Vec::new(),
    };
    let prep = store
        .request_decision_with_identity(&run.run_id, epoch, &prep, None, Some("preparation_review"))
        .unwrap();
    let mut approve = cmd(
        "smoke-prep",
        store.view(&run.run_id).unwrap().unwrap().revision,
        CommandKind::Approve,
    );
    approve.decision_id = Some(prep.decision_id);
    store.command(&run.run_id, &approve).unwrap();
    epoch = store.current_epoch(&run.run_id).unwrap();
    let pilot = DecisionRequest {
        title: "Pilot".into(),
        summary: "Skapa".into(),
        evidence: ids[3..].to_vec(),
        repository_id: Some(repository.into()),
        classes: vec![ToolClass::Create, ToolClass::Modify],
        area: None,
        new_repository: None,
        languages: vec![],
        options: Vec::new(),
    };
    let pilot = store
        .request_decision_with_identity(&run.run_id, epoch, &pilot, None, Some("pilot_write"))
        .unwrap();
    let mut approve = cmd(
        "smoke-pilot",
        store.view(&run.run_id).unwrap().unwrap().revision,
        CommandKind::Approve,
    );
    approve.decision_id = Some(pilot.decision_id);
    store.command(&run.run_id, &approve).unwrap();
    epoch = store.current_epoch(&run.run_id).unwrap();
    (store, run.run_id, epoch)
}

#[test]
fn the_agent_is_told_which_button_approved_a_choice() {
    let (store, run, epoch) = approved_pilot("chosen-button");
    let choice = |label: &str| crate::ims_run::DecisionOption {
        label: label.into(),
        consequence: format!("{label} sker."),
    };
    let asked = store
        .request_decision(
            &run,
            epoch,
            &DecisionRequest {
                title: "Dubbletterna".into(),
                summary: "Två processer har samma namn.".into(),
                evidence: vec![],
                repository_id: None,
                classes: vec![],
                area: None,
                new_repository: None,
                languages: vec![],
                options: vec![choice("Låt dem kvar"), choice("Åtgärda dubbletterna")],
            },
        )
        .unwrap();
    let mut approve = cmd(
        "first",
        store.view(&run).unwrap().unwrap().revision,
        CommandKind::Approve,
    );
    approve.decision_id = Some(asked.decision_id);
    store.command(&run, &approve).unwrap();
    assert_eq!(
        store.decision_history(&run).unwrap().last().unwrap()["note"],
        "Jag väljer: Låt dem kvar. Låt dem kvar sker."
    );
}

#[test]
fn a_preparation_review_is_refused_once_the_build_is_approved() {
    let (store, run, epoch) = approved_pilot("late-preparation");
    let evidence: Vec<String> = store
        .view(&run)
        .unwrap()
        .unwrap()
        .plan_items
        .into_iter()
        .filter(|item| {
            [
                "sources",
                "register",
                "preparation",
                "design",
                "pilot_scope",
            ]
            .contains(&item.id.as_str())
        })
        .filter_map(|item| item.artifact_id)
        .collect();
    let review = DecisionRequest {
        title: "test".into(),
        summary: "Test".into(),
        evidence,
        repository_id: None,
        classes: vec![],
        area: None,
        new_repository: None,
        languages: vec![],
        options: Vec::new(),
    };
    let repeated = store
        .request_decision_with_identity(&run, epoch, &review, None, Some("preparation_review"))
        .unwrap_err();
    assert!(repeated.to_string().contains("already approved"));
    // A changed preparation can be reviewed again until the build is approved.
    let revised = store
        .save_artifact(
            &run,
            epoch,
            "preparation",
            "analysis",
            "Ändrat underlag",
            &json!([]),
        )
        .unwrap();
    store
        .record_plan_evidence(&run, epoch, "preparation", &revised.artifact_id)
        .unwrap();
    let review = DecisionRequest {
        evidence: store.decision_evidence(&run, "preparation_review").unwrap(),
        ..review
    };
    let ask = |epoch| {
        store.request_decision_with_identity(&run, epoch, &review, None, Some("preparation_review"))
    };
    let first = ask(epoch).unwrap();
    let mut approve = cmd(
        "again",
        store.view(&run).unwrap().unwrap().revision,
        CommandKind::Approve,
    );
    approve.decision_id = Some(first.decision_id.clone());
    store.command(&run, &approve).unwrap();
    store.call_it_a_build_write(&first.decision_id);
    let refused = ask(store.current_epoch(&run).unwrap()).unwrap_err();
    assert!(format!("{refused:?}").contains("do not ask for a preparation review again"));
}

#[test]
fn a_kind_change_is_applied_when_the_user_approves_and_keeps_the_write_mandate() {
    let (store, run, epoch) = approved_pilot("kind-change");
    store.seed_work_items(&run, &[
        json!({"id":"map","name":"Huvudprocesskarta","level":"L1","kind":"flow","band":"core"}),
        json!({"id":"sales","name":"Sälja","level":"L1","kind":"detail","parent":"map","band":"core"}),
    ], None).unwrap();
    let request = DecisionRequest {
        title: "Byt typ".into(),
        summary: "Källorna har inga överlämningar.".into(),
        evidence: vec![],
        repository_id: None,
        classes: vec![],
        area: None,
        new_repository: None,
        languages: vec![],
        options: Vec::new(),
    };
    let ask = |epoch, item: &str, kind: &str| {
        store.request_decision_traced(
            &run,
            epoch,
            &request,
            None,
            None,
            None,
            Some(&super::KindChange {
                item_id: item.into(),
                kind: kind.into(),
                processes: vec![],
            }),
        )
    };
    assert!(
        ask(epoch, "sales", "grouping").is_err(),
        "a detail flow has no processes under it"
    );
    assert!(ask(epoch, "map", "flow").is_err(), "no change");
    let decision = ask(epoch, "map", "grouping").unwrap();
    assert!(
        decision
            .summary
            .contains("flödeskarta blir grupperad översikt"),
        "{}",
        decision.summary
    );
    let kind = |store: &Store| {
        store
            .work_items(&run)
            .unwrap()
            .into_iter()
            .find(|i| i.id == "map")
            .unwrap()
            .form
    };
    assert_eq!(
        kind(&store),
        "flow",
        "nothing changes before the user approves"
    );
    let mandate = store.view(&run).unwrap().unwrap().mandate;
    let mut approve = cmd(
        "kind",
        store.view(&run).unwrap().unwrap().revision,
        CommandKind::Approve,
    );
    approve.decision_id = Some(decision.decision_id);
    store.command(&run, &approve).unwrap();
    assert_eq!(kind(&store), "grouping");
    assert_eq!(store.view(&run).unwrap().unwrap().mandate, mandate);
}

#[test]
fn a_kind_change_asked_without_kind_change_is_refused_with_the_one_to_send() {
    use store::WorkAction;
    let (store, run, epoch) = approved_pilot("unsent-kind-change");
    store.seed_work_items(&run, &[
        json!({"id":"audit","name":"Revision","level":"L1","kind":"flow"}),
        json!({"id":"plan","name":"Planera revision","level":"L2","kind":"detail","parent":"audit"}),
    ], None).unwrap();
    store
        .change_work_item(&run, epoch, WorkAction::Next(Some("audit")))
        .unwrap();
    let question = DecisionRequest {
        title: "Typbyte: Revision → grupperad översikt".into(),
        summary:
            "Får jag ändra typen för posten Revision från flödeskarta till grupperad översikt?"
                .into(),
        evidence: vec![],
        repository_id: None,
        classes: vec![],
        area: None,
        new_repository: None,
        languages: vec![],
        options: Vec::new(),
    };
    let epoch = store.current_epoch(&run).unwrap();
    let refused = store
        .request_decision_traced(&run, epoch, &question, None, None, None, None)
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains(r#"kindChange {"itemId":"audit","kind":"grouping"}"#),
        "{refused}"
    );
    assert!(
        store
            .view(&run)
            .unwrap()
            .unwrap()
            .pending_decision
            .is_none(),
        "nothing waits for the user"
    );
    // Sent as a kind change, the same question is asked, and it names no repository change.
    let decision = store
        .request_decision_traced(
            &run,
            epoch,
            &question,
            None,
            None,
            None,
            Some(&super::KindChange {
                item_id: "audit".into(),
                kind: "grouping".into(),
                processes: vec![],
            }),
        )
        .unwrap();
    assert!(decision.kind_change.is_some());
    assert_eq!(decision.previous_repository_id, None);
}

#[test]
fn a_question_that_names_no_repository_is_no_repository_change() {
    let (store, run, epoch) = approved_pilot("no-repository-change");
    let question = DecisionRequest {
        title: "Fråga".into(),
        summary: "Får jag lägga till tre rutor på kartan?".into(),
        evidence: vec![],
        repository_id: None,
        classes: vec![],
        area: None,
        new_repository: None,
        languages: vec![],
        options: Vec::new(),
    };
    let decision = store
        .request_decision_traced(&run, epoch, &question, None, None, None, None)
        .unwrap();
    assert_eq!(decision.previous_repository_id, None);
    assert_eq!(decision.previous_repository_name, None);
}

#[test]
fn a_plain_question_keeps_the_mandate_and_is_not_asked_again_unchanged() {
    let (store, run, epoch) = approved_pilot("plain-question");
    let mandate = store.view(&run).unwrap().unwrap().mandate;
    assert!(mandate.is_some());
    let question = DecisionRequest {
        title: "Typbyte".into(),
        summary: "Får jag göra kartan till en grupperad översikt?".into(),
        evidence: vec![],
        repository_id: None,
        classes: vec![],
        area: None,
        new_repository: None,
        languages: vec![],
        options: Vec::new(),
    };
    let ask = |request: &DecisionRequest| {
        let epoch = store.current_epoch(&run).unwrap();
        store.request_decision_traced(&run, epoch, request, None, None, None, None)
    };
    let answer = |decision: &PendingDecision, kind: CommandKind, note: Option<&str>| {
        let mut command = cmd(
            &decision.decision_id,
            store.view(&run).unwrap().unwrap().revision,
            kind,
        );
        command.decision_id = Some(decision.decision_id.clone());
        command.note = note.map(str::to_owned);
        store.command(&run, &command).unwrap().run
    };
    // The user asks for changes: the mandate stays as it was, not revision only.
    let first = store
        .request_decision_traced(&run, epoch, &question, None, None, None, None)
        .unwrap();
    let after = answer(
        &first,
        CommandKind::RequestChanges,
        Some("Ställ det som ett typbyte"),
    );
    assert_eq!(after.mandate, mandate);
    // The same question again is refused, with the user's answer in the refusal.
    let refused = ask(&question).unwrap_err().to_string();
    assert!(
        refused.contains("asks the same again unchanged"),
        "{refused}"
    );
    assert!(refused.contains("Ställ det som ett typbyte"), "{refused}");
    assert!(
        store
            .view(&run)
            .unwrap()
            .unwrap()
            .pending_decision
            .is_none(),
        "nothing waits for the user"
    );
    // A changed question is asked, and approving it takes nothing away either.
    let changed = DecisionRequest {
        summary: "Får jag behålla flödeskartan och rätta detaljflödena?".into(),
        ..question.clone()
    };
    let second = ask(&changed).unwrap();
    let after = answer(&second, CommandKind::Approve, None);
    assert_eq!(after.mandate, mandate);
    // Once the user approved something, the earlier question may be asked again.
    assert!(ask(&question).is_ok());
}

#[tokio::test]
async fn an_error_answer_goes_back_to_the_agent_and_never_stops_the_run() {
    let (store, run, epoch) = approved_pilot("error-answers");
    for why in [
        "Nothing was written to 2c8. No description type with an ID is available.",
        "MCP error -32602: Input validation error: Invalid arguments for tool run_ims_document_smoke",
        "2c8 API POST failed with 400",
    ] {
        let backend = Mock::new(Mode::RejectWith(why));
        let outcome = handle(&store, &backend, &run, epoch)
            .execute(
                "run_ims_document_smoke",
                args(json!({"sourceId":"source"})),
                true,
            )
            .await;
        let Outcome::Rejected { partial, .. } = &outcome else {
            panic!("{outcome:?}")
        };
        assert_eq!(*partial, why.starts_with("2c8 API"), "{why}");
        assert!(outcome.for_model("run_ims_document_smoke").contains(why));
    }
    let backend = Mock::new(Mode::Reply(
        json!({"data":{"passed":false,"cleanupVerified":false,"repositoryId":REPO,"failure":"länken saknas"}}),
    ));
    let h = handle(&store, &backend, &run, epoch);
    let failed = h
        .execute(
            "run_ims_document_smoke",
            args(json!({"sourceId":"source"})),
            true,
        )
        .await;
    assert!(
        failed
            .for_model("run_ims_document_smoke")
            .contains("länken saknas"),
        "{failed:?}"
    );
    // The pilot still needs a passed test, but nothing waits for a reconciliation.
    assert!(matches!(
        h.execute("create_process_model", args(json!({"title":"Pilot"})), true)
            .await,
        Outcome::Refused { .. }
    ));
    assert!(
        store
            .view(&run)
            .unwrap()
            .unwrap()
            .unresolved_operations
            .is_empty()
    );
    // A lost answer is still unknown.
    let silent = Mock::new(Mode::Hang);
    assert!(matches!(
        handle(&store, &silent, &run, epoch)
            .execute(
                "run_ims_document_smoke",
                args(json!({"sourceId":"source"})),
                true
            )
            .await,
        Outcome::Unknown { .. }
    ));
}

#[tokio::test]
async fn pilot_scope_binds_one_created_model_and_rejects_other_targets() {
    let store = store();
    let (run, _) = store
        .create_run(PROJECT, "pilot-scope", "m1", "ims-plan-v3", &agent())
        .unwrap();
    let mut epoch = store.claim(&run.run_id).unwrap();
    let mut ids = Vec::new();
    for item in [
        "sources",
        "register",
        "preparation",
        "design",
        "pilot_scope",
    ] {
        let content = match item {
            "pilot_scope" => r#"{"pilotTitle":"Pilotprocess","processId":"p1"}"#,
            "register" => {
                r#"{"processes":[{"id":"p1","name":"Pilotprocess","sourceIds":["source-1"]}]}"#
            }
            _ => "underlag",
        };
        let artifact = store
            .save_artifact(&run.run_id, epoch, item, "analysis", content, &json!([]))
            .unwrap();
        store
            .record_plan_evidence(&run.run_id, epoch, item, &artifact.artifact_id)
            .unwrap();
        ids.push(artifact.artifact_id);
    }
    let review = DecisionRequest {
        title: "Underlag".into(),
        summary: "Granska".into(),
        evidence: ids.clone(),
        repository_id: None,
        classes: vec![],
        area: None,
        new_repository: None,
        languages: vec![],
        options: Vec::new(),
    };
    let decision = store
        .request_decision_with_identity(
            &run.run_id,
            epoch,
            &review,
            None,
            Some("preparation_review"),
        )
        .unwrap();
    let mut approve = cmd(
        "approve-prep",
        store.view(&run.run_id).unwrap().unwrap().revision,
        CommandKind::Approve,
    );
    approve.decision_id = Some(decision.decision_id);
    store.command(&run.run_id, &approve).unwrap();
    epoch = store.current_epoch(&run.run_id).unwrap();
    let pilot = DecisionRequest {
        title: "Pilot".into(),
        summary: "Skapa pilot".into(),
        evidence: ids[3..5].to_vec(),
        repository_id: Some(REPO.into()),
        classes: vec![ToolClass::Create, ToolClass::Modify],
        area: None,
        new_repository: None,
        languages: vec![],
        options: Vec::new(),
    };
    let decision = store
        .request_decision_with_identity(&run.run_id, epoch, &pilot, None, Some("pilot_write"))
        .unwrap();
    assert_eq!(decision.pilot_title.as_deref(), Some("Pilotprocess"));
    let mut approve = cmd(
        "approve-pilot",
        store.view(&run.run_id).unwrap().unwrap().revision,
        CommandKind::Approve,
    );
    approve.decision_id = Some(decision.decision_id);
    store.command(&run.run_id, &approve).unwrap();
    epoch = store.current_epoch(&run.run_id).unwrap();
    // While the pilot is built the brief names only the pilot's sources.
    for (id, name) in [("source-1", "Praxis.docx"), ("source-2", "Annat.docx")] {
        store.note_source_read(&run.run_id, id, name).unwrap();
    }
    let listed = "Vald dokumentmapp: \"mapp\"\n- Praxis.docx (sourceId source-1; readable; 10 tecken)\n- Annat.docx (sourceId source-2; readable; 10 tecken)\nLäs med ims_source_list.";
    let ctx = super::agent::AgentContext {
        mission_text: "Skapa IMS".into(),
        sources: vec![],
        manifest_summary: listed.into(),
        tools: vec![],
    };
    let view = store.view(&run.run_id).unwrap().unwrap();
    let brief = super::context::joined(&super::context::brief(
        &store,
        &view,
        &ctx,
        engine::Mode::Continue,
        "",
    ));
    assert!(
        brief.contains("Vald dokumentmapp")
            && brief.contains("sourceId source-1")
            && brief.contains("Läs med ims_source_list."),
        "{brief}"
    );
    assert!(
        brief.contains("the pilot's sources, 1 of 2") && brief.contains("and 1 others"),
        "{brief}"
    );
    assert!(
        !brief.contains("source-2") && !brief.contains("Annat.docx"),
        "{brief}"
    );
    let make = |tool: &str, class: ToolClass, args: Value| store::OpIntent {
        tool: tool.into(),
        class,
        repository_id: REPO.into(),
        target: None,
        args_digest: "digest".into(),
        summary: tool.into(),
        args,
    };
    assert!(
        store
            .begin_operation(
                &run.run_id,
                epoch,
                &make(
                    "create_process_model",
                    ToolClass::Create,
                    json!({"title":"Annan"})
                )
            )
            .is_err()
    );
    assert!(
        store
            .begin_operation(
                &run.run_id,
                epoch,
                &make(
                    "create_process_model",
                    ToolClass::Create,
                    json!({"title":"Pilotprocess", "body":{}})
                )
            )
            .is_err()
    );
    assert!(
        store
            .begin_operation(
                &run.run_id,
                epoch,
                &make(
                    "create_process_model",
                    ToolClass::Create,
                    json!({"title":"Pilotprocess"})
                )
            )
            .is_err(),
        "pilot requires document smoke"
    );
    let backend = Mock::new(Mode::Reply(
        json!({"data":{"passed":true,"cleanupVerified":true,"reused":true,"allPass":true,"attachmentVerified":true,"repositoryId":REPO,"languageIds":["sv"],"documentTypeIds":["type"],"descriptionTypeIds":["description"],"documentId":"doc"}}),
    ));
    let smoke = handle(&store, &backend, &run.run_id, epoch).execute("run_ims_document_smoke", args(json!({"sourceId":"source-1", "relativePath":"source.pdf", "expectedSourceSha256":"digest"})), true).await;
    assert!(matches!(smoke, Outcome::Done { .. }), "{smoke:?}");
    assert_eq!(
        store.latest_smoke_source(&run.run_id).unwrap(),
        Some(("source-1".into(), "source.pdf".into(), "digest".into()))
    );
    let change = store
        .begin_operation(
            &run.run_id,
            epoch,
            &make("create_description_type", ToolClass::Create, json!({})),
        )
        .unwrap();
    store
        .finish_operation(&run.run_id, &change, store::OpResult::Succeeded, json!({}))
        .unwrap();
    assert!(
        store
            .begin_operation(
                &run.run_id,
                epoch,
                &make(
                    "create_process_model",
                    ToolClass::Create,
                    json!({"title":"Pilotprocess"})
                )
            )
            .is_err(),
        "changed document configuration invalidates the smoke result"
    );
    let smoke = handle(&store, &backend, &run.run_id, epoch).execute("run_ims_document_smoke", args(json!({"sourceId":"source-1", "relativePath":"source.pdf", "expectedSourceSha256":"digest"})), true).await;
    assert!(matches!(smoke, Outcome::Done { .. }), "{smoke:?}");
    let create = store
        .begin_operation(
            &run.run_id,
            epoch,
            &make(
                "create_process_model",
                ToolClass::Create,
                json!({"title":"Pilotprocess"}),
            ),
        )
        .unwrap();
    let model = "44444444-4444-4444-8444-444444444444";
    store
        .finish_operation(
            &run.run_id,
            &create,
            store::OpResult::Succeeded,
            json!({"pilotModelId":model,"createdModelId":model}),
        )
        .unwrap();
    assert!(store.created_model(&run.run_id, model).unwrap());
    assert!(!store.created_model(&run.run_id, OTHER).unwrap());
    assert!(
        store
            .begin_operation(
                &run.run_id,
                epoch,
                &make(
                    "create_process_model",
                    ToolClass::Create,
                    json!({"title":"Pilotprocess"})
                )
            )
            .is_err()
    );
    assert!(
        store
            .begin_operation(
                &run.run_id,
                epoch,
                &make(
                    "apply_model_proposal",
                    ToolClass::Create,
                    json!({"modelId":OTHER})
                )
            )
            .is_err()
    );
    assert!(
        store
            .begin_operation(
                &run.run_id,
                epoch,
                &make(
                    "apply_model_proposal",
                    ToolClass::Create,
                    json!({"modelId":model,"proposal":{"modelId":OTHER}})
                )
            )
            .is_err()
    );
    let apply = store
        .begin_operation(
            &run.run_id,
            epoch,
            &make(
                "apply_model_proposal",
                ToolClass::Create,
                json!({"modelId":model,"proposal":{}}),
            ),
        )
        .unwrap();
    store
        .finish_operation(&run.run_id, &apply, store::OpResult::Succeeded, json!({}))
        .unwrap();
    for tool in ["delete_canvas_edge", "delete_canvas_vertex"] {
        assert!(
            store
                .begin_operation(
                    &run.run_id,
                    epoch,
                    &make(tool, ToolClass::Modify, json!({"modelId":OTHER}))
                )
                .is_err(),
            "nothing is removed from a model the run did not create"
        );
        let removed = store
            .begin_operation(
                &run.run_id,
                epoch,
                &make(tool, ToolClass::Modify, json!({"modelId":model})),
            )
            .unwrap();
        store
            .finish_operation(&run.run_id, &removed, store::OpResult::Succeeded, json!({}))
            .unwrap();
    }
    // The user may ask for another description of an activity on the pilot, and of nothing else.
    let describe = |symbol: &str| {
        make(
            "update_symbol_description",
            ToolClass::Modify,
            json!({"symbolId":symbol,"descriptionTypeId":"d","body":{"content":{}}}),
        )
    };
    store
        .record_translation_review(&run.run_id, epoch, model, false, &["own".into()], &[])
        .unwrap();
    assert!(
        store
            .begin_operation(&run.run_id, epoch, &describe("other"))
            .is_err()
    );
    let described = store
        .begin_operation(&run.run_id, epoch, &describe("own"))
        .unwrap();
    store
        .finish_operation(
            &run.run_id,
            &described,
            store::OpResult::Succeeded,
            json!({}),
        )
        .unwrap();
    store
        .record_translation_review(&run.run_id, epoch, model, true, &["own".into()], &[])
        .unwrap();
    let refused = store
        .begin_operation(
            &run.run_id,
            epoch,
            &make(
                "link_document",
                ToolClass::Modify,
                json!({"symbolId":"s","documentIds":["d"]}),
            ),
        )
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains("link_documents_to_exclusive_model_symbol"),
        "{refused}"
    );
    // JAIne's own filing follows the same scope: the pilot's files are attached that way.
    store
        .remember_manifest(&run.run_id, epoch, &[template_source()])
        .unwrap();
    let backend = FilingBackend::default();
    let view = store.view(&run.run_id).unwrap().unwrap();
    let written = json!({"data": {"placed": [
        {"title": "GSPR checklista", "objectType": "core_document", "symbolId": "d1", "kind": "usedBy"},
    ]}});
    let (linked, note) = super::filing::link(
        &RunHandle {
            store: &store,
            backend: &backend,
            run_id: &run.run_id,
            epoch,
            call_timeout: Duration::from_secs(2),
        },
        &view,
        model,
        &written,
    )
    .await
    .unwrap_or_else(|_| panic!("linking failed"));
    assert_eq!(linked, 1, "{note}");
    assert_eq!(
        backend.tools().last().unwrap(),
        "link_documents_to_exclusive_model_symbol"
    );
    store
        .record_model(&run.run_id, epoch, model, "Pilotprocess", true)
        .unwrap();
    store
        .record_model_review(&run.run_id, epoch, model, 0, 0)
        .unwrap();
    let setup = store
        .save_artifact(
            &run.run_id,
            epoch,
            "repo",
            "evidence",
            "Kontrollerat",
            &json!([]),
        )
        .unwrap();
    store
        .record_plan_evidence(&run.run_id, epoch, "repository_setup", &setup.artifact_id)
        .unwrap();
    let built = store
        .save_artifact(
            &run.run_id,
            epoch,
            "pilot",
            "evidence",
            &json!({"pilotModelId":model}).to_string(),
            &json!([]),
        )
        .unwrap();
    store
        .record_plan_evidence(&run.run_id, epoch, "pilot_build", &built.artifact_id)
        .unwrap();
    let review = DecisionRequest {
        title: "Granska pilot".into(),
        summary: "Pilot".into(),
        evidence: vec![setup.artifact_id.clone(), built.artifact_id.clone()],
        repository_id: None,
        classes: vec![],
        area: None,
        new_repository: None,
        languages: vec![],
        options: Vec::new(),
    };
    let symbol = "77777777-7777-4777-8777-777777777777";
    let titles = |value: serde_json::Value| make("update_titles", ToolClass::Modify, value);
    assert!(
        store
            .begin_operation(
                &run.run_id,
                epoch,
                &titles(json!({"items":[{"symbolId":symbol,"title":"Audit"}]}))
            )
            .is_err(),
        "the pilot's symbols are unknown before a review"
    );
    store
        .record_translation_review(&run.run_id, epoch, model, false, &[symbol.into()], &[])
        .unwrap();
    let refused = store
        .request_decision_with_identity(&run.run_id, epoch, &review, None, Some("pilot_review"))
        .unwrap_err();
    assert!(refused.to_string().contains("update_titles"), "{refused}");
    for other in [
        json!({"items":[{"symbolId":OTHER,"title":"x"}]}),
        json!({"items":[{"modelId":OTHER,"title":"x"}]}),
        json!({"symbolId":OTHER,"title":"x"}),
        json!({"items":[{"edgeId":"e","title":"x"}]}),
    ] {
        assert!(
            store
                .begin_operation(&run.run_id, epoch, &titles(other.clone()))
                .is_err(),
            "{other}"
        );
    }
    let translate = store.begin_operation(&run.run_id, epoch, &titles(json!({"items":[{"symbolId":symbol,"title":"Audit"},{"modelId":model,"title":"Audit"},{"modelId":model,"edgeId":"e","title":"Yes"}]}))).unwrap();
    store
        .finish_operation(
            &run.run_id,
            &translate,
            store::OpResult::Succeeded,
            json!({}),
        )
        .unwrap();
    assert!(
        store
            .request_decision_with_identity(&run.run_id, epoch, &review, None, Some("pilot_review"))
            .is_err(),
        "a title change needs a new review"
    );
    store
        .record_model_review(&run.run_id, epoch, model, 9, 0)
        .unwrap();
    let refused = store
        .request_decision_with_identity(&run.run_id, epoch, &review, None, Some("pilot_review"))
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains("9 review error(s)") && refused.contains("business object"),
        "a pilot with review errors is not presented: {refused}"
    );
    store
        .record_model_review(&run.run_id, epoch, model, 0, 0)
        .unwrap();
    store
        .record_translation_review(
            &run.run_id,
            epoch,
            model,
            true,
            &[symbol.into()],
            &["Cinode CRM".into()],
        )
        .unwrap();
    let review = store
        .request_decision_with_identity(&run.run_id, epoch, &review, None, Some("pilot_review"))
        .unwrap();
    assert!(
        review.summary.contains("Cinode CRM"),
        "the user sees what was left untranslated"
    );
    let feedback_id = review.decision_id.clone();
    store
        .post_message(
            &run.run_id,
            "pilot-message",
            "Använd samma ansvar i alla processer",
        )
        .unwrap();
    let feedback_message = store.message_history(&run.run_id, 0, 10).unwrap()[0].0;
    let mut changes = cmd(
        "pilot-feedback",
        store.view(&run.run_id).unwrap().unwrap().revision,
        CommandKind::RequestChanges,
    );
    changes.decision_id = Some(feedback_id.clone());
    changes.note = Some("Förtydliga pilotprocessen".into());
    store.command(&run.run_id, &changes).unwrap();
    epoch = store.current_epoch(&run.run_id).unwrap();
    assert_eq!(
        store.take_messages(&run.run_id).unwrap()[0].0,
        feedback_message
    );
    let correction = store
        .begin_operation(
            &run.run_id,
            epoch,
            &make(
                "apply_model_proposal",
                ToolClass::Create,
                json!({"modelId":model,"proposal":{}}),
            ),
        )
        .unwrap();
    store
        .finish_operation(
            &run.run_id,
            &correction,
            store::OpResult::Succeeded,
            json!({}),
        )
        .unwrap();
    store
        .record_model_review(&run.run_id, epoch, model, 0, 0)
        .unwrap();
    let built = store
        .save_artifact(
            &run.run_id,
            epoch,
            "pilot",
            "evidence",
            &json!({"pilotModelId":model,"feedback":"förtydligad"}).to_string(),
            &json!([]),
        )
        .unwrap();
    store
        .record_plan_evidence(&run.run_id, epoch, "pilot_build", &built.artifact_id)
        .unwrap();
    let review = DecisionRequest {
        title: "Granska rättad pilot".into(),
        summary: "Pilot".into(),
        evidence: vec![setup.artifact_id.clone(), built.artifact_id.clone()],
        repository_id: None,
        classes: vec![],
        area: None,
        new_repository: None,
        languages: vec![],
        options: Vec::new(),
    };
    let review = store
        .request_decision_with_identity(&run.run_id, epoch, &review, None, Some("pilot_review"))
        .unwrap();
    let mut approve = cmd(
        "approve-pilot-review",
        store.view(&run.run_id).unwrap().unwrap().revision,
        CommandKind::Approve,
    );
    approve.decision_id = Some(review.decision_id.clone());
    store.command(&run.run_id, &approve).unwrap();
    epoch = store.current_epoch(&run.run_id).unwrap();
    let approval = store.save_artifact(&run.run_id, epoch, "pilotbeslut", "decision", &json!({"pilotBuildArtifactId":built.artifact_id, "pilotReviewDecisionId":review.decision_id, "feedbackDecisionIds":[feedback_id], "feedbackMessageSeqs":[], "decisions":[{"id":"shared-1","description":"Tillämpa pilotens återkoppling","appliesTo":"all","feedbackDecisionIds":[feedback_id],"feedbackMessageSeqs":[feedback_message]}]}).to_string(), &json!([])).unwrap();
    store
        .record_plan_evidence(&run.run_id, epoch, "pilot_approval", &approval.artifact_id)
        .unwrap();
    let build = DecisionRequest {
        title: "Bygg".into(),
        summary: "Fortsätt".into(),
        evidence: vec![approval.artifact_id],
        repository_id: Some(REPO.into()),
        classes: vec![ToolClass::Create],
        area: None,
        new_repository: None,
        languages: vec![],
        options: Vec::new(),
    };
    assert!(
        store
            .request_decision_with_identity(&run.run_id, epoch, &build, None, Some("build_write"))
            .is_err(),
        "pilot comments must be included"
    );
    let approval = store.save_artifact(&run.run_id, epoch, "pilotbeslut", "decision", &json!({"pilotBuildArtifactId":built.artifact_id, "pilotReviewDecisionId":review.decision_id, "feedbackDecisionIds":[feedback_id], "feedbackMessageSeqs":[feedback_message], "decisions":[{"id":"shared-1","description":"Tillämpa pilotens återkoppling","appliesTo":"all","feedbackDecisionIds":[feedback_id],"feedbackMessageSeqs":[feedback_message]}]}).to_string(), &json!([])).unwrap();
    store
        .record_plan_evidence(&run.run_id, epoch, "pilot_approval", &approval.artifact_id)
        .unwrap();
    let granted = store
        .mandate(&run.run_id)
        .unwrap()
        .expect("the approved pilot lets the rest be built once its decisions are documented");
    assert!(
        store
            .decision_history(&run.run_id)
            .unwrap()
            .iter()
            .any(|d| {
                d["decision"]["decisionId"] == granted.decision_id.as_str()
                    && d["decision"]["purpose"] == "build_write"
            })
    );
    epoch = store.current_epoch(&run.run_id).unwrap();
    let updated = store
        .save_artifact(
            &run.run_id,
            epoch,
            "pilot",
            "evidence",
            &json!({"pilotModelId":model,"changed":true}).to_string(),
            &json!([]),
        )
        .unwrap();
    assert!(
        store
            .begin_operation(
                &run.run_id,
                epoch,
                &make(
                    "create_process_model",
                    ToolClass::Create,
                    json!({"title":"Nästa"})
                )
            )
            .is_err(),
        "changed pilot invalidates expansion approval"
    );
    store
        .record_plan_evidence(&run.run_id, epoch, "pilot_build", &updated.artifact_id)
        .unwrap();
    let review = DecisionRequest {
        title: "Granska ändrad pilot".into(),
        summary: "Pilot".into(),
        evidence: vec![setup.artifact_id, updated.artifact_id.clone()],
        repository_id: None,
        classes: vec![],
        area: None,
        new_repository: None,
        languages: vec![],
        options: Vec::new(),
    };
    let review = store
        .request_decision_with_identity(&run.run_id, epoch, &review, None, Some("pilot_review"))
        .unwrap();
    let mut approve = cmd(
        "approve-pilot-review-2",
        store.view(&run.run_id).unwrap().unwrap().revision,
        CommandKind::Approve,
    );
    approve.decision_id = Some(review.decision_id.clone());
    store.command(&run.run_id, &approve).unwrap();
    epoch = store.current_epoch(&run.run_id).unwrap();
    let approval = store.save_artifact(&run.run_id, epoch, "pilotbeslut", "decision", &json!({"pilotBuildArtifactId":updated.artifact_id, "pilotReviewDecisionId":review.decision_id, "feedbackDecisionIds":[feedback_id], "feedbackMessageSeqs":[feedback_message], "decisions":[{"id":"shared-1","description":"Tillämpa pilotens återkoppling","appliesTo":"all","feedbackDecisionIds":[feedback_id],"feedbackMessageSeqs":[feedback_message]}]}).to_string(), &json!([])).unwrap();
    store
        .record_plan_evidence(&run.run_id, epoch, "pilot_approval", &approval.artifact_id)
        .unwrap();
    let granted = store
        .mandate(&run.run_id)
        .unwrap()
        .expect("the approved pilot lets the rest be built once its decisions are documented");
    assert!(
        store
            .decision_history(&run.run_id)
            .unwrap()
            .iter()
            .any(|d| {
                d["decision"]["decisionId"] == granted.decision_id.as_str()
                    && d["decision"]["purpose"] == "build_write"
            })
    );
    epoch = store.current_epoch(&run.run_id).unwrap();
    assert!(
        store
            .begin_operation(
                &run.run_id,
                epoch,
                &make(
                    "create_process_map",
                    ToolClass::Create,
                    json!({"title":"Ospårad karta"})
                )
            )
            .is_err(),
        "composite tools must not create untracked models"
    );
    // After the approval the pilot is changed in the build like every other model: renaming
    // one of its symbols or writing to the pilot itself takes no approval back, and the next
    // write goes through.
    for args in [
        json!({"items":[{"symbolId":"pilot-symbol","languageId":"sv_SE","title":"Nytt namn"}]}),
        json!({"modelId":model,"proposal":{}}),
    ] {
        let tool = if args.get("proposal").is_some() {
            "apply_model_proposal"
        } else {
            "update_titles"
        };
        let op = store
            .begin_operation(&run.run_id, epoch, &make(tool, ToolClass::Create, args))
            .unwrap();
        store
            .finish_operation(&run.run_id, &op, store::OpResult::Succeeded, json!({}))
            .unwrap();
    }
    let kept = store.view(&run.run_id).unwrap().unwrap();
    for item in ["pilot_build", "pilot_approval"] {
        assert!(
            kept.plan_items
                .iter()
                .any(|i| i.id == item && i.status == "done"),
            "{item} stays as approved"
        );
    }
    let next = store
        .begin_operation(
            &run.run_id,
            epoch,
            &make(
                "create_process_model",
                ToolClass::Create,
                json!({"title":"Nästa"}),
            ),
        )
        .expect("a change to the approved pilot does not stop the build");
    store
        .finish_operation(&run.run_id, &next, store::OpResult::Succeeded, json!({}))
        .unwrap();
    store
        .record_model_review(&run.run_id, epoch, model, 0, 0)
        .unwrap();
    // With every item done, JAIne writes the build and review evidence from its own records.
    store
        .seed_work_items(
            &run.run_id,
            &[json!({"id":"p1","name":"Pilotprocess","level":"L1","parent":"map","band":"core"})],
            Some(("p1", model)),
        )
        .unwrap();
    super::agent::register_build_evidence(&store, &run.run_id, epoch).unwrap();
    // A navigation exception the agent gives goes into JAIne's own review evidence and stays
    // there when JAIne writes it again.
    let orphan = json!({"modelId":"orphan-model","reason":"tom modell från före typbytet"});
    assert!(
        super::agent::agent_navigation_exceptions(
            &json!({"navigationExceptions":[{"modelId":"x"}]}).to_string()
        )
        .is_err()
    );
    assert_eq!(
        super::agent::agent_navigation_exceptions(
            &json!({"navigationExceptions":[orphan.clone()]}).to_string()
        )
        .unwrap(),
        vec![orphan.clone()]
    );
    super::agent::register_build_evidence_with(
        &store,
        &run.run_id,
        epoch,
        std::slice::from_ref(&orphan),
    )
    .unwrap();
    super::agent::register_build_evidence(&store, &run.run_id, epoch).unwrap();
    let review_now = store
        .artifact_by_name(&run.run_id, "review-evidence")
        .unwrap()
        .unwrap()
        .1;
    assert_eq!(
        serde_json::from_str::<Value>(&review_now).unwrap()["navigationExceptions"],
        json!([orphan])
    );
    let after = store.view(&run.run_id).unwrap().unwrap();
    let auto = |item: &str| {
        let id = after
            .plan_items
            .iter()
            .find(|i| i.id == item)
            .and_then(|i| i.artifact_id.clone())
            .expect("registered by JAIne");
        serde_json::from_str::<Value>(&store.artifact(&run.run_id, &id).unwrap().unwrap().1)
            .unwrap()
    };
    assert_eq!(auto("build")["processes"][0]["processId"], "p1");
    assert_eq!(
        auto("build")["processes"][0]["appliedDecisionIds"],
        json!(["shared-1"])
    );
    assert_eq!(auto("review")["models"][0]["modelId"], model);
    let built = store.save_artifact(&run.run_id, epoch, "bygge", "evidence", &json!({"processes":[{"processId":"p1","modelId":model,"pilotBuildArtifactId":updated.artifact_id,"pilotReviewDecisionId":review.decision_id,"appliedDecisionIds":[]}]}).to_string(), &json!([])).unwrap();
    store
        .record_plan_evidence(&run.run_id, epoch, "build", &built.artifact_id)
        .unwrap();
    let checked = store
        .save_artifact(
            &run.run_id,
            epoch,
            "granskning",
            "evidence",
            &json!({"models":[{"modelId":model,"errors":0,"warnings":0}]}).to_string(),
            &json!([]),
        )
        .unwrap();
    store
        .record_plan_evidence(&run.run_id, epoch, "review", &checked.artifact_id)
        .unwrap();
    let delivery = store
        .save_artifact(
            &run.run_id,
            epoch,
            "leverans",
            "evidence",
            "Leveransrapport",
            &json!([]),
        )
        .unwrap();
    store
        .record_plan_evidence(&run.run_id, epoch, "delivery", &delivery.artifact_id)
        .unwrap();
    store
        .record_document_review(&run.run_id, epoch, true, 1, 2)
        .unwrap();
    store
        .record_navigation_review(&run.run_id, epoch, model, &[model.into()])
        .unwrap();
    store
        .record_coverage_review(&run.run_id, epoch, model, 1, &[model.into()], true)
        .unwrap();
    let incomplete = DecisionRequest {
        title: "Granska leverans".into(),
        summary: "Leverans".into(),
        evidence: vec![built.artifact_id, checked.artifact_id, delivery.artifact_id],
        repository_id: None,
        classes: vec![],
        area: None,
        new_repository: None,
        languages: vec![],
        options: Vec::new(),
    };
    assert!(
        store
            .request_decision_with_identity(
                &run.run_id,
                epoch,
                &incomplete,
                None,
                Some("delivery_review")
            )
            .is_err(),
        "shared pilot decisions must be applied to every process"
    );
    let built = store.save_artifact(&run.run_id, epoch, "bygge", "evidence", &json!({"processes":[{"processId":"p1","modelId":model,"pilotBuildArtifactId":updated.artifact_id,"pilotReviewDecisionId":review.decision_id,"appliedDecisionIds":["shared-1"]}]}).to_string(), &json!([])).unwrap();
    store
        .record_plan_evidence(&run.run_id, epoch, "build", &built.artifact_id)
        .unwrap();
    let checked = store
        .save_artifact(
            &run.run_id,
            epoch,
            "granskning",
            "evidence",
            &json!({"models":[{"modelId":model,"errors":0,"warnings":0}]}).to_string(),
            &json!([]),
        )
        .unwrap();
    store
        .record_plan_evidence(&run.run_id, epoch, "review", &checked.artifact_id)
        .unwrap();
    let delivery = store
        .save_artifact(
            &run.run_id,
            epoch,
            "leverans",
            "evidence",
            "Leveransrapport",
            &json!([]),
        )
        .unwrap();
    store
        .record_plan_evidence(&run.run_id, epoch, "delivery", &delivery.artifact_id)
        .unwrap();
    assert!(
        store.complete(&run.run_id, epoch, "klar").is_err(),
        "delivery must be approved"
    );
    let review = DecisionRequest {
        title: "Granska leverans".into(),
        summary: "Leverans".into(),
        evidence: vec![built.artifact_id, checked.artifact_id, delivery.artifact_id],
        repository_id: None,
        classes: vec![],
        area: None,
        new_repository: None,
        languages: vec![],
        options: Vec::new(),
    };
    store
        .record_document_review(&run.run_id, epoch, false, 1, 2)
        .unwrap();
    assert!(
        store
            .request_decision_with_identity(
                &run.run_id,
                epoch,
                &review,
                None,
                Some("delivery_review")
            )
            .is_err(),
        "failed document checks block delivery"
    );
    store
        .record_document_review(&run.run_id, epoch, true, 1, 2)
        .unwrap();
    assert!(
        store
            .request_decision_with_identity(
                &run.run_id,
                epoch,
                &review,
                None,
                Some("delivery_review")
            )
            .is_err(),
        "changed build evidence invalidates process coverage"
    );
    store
        .record_coverage_review(&run.run_id, epoch, model, 1, &[model.into()], true)
        .unwrap();
    store.clear_navigation_review(&run.run_id, epoch).unwrap();
    assert!(
        store
            .request_decision_with_identity(
                &run.run_id,
                epoch,
                &review,
                None,
                Some("delivery_review")
            )
            .is_err(),
        "delivery requires a current navigation tree"
    );
    store
        .record_navigation_review(&run.run_id, epoch, model, &[model.into()])
        .unwrap();
    store.clear_coverage_review(&run.run_id, epoch).unwrap();
    assert!(
        store
            .request_decision_with_identity(
                &run.run_id,
                epoch,
                &review,
                None,
                Some("delivery_review")
            )
            .is_err(),
        "delivery requires process coverage"
    );
    store
        .record_coverage_review(&run.run_id, epoch, model, 1, &[model.into()], true)
        .unwrap();
    let review = store
        .request_decision_with_identity(&run.run_id, epoch, &review, None, Some("delivery_review"))
        .unwrap();
    let mut approve = cmd(
        "approve-delivery",
        store.view(&run.run_id).unwrap().unwrap().revision,
        CommandKind::Approve,
    );
    approve.decision_id = Some(review.decision_id);
    store.command(&run.run_id, &approve).unwrap();
    epoch = store.current_epoch(&run.run_id).unwrap();
    let state = store.view(&run.run_id).unwrap().unwrap();
    let evidence = |item: &str| {
        state
            .plan_items
            .iter()
            .find(|entry| entry.id == item)
            .unwrap()
            .artifact_id
            .clone()
            .unwrap()
    };
    let more = DecisionRequest {
        title: "Komplettera".into(),
        summary: "Uppdatera repo".into(),
        evidence: vec![evidence("pilot_approval")],
        repository_id: Some(REPO.into()),
        classes: vec![ToolClass::Create],
        area: None,
        new_repository: None,
        languages: vec![],
        options: Vec::new(),
    };
    let more = store
        .request_decision_with_identity(&run.run_id, epoch, &more, None, Some("build_write"))
        .unwrap();
    let mut approve = cmd(
        "approve-extra-write",
        store.view(&run.run_id).unwrap().unwrap().revision,
        CommandKind::Approve,
    );
    approve.decision_id = Some(more.decision_id);
    store.command(&run.run_id, &approve).unwrap();
    epoch = store.current_epoch(&run.run_id).unwrap();
    let write = store
        .begin_operation(
            &run.run_id,
            epoch,
            &make("create_document_type", ToolClass::Create, json!({})),
        )
        .unwrap();
    store
        .finish_operation(&run.run_id, &write, store::OpResult::Succeeded, json!({}))
        .unwrap();
    store
        .record_model_review(&run.run_id, epoch, model, 0, 0)
        .unwrap();
    store
        .record_document_review(&run.run_id, epoch, true, 1, 2)
        .unwrap();
    store
        .record_navigation_review(&run.run_id, epoch, model, &[model.into()])
        .unwrap();
    store
        .record_coverage_review(&run.run_id, epoch, model, 1, &[model.into()], true)
        .unwrap();
    assert!(
        store.complete(&run.run_id, epoch, "klar").is_err(),
        "approval before a later write cannot approve the changed delivery"
    );
    let current = store.view(&run.run_id).unwrap().unwrap();
    let evidence = |item: &str| {
        current
            .plan_items
            .iter()
            .find(|entry| entry.id == item)
            .unwrap()
            .artifact_id
            .clone()
            .unwrap()
    };
    let review = DecisionRequest {
        title: "Granska ändrad leverans".into(),
        summary: "Leverans".into(),
        evidence: vec![evidence("build"), evidence("review"), evidence("delivery")],
        repository_id: None,
        classes: vec![],
        area: None,
        new_repository: None,
        languages: vec![],
        options: Vec::new(),
    };
    let review = store
        .request_decision_with_identity(&run.run_id, epoch, &review, None, Some("delivery_review"))
        .unwrap();
    let mut approve = cmd(
        "approve-delivery-after-write",
        store.view(&run.run_id).unwrap().unwrap().revision,
        CommandKind::Approve,
    );
    approve.decision_id = Some(review.decision_id);
    store.command(&run.run_id, &approve).unwrap();
    epoch = store.current_epoch(&run.run_id).unwrap();
    let checkpoint = store
        .save_checkpoint(&run.run_id, epoch, "Verifierad leverans", true)
        .unwrap();
    let completed = store.complete(&run.run_id, epoch, "klar").unwrap();
    assert_eq!(completed.state, RunState::Completed);
    assert_eq!(completed.step.as_deref(), Some("Leveransen är klar"));
    let mut fork = cmd(
        "fork-plan",
        completed.revision,
        CommandKind::ForkFromCheckpoint,
    );
    fork.checkpoint_id = Some(checkpoint.checkpoint_id);
    let branch = store.command(&run.run_id, &fork).unwrap().forked.unwrap();
    assert_eq!(branch.repository_id.as_deref(), Some(REPO));
    assert!(branch.mandate.is_none());
    assert!(branch.models.iter().all(|model| !model.verified));
    assert!(branch.plan_items.iter().all(|item| item.status == "done"));
    assert_eq!(
        store.message_history(&branch.run_id, 0, 10).unwrap()[0].0,
        feedback_message
    );
    let (_, copied, _) = store
        .artifact(
            &branch.run_id,
            &branch
                .plan_items
                .iter()
                .find(|item| item.id == "pilot_approval")
                .unwrap()
                .artifact_id
                .clone()
                .unwrap(),
        )
        .unwrap()
        .unwrap();
    let copied: Value = serde_json::from_str(&copied).unwrap();
    assert_eq!(
        copied["pilotBuildArtifactId"],
        branch
            .plan_items
            .iter()
            .find(|item| item.id == "pilot_build")
            .unwrap()
            .artifact_id
            .clone()
            .unwrap()
    );
    let branch_epoch = store.claim(&branch.run_id).unwrap();
    let decision = DecisionRequest {
        title: "Bygg vidare".into(),
        summary: "Fortsätt".into(),
        evidence: vec![
            branch
                .plan_items
                .iter()
                .find(|item| item.id == "pilot_approval")
                .unwrap()
                .artifact_id
                .clone()
                .unwrap(),
        ],
        repository_id: Some(REPO.into()),
        classes: vec![ToolClass::Create],
        area: None,
        new_repository: None,
        languages: vec![],
        options: Vec::new(),
    };
    assert!(
        store
            .request_decision_with_identity(
                &branch.run_id,
                branch_epoch,
                &decision,
                None,
                Some("build_write")
            )
            .is_err(),
        "inherited pilot must be read back and reviewed"
    );
    store
        .record_model(&branch.run_id, branch_epoch, model, "Pilotprocess", true)
        .unwrap();
    store
        .record_model_review(&branch.run_id, branch_epoch, model, 0, 0)
        .unwrap();
    assert!(
        store
            .request_decision_with_identity(
                &branch.run_id,
                branch_epoch,
                &decision,
                None,
                Some("build_write")
            )
            .is_ok()
    );
}

fn cmd(key: &str, revision: i64, command: CommandKind) -> Command {
    Command {
        idempotency_key: key.into(),
        expected_revision: revision,
        command,
        decision_id: None,
        repository_id: None,
        checkpoint_id: None,
        note: None,
    }
}

fn args(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

/// A run that is running with an approved mandate on REPO. Returns (run id, epoch).
pub(crate) fn running(store: &Store, repo: &str) -> (String, i64) {
    let (view, _) = store
        .create_run(
            PROJECT,
            &format!("k{}", uuid::Uuid::new_v4()),
            "m1",
            "i1",
            &agent(),
        )
        .unwrap();
    let epoch = store.claim(&view.run_id).unwrap();
    let epoch = approve_writing(store, &view.run_id, epoch, repo);
    (view.run_id, epoch)
}

/// The person's yes to writing in this repository. The run goes on in a new epoch.
pub(crate) fn approve_writing(store: &Store, run: &str, epoch: i64, repo: &str) -> i64 {
    store
        .request_decision(
            run,
            epoch,
            &DecisionRequest {
                title: "Börja skriva".into(),
                summary: "Pilot".into(),
                evidence: vec![],
                repository_id: Some(repo.into()),
                classes: vec![ToolClass::Create, ToolClass::Modify, ToolClass::Lock],
                area: Some("Sälj".into()),
                new_repository: None,
                languages: vec![],
                options: Vec::new(),
            },
        )
        .unwrap();
    let waiting = store.view(run).unwrap().unwrap();
    assert_eq!(waiting.state, RunState::WaitingForDecision);
    let mut approve = cmd(
        &format!("a{}", uuid::Uuid::new_v4()),
        waiting.revision,
        CommandKind::Approve,
    );
    approve.decision_id = Some(waiting.pending_decision.unwrap().decision_id);
    let done = store.command(run, &approve).unwrap();
    assert_eq!(done.run.state, RunState::Running);
    store.current_epoch(run).unwrap()
}

#[derive(Clone)]
pub(crate) enum Mode {
    Ok,
    Reject,
    RejectWith(&'static str),
    Hang,
    /// Answers every call with this value.
    Reply(Value),
    /// Waits for the notify before answering.
    Hold(Arc<Notify>, Arc<Notify>),
    /// Answers by the tool that was called.
    Answer(fn(&str, &Value) -> Value),
}

pub(crate) struct Mock {
    pub(crate) calls: Mutex<Vec<(String, Value)>>,
    mode: Mutex<Mode>,
}

impl Mock {
    pub(crate) fn new(mode: Mode) -> Self {
        Self {
            calls: Mutex::new(vec![]),
            mode: Mutex::new(mode),
        }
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
        match tool {
            "list_languages" if matches!(*self.mode.lock().unwrap(), Mode::Answer(_)) => {
                return Ok(
                    json!({"data":[{"uuid":OTHER,"locale":"sv_SE","defaultLanguage":true}]}),
                );
            }
            "list_repositories" => {
                return Ok(
                    json!({"data":[{"uuid":REPO,"name":"Serverrepo"},{"uuid":OTHER,"name":"Annat repo"}]}),
                );
            }
            "list_languages" => {
                return Ok(
                    json!({"data":[{"locale":"sv_SE","defaultLanguage":true},{"locale":"en_GB"}]}),
                );
            }
            "find_models" if args.get("maxResults").and_then(Value::as_str) == Some("1") => {
                return Ok(json!({"models":[],"total":0}));
            }
            _ => {}
        }
        self.calls.lock().unwrap().push((tool.to_owned(), args));
        let mode = self.mode.lock().unwrap().clone();
        match mode {
            Mode::Ok => Ok(json!({"ok": true})),
            Mode::Reply(value) => Ok(value),
            Mode::Answer(answer) => Ok(answer(tool, &self.calls.lock().unwrap().last().unwrap().1)),
            Mode::Reject => Err(BackendError::Rejected("invalid".into())),
            Mode::RejectWith(why) => Err(BackendError::Rejected(why.into())),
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

fn handle<'a>(
    store: &'a Arc<Store>,
    backend: &'a Mock,
    run: &'a str,
    epoch: i64,
) -> RunHandle<'a, Mock> {
    RunHandle {
        store,
        backend,
        run_id: run,
        epoch,
        call_timeout: Duration::from_millis(200),
    }
}

#[test]
fn create_is_idempotent_and_rejects_a_reused_key() {
    let store = store();
    let (first, created) = store
        .create_run(PROJECT, "key-1", "m1", "i1", &agent())
        .unwrap();
    assert!(created);
    let (again, created) = store
        .create_run(PROJECT, "key-1", "m1", "i1", &agent())
        .unwrap();
    assert!(!created);
    assert_eq!(first.run_id, again.run_id);
    assert_eq!(
        store.create_run(PROJECT, "key-1", "m2", "i1", &agent()),
        Err(StoreError::KeyReused)
    );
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
    assert_eq!(
        store.command(&run, &cmd("stop-2", view.revision, CommandKind::Resume)),
        Err(StoreError::Stale)
    );
    let _ = epoch;
}

#[tokio::test]
async fn gate_refuses_without_mandate_unknown_tools_and_foreign_repositories() {
    let store = store();
    let backend = Mock::new(Mode::Ok);
    // No decision yet: queued → running without mandate or repository.
    let (view, _) = store
        .create_run(PROJECT, "k", "m1", "i1", &agent())
        .unwrap();
    let epoch = store.claim(&view.run_id).unwrap();
    let h = handle(&store, &backend, &view.run_id, epoch);
    assert!(matches!(
        h.execute("create_process_model", args(json!({"title": "x"})), true)
            .await,
        Outcome::Refused { .. }
    ));
    // Reads work in a running run.
    assert!(matches!(
        h.execute("find_models", args(json!({})), true).await,
        Outcome::Done { op_id: None, .. }
    ));

    let (run, epoch) = running(&store, REPO);
    let h = handle(&store, &backend, &run, epoch);
    let before = backend.count();
    for (tool, a) in [
        ("delete_model", json!({"repositoryId": REPO})),
        ("execute_relation", json!({"repositoryId": REPO})),
        ("unlock_write_repository", json!({"repositoryId": REPO})),
        ("a_tool_from_the_future", json!({})),
        // Top-level and nested foreign repository ids.
        (
            "create_process_model",
            json!({"repositoryId": OTHER, "title": "x"}),
        ),
        (
            "create_process_model",
            json!({"title": "x", "body": {"nested": [{"targetRepositoryId": OTHER}]}}),
        ),
        (
            "create_process_model",
            json!({"repositoryId": "not-a-uuid"}),
        ),
        (
            "lock_write_repository",
            json!({"repositoryId": REPO, "extra": 1}),
        ),
    ] {
        let outcome = h.execute(tool, args(a), true).await;
        assert!(
            matches!(outcome, Outcome::Refused { .. }),
            "{tool}: {outcome:?}"
        );
    }
    assert_eq!(
        backend.count(),
        before,
        "no refused call may reach the backend"
    );
    // An allowed call gets the bound repository injected and is journaled.
    let ok = h
        .execute("create_process_model", args(json!({"title": "Sälj"})), true)
        .await;
    assert!(matches!(ok, Outcome::Done { op_id: Some(_), .. }), "{ok:?}");
    let (_, sent) = backend.calls.lock().unwrap().last().cloned().unwrap();
    assert_eq!(sent["repositoryId"], REPO);
    assert!(
        store
            .view(&run)
            .unwrap()
            .unwrap()
            .unresolved_operations
            .is_empty()
    );
}

#[tokio::test]
async fn a_timeout_is_unknown_and_blocks_further_writes_until_reconciled() {
    let store = store();
    let backend = Mock::new(Mode::Hang);
    let (run, epoch) = running(&store, REPO);
    let h = handle(&store, &backend, &run, epoch);
    let outcome = h
        .execute("create_process_model", args(json!({"title": "A"})), true)
        .await;
    let Outcome::Unknown { op_id, .. } = outcome else {
        panic!("{outcome:?}")
    };
    assert_eq!(backend.count(), 1);
    backend.set(Mode::Ok);
    let next = h
        .execute("create_process_model", args(json!({"title": "A"})), true)
        .await;
    assert!(matches!(next, Outcome::Refused { .. }), "{next:?}");
    assert_eq!(backend.count(), 1, "no resend after an unknown outcome");
    let view = store.view(&run).unwrap().unwrap();
    assert_eq!(view.unresolved_operations.len(), 1);
    assert_eq!(view.unresolved_operations[0].state, "unknown");

    // Stop, then resume: the run reconciles; the old worker can no longer write.
    let stopped = store
        .command(&run, &cmd("s", view.revision, CommandKind::Stop))
        .unwrap()
        .run;
    assert_eq!(stopped.state, RunState::Stopped);
    assert_eq!(stopped.stop_info.unwrap().unknown_writes, 1);
    assert!(
        store.reserved_by(REPO).unwrap().is_some(),
        "an unknown write keeps the reservation"
    );
    let resumed = store
        .command(&run, &cmd("r", stopped.revision, CommandKind::Resume))
        .unwrap()
        .run;
    assert_eq!(resumed.state, RunState::Reconciling);
    let stale = h
        .execute("create_process_model", args(json!({"title": "B"})), true)
        .await;
    assert!(matches!(stale, Outcome::Refused { .. }));
    let new_epoch = store.current_epoch(&run).unwrap();
    assert!(
        store.finish_reconcile(&run, new_epoch).is_err(),
        "unresolved write blocks"
    );
    store
        .resolve_operation(
            &run,
            new_epoch,
            &op_id,
            false,
            json!({"readBack": "model absent"}),
        )
        .unwrap();
    let back = store.finish_reconcile(&run, new_epoch).unwrap();
    assert_eq!(back.state, RunState::Running);
    assert!(back.unresolved_operations.is_empty());
    let h2 = handle(&store, &backend, &run, new_epoch);
    assert!(matches!(
        h2.execute("create_process_model", args(json!({"title": "A"})), true)
            .await,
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
            let h = RunHandle {
                store: &store,
                backend: &*backend,
                run_id: &run,
                epoch,
                call_timeout: Duration::from_secs(5),
            };
            h.execute("create_process_model", args(json!({"title": "A"})), true)
                .await
        })
    };
    entered.notified().await;
    let view = store.view(&run).unwrap().unwrap();
    assert_eq!(view.unresolved_operations.len(), 1);
    let stopping = store
        .command(&run, &cmd("s", view.revision, CommandKind::Stop))
        .unwrap()
        .run;
    assert_eq!(stopping.state, RunState::Stopping);
    // The next write is blocked at once, whatever the worker believes.
    let h = handle(&store, &backend, &run, epoch);
    assert!(matches!(
        h.execute("create_process_model", args(json!({"title": "B"})), true)
            .await,
        Outcome::Refused { .. }
    ));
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
    assert!(
        store.reserved_by(REPO).unwrap().is_none(),
        "a clean stop releases the repository"
    );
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
        args: json!({}),
    };
    store.begin_operation(&run, epoch, &intent).unwrap();
    let view = store.view(&run).unwrap().unwrap();
    store
        .command(&run, &cmd("s", view.revision, CommandKind::Stop))
        .unwrap();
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
        args: json!({}),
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
        let (view, _) = store
            .create_run(PROJECT, "k", "m1", "i1", &agent())
            .unwrap();
        let epoch = store.claim(&view.run_id).unwrap();
        store
            .request_decision(
                &view.run_id,
                epoch,
                &DecisionRequest {
                    title: "G3".into(),
                    summary: "Godkänn piloten".into(),
                    evidence: vec!["a1".into()],
                    repository_id: Some(REPO.into()),
                    classes: vec![ToolClass::Modify],
                    area: None,
                    new_repository: None,
                    languages: vec![],
                    options: Vec::new(),
                },
            )
            .unwrap();
        view.run_id
    };
    let store = Store::open(&path).unwrap();
    assert_eq!(store.recover_on_start().unwrap(), vec![run.clone()]);
    let view = store.view(&run).unwrap().unwrap();
    assert_eq!(
        view.state,
        RunState::WaitingForDecision,
        "a pending decision keeps waiting"
    );
    let mut approve = cmd("a", view.revision, CommandKind::Approve);
    approve.decision_id = Some("wrong".into());
    assert_eq!(store.command(&run, &approve), Err(StoreError::Stale));
    approve.decision_id = Some(view.pending_decision.unwrap().decision_id);
    approve.idempotency_key = "a2".into();
    let done = store.command(&run, &approve).unwrap();
    assert_eq!(done.run.state, RunState::Running);
    assert_eq!(
        done.run.mandate.unwrap().classes,
        vec![ToolClass::Modify, ToolClass::Lock]
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn only_one_run_may_reserve_a_repository() {
    let store = store();
    let (first, _) = running(&store, REPO);
    let (view, _) = store
        .create_run(PROJECT, "k2", "m1", "i1", &agent())
        .unwrap();
    let epoch = store.claim(&view.run_id).unwrap();
    let denied = store.request_decision(
        &view.run_id,
        epoch,
        &DecisionRequest {
            title: "Skriv".into(),
            summary: "x".into(),
            evidence: vec![],
            repository_id: Some(REPO.into()),
            classes: vec![ToolClass::Create],
            area: None,
            new_repository: None,
            languages: vec![],
            options: Vec::new(),
        },
    );
    assert_eq!(denied, Err(StoreError::Reserved(first)));
}

#[tokio::test]
async fn request_changes_cannot_grant_a_first_mandate() {
    let store = store();
    let (view, _) = store
        .create_run(PROJECT, "k", "m1", "i1", &agent())
        .unwrap();
    let epoch = store.claim(&view.run_id).unwrap();
    let decision = store
        .request_decision(
            &view.run_id,
            epoch,
            &DecisionRequest {
                title: "G3".into(),
                summary: "Pilot".into(),
                evidence: vec![],
                repository_id: Some(REPO.into()),
                classes: vec![ToolClass::Create, ToolClass::Modify],
                area: Some("Sälj".into()),
                new_repository: None,
                languages: vec![],
                options: Vec::new(),
            },
        )
        .unwrap();
    let waiting = store.view(&view.run_id).unwrap().unwrap();
    let mut change = cmd("c", waiting.revision, CommandKind::RequestChanges);
    change.decision_id = Some(decision.decision_id.clone());
    assert!(
        store.command(&view.run_id, &change).is_err(),
        "a note is required"
    );
    change.note = Some("Byt namn på rollerna".into());
    let done = store.command(&view.run_id, &change).unwrap().run;
    assert!(done.mandate.is_none());
    assert!(done.repository_id.is_none());
    assert!(store.reserved_by(REPO).unwrap().is_none());
    let backend = Mock::new(Mode::Ok);
    let epoch = store.current_epoch(&view.run_id).unwrap();
    for tool in ["create_process_model", "update_titles"] {
        assert!(matches!(
            handle(&store, &backend, &view.run_id, epoch)
                .execute(tool, args(json!({"repositoryId":REPO})), true)
                .await,
            Outcome::Refused { .. }
        ));
    }
    assert_eq!(backend.count(), 0);
    assert_eq!(
        store.latest_decision_note(&view.run_id).unwrap().unwrap().1,
        "Byt namn på rollerna"
    );
}

#[tokio::test]
async fn declining_a_new_question_in_the_same_repository_keeps_the_mandate() {
    let store = store();
    let (run, epoch) = running(&store, REPO);
    let ask = |epoch| {
        store
            .request_decision(
                &run,
                epoch,
                &DecisionRequest {
                    title: "Layout".into(),
                    summary: "Vilken layout?".into(),
                    evidence: vec![],
                    repository_id: Some(REPO.into()),
                    classes: vec![ToolClass::Create, ToolClass::Modify],
                    area: None,
                    new_repository: None,
                    languages: vec![],
                    options: Vec::new(),
                },
            )
            .unwrap()
    };
    let before = store.view(&run).unwrap().unwrap().mandate.unwrap();
    let decision = ask(epoch);
    let mut change = cmd(
        "layout",
        store.view(&run).unwrap().unwrap().revision,
        CommandKind::RequestChanges,
    );
    change.decision_id = Some(decision.decision_id);
    change.note = Some("Ta layout B".into());
    let after = store.command(&run, &change).unwrap().run.mandate.unwrap();
    assert!(!after.revision_only);
    assert_eq!(after.classes, before.classes);
}

#[tokio::test]
async fn repository_change_requires_new_decision_and_moves_reservation() {
    let store = store();
    let backend = Mock::new(Mode::Ok);
    let (run, epoch) = running(&store, REPO);
    let request = DecisionRequest {
        title: "Byt".into(),
        summary: "Annat repo".into(),
        evidence: vec![],
        repository_id: Some(OTHER.into()),
        classes: vec![ToolClass::Create],
        area: None,
        new_repository: None,
        languages: vec![],
        options: Vec::new(),
    };
    let identity = RepositoryIdentity {
        id: OTHER.into(),
        name: "Annat repo".into(),
        primary_locale: Some("sv_SE".into()),
        secondary_locale: Some("en_GB".into()),
        model_count: Some(0),
        is_empty: true,
    };
    let decision = store
        .request_decision_with_identity(&run, epoch, &request, Some(&identity), None)
        .unwrap();
    assert_eq!(decision.previous_repository_id.as_deref(), Some(REPO));
    assert_eq!(
        store.reserved_by(REPO).unwrap().as_deref(),
        Some(run.as_str())
    );
    assert_eq!(store.reserved_by(OTHER).unwrap(), None);
    let waiting = store.view(&run).unwrap().unwrap();
    let mut approve = cmd("new-approval", waiting.revision, CommandKind::Approve);
    approve.decision_id = Some("wrong".into());
    assert_eq!(store.command(&run, &approve), Err(StoreError::Stale));
    approve.decision_id = Some(decision.decision_id);
    approve.repository_id = Some(REPO.into());
    assert_eq!(store.command(&run, &approve), Err(StoreError::Stale));
    approve.repository_id = Some(OTHER.into());
    let done = store.command(&run, &approve).unwrap().run;
    assert_eq!(done.repository_id.as_deref(), Some(OTHER));
    assert_eq!(store.reserved_by(REPO).unwrap(), None);
    assert_eq!(
        store.reserved_by(OTHER).unwrap().as_deref(),
        Some(run.as_str())
    );
    let next_epoch = store.current_epoch(&run).unwrap();
    let outcome = handle(&store, &backend, &run, next_epoch)
        .execute(
            "create_process_model",
            args(json!({"repositoryId": REPO})),
            true,
        )
        .await;
    assert!(matches!(outcome, Outcome::Refused { .. }));
    assert_eq!(backend.count(), 0);
}

#[tokio::test]
async fn fork_from_a_checkpoint_leaves_the_source_run_and_its_repository_alone() {
    let store = store();
    let backend = Mock::new(Mode::Ok);
    let (run, epoch) = running(&store, REPO);
    store
        .save_artifact(
            &run,
            epoch,
            "pilot-design",
            "design",
            "{\"v\":1}",
            &json!(["s1"]),
        )
        .unwrap();
    let h = handle(&store, &backend, &run, epoch);
    assert!(matches!(
        h.execute("create_process_model", args(json!({"title": "A"})), true)
            .await,
        Outcome::Done { .. }
    ));
    let cp = store
        .save_checkpoint(&run, epoch, "Pilot klar", true)
        .unwrap();
    assert!(cp.verified);
    store
        .save_artifact(
            &run,
            epoch,
            "pilot-design",
            "design",
            "{\"v\":2}",
            &json!(["s1"]),
        )
        .unwrap();
    let source = store.view(&run).unwrap().unwrap();
    let mut fork = cmd("f", source.revision, CommandKind::ForkFromCheckpoint);
    fork.checkpoint_id = Some(cp.checkpoint_id.clone());
    let outcome = store.command(&run, &fork).unwrap();
    let forked = outcome.forked.unwrap();
    assert_eq!(forked.state, RunState::Queued);
    assert_eq!(
        forked.repository_id, None,
        "the branch gets no repository and no mandate"
    );
    assert!(forked.mandate.is_none());
    assert_eq!(forked.forked_from.unwrap().checkpoint_id, cp.checkpoint_id);
    assert_eq!(forked.artifacts.len(), 1);
    let (_, content, _) = store
        .artifact(&forked.run_id, &forked.artifacts[0].artifact_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        content, "{\"v\":1}",
        "the branch gets the checkpoint's design, not later edits"
    );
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
    assert!(
        store
            .events_after(&run, all.next_after + 50, 100)
            .unwrap()
            .gap
    );
    assert!(all.events.iter().any(|e| e.kind == "step.changed"));
}

#[test]
fn statistics_are_read_from_the_events_of_a_run() {
    let store = store();
    let (run, _) = running(&store, REPO);
    let stats = store.statistics(&run).unwrap();
    assert_eq!(stats["totals"]["modelCalls"], 0);
    assert!(stats["totals"]["averageCallSeconds"].is_null());
    assert_eq!(stats["phases"]["build"]["tokensOut"], 0);
    assert!(store.statistics("no-such-run").is_err());
}

#[test]
fn a_replaced_worker_cannot_report() {
    let store = store();
    let (run, epoch) = running(&store, REPO);
    let view = store.view(&run).unwrap().unwrap();
    store
        .command(&run, &cmd("s", view.revision, CommandKind::Stop))
        .unwrap();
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
                    let _ = store.save_artifact(
                        run,
                        epoch,
                        "pilot-design",
                        "design",
                        "{\"processes\":[]}",
                        &json!(["s1"]),
                    );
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
                            new_repository: None,
                            languages: vec![],
                            options: Vec::new(),
                        },
                    );
                }
                engine::Mode::Continue => {
                    let _ = store.report_step(run, epoch, "Bygger piloten");
                    let h = RunHandle {
                        store,
                        backend: &*backend,
                        run_id: run,
                        epoch,
                        call_timeout: Duration::from_secs(5),
                    };
                    let outcome = h
                        .execute("create_process_model", args(json!({"title": "Sälj"})), true)
                        .await;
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
    for name in [
        "run-active",
        "run-waiting-for-decision",
        "run-unknown-write",
        "run-stopped",
        "run-forked",
    ] {
        let text = std::fs::read_to_string(dir.join(format!("{name}.json"))).unwrap();
        let view: RunView = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            serde_json::to_value(&view).unwrap(),
            serde_json::from_str::<Value>(&text).unwrap(),
            "{name} round trip"
        );
    }
    let page: EventPage =
        serde_json::from_str(&std::fs::read_to_string(dir.join("events-page.json")).unwrap())
            .unwrap();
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
                        if matches!(
                            key.as_str(),
                            "createdAt" | "updatedAt" | "at" | "requestedAt" | "confirmedAt"
                        ) && inner.is_number()
                        {
                            *inner = json!(1_780_000_000_000_i64);
                        } else {
                            walk(inner, ids);
                        }
                    }
                }
                Value::Array(items) => items.iter_mut().for_each(|i| walk(i, ids)),
                Value::String(text) if uuid::Uuid::parse_str(text).is_ok() => {
                    let n = ids.len() + 1;
                    let fixed = ids
                        .entry(text.clone())
                        .or_insert_with(|| format!("00000000-0000-4000-8000-{n:012}"))
                        .clone();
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
        std::fs::write(
            dir.join(format!("{name}.json")),
            serde_json::to_string_pretty(&stable(value)).unwrap() + "\n",
        )
        .unwrap();
    };
    let store = store();
    let backend = Mock::new(Mode::Ok);

    let (active, epoch) = running(&store, REPO);
    store
        .report_step(&active, epoch, "Bygger piloten: Sälj")
        .unwrap();
    store
        .save_artifact(
            &active,
            epoch,
            "pilot-design",
            "design",
            "{}",
            &json!(["src-1"]),
        )
        .unwrap();
    handle(&store, &backend, &active, epoch)
        .execute("create_process_model", args(json!({"title": "Sälj"})), true)
        .await;
    store
        .record_model(&active, epoch, "model-1", "Sälj", true)
        .unwrap();
    store
        .save_checkpoint(&active, epoch, "Pilot klar", true)
        .unwrap();
    write(
        "events-page",
        json!(store.events_after(&active, 0, 100).unwrap()),
    );
    write("run-active", json!(store.view(&active).unwrap().unwrap()));

    let (view, _) = store
        .create_run(PROJECT, "w", "m1", "i1", &agent())
        .unwrap();
    let e = store.claim(&view.run_id).unwrap();
    store
        .report_step(&view.run_id, e, "Piloten är byggd")
        .unwrap();
    store
        .request_decision(
            &view.run_id,
            e,
            &DecisionRequest {
                title: "Godkänn piloten (G3)".into(),
                summary: "Sälj-piloten har byggts och verifierats.".into(),
                evidence: vec!["artifact:pilot-design".into()],
                repository_id: Some(OTHER.into()),
                classes: vec![ToolClass::Create, ToolClass::Modify],
                area: Some("Sälj".into()),
                new_repository: None,
                languages: vec![],
                options: Vec::new(),
            },
        )
        .unwrap();
    write(
        "run-waiting-for-decision",
        json!(store.view(&view.run_id).unwrap().unwrap()),
    );

    let hanging = Mock::new(Mode::Hang);
    let other_repo = "44444444-4444-4444-8444-444444444444";
    let (unknown, e) = running(&store, other_repo);
    handle(&store, &hanging, &unknown, e)
        .execute(
            "create_process_model",
            args(json!({"title": "Support"})),
            true,
        )
        .await;
    let v = store.view(&unknown).unwrap().unwrap();
    let stopped = store
        .command(&unknown, &cmd("s", v.revision, CommandKind::Stop))
        .unwrap()
        .run;
    write("run-unknown-write", json!(stopped));

    let (clean, e) = running(&store, "55555555-5555-4555-8555-555555555555");
    store
        .save_checkpoint(&clean, e, "Före utbyggnad", true)
        .unwrap();
    let v = store.view(&clean).unwrap().unwrap();
    let stopped = store
        .command(&clean, &cmd("s", v.revision, CommandKind::Stop))
        .unwrap()
        .run;
    write("run-stopped", json!(stopped));
    let mut fork = cmd("f", stopped.revision, CommandKind::ForkFromCheckpoint);
    fork.checkpoint_id = Some(stopped.last_checkpoint.unwrap().checkpoint_id);
    let forked = store.command(&clean, &fork).unwrap().forked.unwrap();
    write("run-forked", json!(forked));
}

// ---- the agent loop with a scripted provider --------------------------------------------

#[test]
fn run_chat_is_stored_once_per_key_and_reaches_the_agent_without_changing_state() {
    let store = store();
    let (run, _) = running(&store, REPO);
    let before = store.view(&run).unwrap().unwrap();
    let (event_seq, new) = store
        .post_message(&run, "m1", "Kan du ta Support före Sälj?")
        .unwrap();
    assert!(new);
    let (retry_seq, new) = store
        .post_message(&run, "m1", "Kan du ta Support före Sälj?")
        .unwrap();
    assert!(!new);
    assert_eq!(retry_seq, event_seq);
    assert_eq!(
        store.post_message(&run, "m1", "annat"),
        Err(StoreError::KeyReused)
    );
    let after = store.view(&run).unwrap().unwrap();
    assert_eq!(
        (after.state, after.revision, after.mandate.clone()),
        (before.state, before.revision, before.mandate)
    );
    assert_eq!(store.take_messages(&run).unwrap().len(), 1);
    assert!(store.take_messages(&run).unwrap().is_empty());
    assert!(
        store
            .events_after(&run, 0, 100)
            .unwrap()
            .events
            .iter()
            .any(|e| e.kind == "user.message")
    );
}

pub(crate) mod agent_loop {
    use crate::ims_run::context::{self, Method, Phase};

    #[test]
    fn the_server_usage_rules_reach_the_system_prompt_when_writing() {
        let rules = "7. FLOW on process/activity: enter left edge, leave right edge.";
        let method = Method {
            rules: Some(rules.into()),
            topics: vec![
                ("source-fidelity".into(), "källregel".into()),
                ("document-to-model".into(), "modelleringsregel".into()),
            ],
            note: None,
            index: None,
        };
        let (writing, parts) =
            context::system_prompt(&method, "ims-plan-v1", Phase::Write { pilot: false }, false);
        assert!(writing.contains(rules) && writing.contains("modelleringsregel"));
        assert!(writing.contains("layout, branching and naming warning"));
        assert!(writing.contains("never assume an existing repository is the target"));
        assert!(
            parts
                .as_array()
                .unwrap()
                .iter()
                .all(|part| part["bytes"].as_u64() > Some(0) && part["digest"].is_string())
        );
        let (preparing, _) = context::system_prompt(&method, "ims-plan-v1", Phase::Prepare, false);
        assert!(
            preparing.contains(rules) && preparing.contains("modelleringsregel"),
            "without an index everything is given"
        );
    }

    #[test]
    fn modelm8s_index_decides_which_method_a_phase_gets() {
        let index: context::Index = serde_json::from_value(json!({
            "instructionBlocks": [
                {"activities": [], "text": "[alltid]"},
                {"activities": ["design", "model"], "text": "[utformning]"},
                {"activities": ["model"], "text": "[ritregel]"},
            ],
            "methods": [{"topic": "source-fidelity", "activities": ["design"]}, {"topic": "document-to-model", "activities": ["model"]}],
        }))
        .unwrap();
        let method = Method {
            rules: Some("hela texten".into()),
            topics: vec![
                ("source-fidelity".into(), "källregel".into()),
                ("document-to-model".into(), "modelleringsregel".into()),
            ],
            note: None,
            index: Some(index),
        };
        let (preparing, _) = context::system_prompt(&method, "ims-plan-v3", Phase::Prepare, false);
        assert!(preparing.contains("[alltid][utformning]") && preparing.contains("källregel"));
        assert!(
            !preparing.contains("[ritregel]")
                && !preparing.contains("modelleringsregel")
                && !preparing.contains("hela texten")
        );
        let (writing, _) =
            context::system_prompt(&method, "ims-plan-v3", Phase::Write { pilot: false }, false);
        assert!(
            writing.contains("[alltid][utformning][ritregel]")
                && writing.contains("modelleringsregel")
        );
        assert!(!writing.contains("källregel"));
    }

    #[test]
    fn each_stage_of_a_run_gets_its_own_part_of_the_ims_plan() {
        let plan = |phase, piloted| {
            context::system_prompt(&Method::default(), "ims-plan-v3", phase, piloted).0
        };
        let preparing = plan(Phase::Prepare, false);
        let piloting = plan(Phase::Write { pilot: true }, false);
        // After the pilot nothing may be written until the build mandate; the work is the build's.
        let approved = plan(Phase::Prepare, true);
        let building = plan(Phase::Write { pilot: false }, true);
        let has = |text: &str, parts: &[&str]| parts.iter().all(|part| text.contains(part));
        let lacks = |text: &str, parts: &[&str]| parts.iter().all(|part| !text.contains(part));
        for text in [&preparing, &piloting, &approved, &building] {
            assert!(has(
                text,
                &[
                    "## Grundinformation",
                    "## Kontinuitet",
                    "ims_record_plan_item",
                    "purpose preparation_review"
                ]
            ));
            assert!(!text.contains("@@"));
        }
        assert!(has(
            &preparing,
            &[
                "\n1. ",
                "\n5. ",
                "pilot_scope ska vara JSON",
                "Underlaget register ska vara JSON"
            ]
        ));
        assert!(lacks(
            &preparing,
            &[
                "\n6. ",
                "\n9. ",
                "ska pilot_approval vara JSON",
                "appliedDecisionIds"
            ]
        ));
        assert!(has(
            &piloting,
            &[
                "\n6. ",
                "\n7. ",
                "\n8. ",
                "Underlaget för pilot_build",
                "Pilotmandatet tillåter"
            ]
        ));
        assert!(lacks(
            &piloting,
            &[
                "\n1. ",
                "\n9. ",
                "ska pilot_approval vara JSON",
                "Underlagen build och review"
            ]
        ));
        assert_eq!(approved, building);
        assert!(has(
            &building,
            &[
                "\n8. ",
                "\n9. ",
                "\n11. ",
                "ska pilot_approval vara JSON",
                "Underlagen build och review",
                "Underlaget register",
                "appliesTo all"
            ]
        ));
        assert!(lacks(&building, &["\n1. ", "\n7. "]));
    }

    #[test]
    fn repository_lists_are_shown_as_names_and_ids() {
        use crate::ims_run::agent::names_and_ids;
        let languages = json!({"total": 2, "data": [{"uuid": "l1", "name": "Svenska", "defaultLanguage": true, "icon": "x"}, {"uuid": "l2", "name": "English"}]});
        assert_eq!(
            names_and_ids(&languages).unwrap(),
            "Svenska (l1, default); English (l2)"
        );
        let types = json!({"total": 3, "data": [{"uuid": "d1", "titles": {"l1": {"title": "Kategori", "refinement": "<xml/>"}, "l2": {"title": "Category"}}, "connectedTo": []}]});
        assert_eq!(
            names_and_ids(&types).unwrap(),
            "Kategori / Category (d1); 1 of 3 shown, call the tool for the rest"
        );
        assert_eq!(
            names_and_ids(&json!({"documentTypes": []})).unwrap(),
            "none"
        );
        assert_eq!(
            names_and_ids(&json!({"roots": []})),
            None,
            "other shapes are given as they are"
        );
    }

    #[test]
    fn ims_plan_is_available_with_and_without_method_rules() {
        for rules in [None, Some("modelM8-regler".to_owned())] {
            let method = Method {
                rules,
                ..Method::default()
            };
            let (prompt, _) = context::system_prompt(&method, "ims-plan-v1", Phase::Prepare, false);
            for requirement in [
                "IMS-arbetsplan, version 1",
                "Förbereda",
                "Utforma",
                "Bygga och granska",
                "pilotversion",
                "källtrohet",
            ] {
                assert!(prompt.contains(requirement), "missing {requirement}");
            }
        }
    }

    fn brief_of(store: &Store, run: &str) -> String {
        let view = store.view(run).unwrap().unwrap();
        let ctx = AgentContext {
            mission_text: "Skapa IMS".into(),
            sources: vec![],
            manifest_summary: "Källa 1".into(),
            tools: vec![],
        };
        context::joined(&context::brief(store, &view, &ctx, RunMode::Continue, ""))
    }

    #[test]
    fn the_brief_keeps_the_newest_delivered_comments_and_leaves_new_ones_to_the_messages() {
        let store = store();
        let (run, epoch) = running(&store, REPO);
        let mut last = 0;
        for number in 1..=22 {
            last = store
                .post_message(
                    &run,
                    &format!("key-{number}"),
                    &format!("kommentar nummer {number}."),
                )
                .unwrap()
                .0;
        }
        assert!(
            !brief_of(&store, &run).contains("kommentar nummer"),
            "undelivered comments are sent once, as messages"
        );
        let _ = last;
        let through = store.undelivered_messages(&run).unwrap().last().unwrap().0;
        store.acknowledge_messages(&run, epoch, through).unwrap();
        let text = brief_of(&store, &run);
        assert!(text.contains("kommentar nummer 22.") && text.contains("kommentar nummer 3."));
        assert!(!text.contains("kommentar nummer 2."));
        assert!(text.contains("ims_read_messages"));
    }

    #[test]
    fn resumed_context_refers_to_results_and_decisions_without_copying_them() {
        let store = store();
        let (run, epoch) = running(&store, REPO);
        let saved = store
            .save_artifact(
                &run,
                epoch,
                "processregister",
                "analysis",
                "Process A från källan",
                &json!(["source-1"]),
            )
            .unwrap();
        let text = brief_of(&store, &run);
        assert!(text.contains("processregister v1") && text.contains(&saved.artifact_id));
        assert!(
            !text.contains("Process A från källan"),
            "the content is read when needed"
        );
        assert!(text.contains("Börja skriva") && text.contains("approved"));
        store
            .save_artifact(
                &run,
                epoch,
                "processregister",
                "analysis",
                "Ändrad version",
                &json!(["source-2"]),
            )
            .unwrap();
        let (_, original, refs) = store
            .artifact_version(&run, "processregister", 1)
            .unwrap()
            .unwrap();
        assert_eq!(original, "Process A från källan");
        assert_eq!(refs, json!(["source-1"]));
    }

    use super::*;
    use crate::ims_run::agent::{AgentContext, Drive, End, Sources, drive};
    use crate::ims_run::engine::{Cancel, Job, Mode as RunMode};
    use crate::provider::{
        LlmProvider, Message, ProviderError, ProviderErrorKind, ToolCall, ToolFunction,
    };
    use std::collections::VecDeque;

    #[derive(Debug)]
    pub(crate) struct Scripted404(String);
    impl std::fmt::Display for Scripted404 {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&self.0)
        }
    }
    impl ProviderError for Scripted404 {
        // A scripted "MALFORMED:" failure stands for a tool call the model server could not read.
        fn kind(&self) -> ProviderErrorKind {
            if self.0.starts_with("MALFORMED:") {
                ProviderErrorKind::InvalidResponse
            } else {
                ProviderErrorKind::Other
            }
        }
        fn detail(&self) -> Option<String> {
            self.0.strip_prefix("MALFORMED:").map(str::to_owned)
        }
    }

    pub(crate) struct Provider {
        script: Mutex<VecDeque<Vec<(&'static str, Value)>>>,
        pub(crate) seen: Mutex<Vec<String>>,
        /// Every request's messages, serialized one by one.
        pub(crate) requests: Mutex<Vec<Vec<String>>>,
        schemas: Mutex<Vec<Value>>,
        /// The reasoning levels the run asked for, in order.
        pub(crate) efforts: Mutex<Vec<Option<String>>>,
        /// The models the run moved to, in order.
        pub(crate) models: Mutex<Vec<String>>,
        /// The answers to the questions about one area at a time, and what was asked.
        pub(crate) briefs: Mutex<VecDeque<&'static str>>,
        pub(crate) asked: Mutex<Vec<String>>,
        /// Done during the first request, as the user would between two rounds.
        pub(crate) during_first: Mutex<Option<Box<dyn FnOnce() + Send>>>,
        after_script: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    }

    impl Provider {
        pub(crate) fn new(rounds: Vec<Vec<(&'static str, Value)>>) -> Self {
            Self {
                script: Mutex::new(rounds.into()),
                seen: Mutex::new(vec![]),
                requests: Mutex::new(vec![]),
                briefs: Mutex::default(),
                asked: Mutex::default(),
                schemas: Mutex::new(vec![]),
                efforts: Mutex::new(vec![]),
                models: Mutex::new(vec![]),
                during_first: Mutex::new(None),
                after_script: Mutex::new(None),
            }
        }
    }

    impl LlmProvider for Provider {
        fn answers_by_schema(&self) -> bool {
            !self.briefs.lock().unwrap().is_empty()
        }

        /// The next scripted answer, with every {name} replaced by the short id the question
        /// lists that flow under.
        async fn ask_structured(
            &self,
            messages: &[Message],
            _schema: &Value,
            _max_output: u64,
            _temperature: Option<f64>,
            effort: Option<&str>,
        ) -> Result<(Message, Option<crate::provider::InferenceUsage>), Self::Error> {
            assert_eq!(effort, Some("off"));
            let question = &messages[0].content;
            self.asked.lock().unwrap().push(question.clone());
            let mut answer = self
                .briefs
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or("-")
                .to_owned();
            for line in question.lines() {
                if let Some((id, name)) = line.strip_prefix("### ").and_then(|l| l.split_once(": "))
                {
                    answer = answer.replace(&format!("{{{name}}}"), id);
                }
            }
            Ok((Message::new("assistant", answer), None))
        }

        type Error = Scripted404;
        async fn reasoning_metadata(&self, _: &str) -> Value {
            json!({"supportedReasoningEfforts":["minimal","low","medium","high"]})
        }
        fn set_effort(&self, effort: Option<&str>) {
            self.efforts.lock().unwrap().push(effort.map(str::to_owned));
        }
        fn set_model(&self, model: &str) -> bool {
            self.models.lock().unwrap().push(model.to_owned());
            true
        }
        async fn list_models(&self) -> Result<Vec<String>, Scripted404> {
            Ok(vec!["m".into()])
        }
        async fn send(&self, messages: &[Message], tools: &Value) -> Result<Message, Scripted404> {
            self.schemas.lock().unwrap().push(tools.clone());
            self.requests.lock().unwrap().push(
                messages
                    .iter()
                    .map(|m| serde_json::to_string(m).unwrap())
                    .collect(),
            );
            if let Some(change) = self.during_first.lock().unwrap().take() {
                change();
            }
            // What the agent last heard is how a test sees the gate's answers.
            let mut seen = self.seen.lock().unwrap();
            seen.clear();
            seen.extend(
                messages
                    .iter()
                    .filter(|m| m.role == "tool")
                    .map(|m| m.content.clone()),
            );
            let round = self.script.lock().unwrap().pop_front();
            let Some(round) = round else {
                if let Some(done) = self.after_script.lock().unwrap().take() {
                    done();
                    return Ok(Message::new("assistant", ""));
                }
                return Err(Scripted404("script ended".into()));
            };
            if let [("__malformed__", why)] = round.as_slice() {
                return Err(Scripted404(format!(
                    "MALFORMED:{}",
                    why.as_str().unwrap_or_default()
                )));
            }
            let mut message = Message::new("assistant", "");
            message.tool_calls = round
                .into_iter()
                .map(|(name, arguments)| ToolCall {
                    kind: None,
                    function: ToolFunction {
                        name: name.into(),
                        arguments,
                    },
                })
                .collect();
            Ok(message)
        }
    }

    struct FakeSources;
    impl Sources for FakeSources {
        fn context(&self, _: &std::path::Path, _: &str, _: &str) -> Result<AgentContext, String> {
            Ok(AgentContext {
                mission_text: "Bygg Säljprocessen.".into(),
                sources: vec![],
                manifest_summary: "1 källa".into(),
                tools: vec![
                    json!({"type": "function", "function": {"name": "ims_source_list", "parameters": {}}}),
                ],
            })
        }
        fn call(
            &self,
            _: &std::path::Path,
            _: &str,
            _: &str,
            tool: &str,
            _: Map<String, Value>,
        ) -> Result<String, String> {
            if tool == "ims_source_read" {
                return Ok(
                    json!({"sourceId":"s1", "name":"Direktiv.pdf", "offset":0, "text":"källtext"})
                        .to_string(),
                );
            }
            Ok("källtext".into())
        }
        fn verify(&self, _: &std::path::Path, _: &str, _: &str) -> Result<(), String> {
            Ok(())
        }
    }

    fn job(store: &Arc<Store>, run: &str, epoch: i64, mode: RunMode) -> Job {
        Job {
            store: store.clone(),
            data: std::path::PathBuf::new(),
            run_id: run.into(),
            epoch,
            mode,
            cancel: Arc::new(Cancel::default()),
        }
    }

    async fn run_drive(store: &Arc<Store>, backend: &Mock, provider: &Provider, job: &Job) -> End {
        let sources: Arc<dyn Sources> = Arc::new(FakeSources);
        let catalogue = json!([
            {"type": "function", "function": {"name": "find_models", "parameters": {"properties": {"repositoryId": {}}}}},
            {"type": "function", "function": {"name": "lock_write_repository", "parameters": {"properties": {"repositoryId": {}}}}},
            {"type": "function", "function": {"name": "create_process_model", "parameters": {"properties": {"repositoryId": {}}}}},
            {"type": "function", "function": {"name": "delete_model", "parameters": {"properties": {"repositoryId": {}}}}},
        ]);
        drive(Drive {
            provider,
            backend,
            store,
            sources: &sources,
            data: std::path::Path::new(""),
            job,
            modelm8_tools: &catalogue,
            method: Default::default(),
            call_timeout: Duration::from_secs(2),
            inference_policy: Default::default(),
        })
        .await
    }

    #[tokio::test]
    async fn source_files_are_filed_before_the_build_and_linked_to_a_written_model() {
        let (store, run, epoch) = super::build_items("link-files");
        store
            .tx(|tx| {
                tx.execute(
                    "INSERT INTO run_languages (run_id, languages) VALUES (?1, '[\"sv_SE\",\"en_GB\"]')",
                    [&run],
                )?;
                Ok(())
            })
            .unwrap();
        store
            .remember_manifest(&run, epoch, &[super::template_source()])
            .unwrap();
        let backend = super::FilingBackend::default();
        let provider = Provider::new(vec![
            vec![(
                "apply_model_proposal",
                json!({"repositoryId": REPO, "modelId": super::MODEL_A, "proposalId": "p"}),
            )],
            vec![("ims_block", json!({"reason":"test complete"}))],
        ]);
        let sources: Arc<dyn Sources> = Arc::new(FakeSources);
        let catalogue = json!(["apply_model_proposal", "link_document", "create_document_list", "review_process_model"]
            .map(|name| json!({"type": "function", "function": {"name": name, "parameters": {"properties": {"repositoryId": {}}}}, "baseFor": ["model"]})));
        drive(Drive {
            provider: &provider,
            backend: &backend,
            store: &store,
            sources: &sources,
            data: std::path::Path::new(""),
            job: &job(&store, &run, epoch, RunMode::Continue),
            modelm8_tools: &catalogue,
            method: Default::default(),
            call_timeout: Duration::from_secs(2),
            inference_policy: Default::default(),
        })
        .await;
        assert!(
            store.documents_registered(&run, REPO),
            "the registration must be recorded so that it is not repeated"
        );
        assert_eq!(
            // JAIne's own reading of the objects already there is left out.
            backend
                .tools()
                .into_iter()
                .filter(|tool| !tool.contains("search_symbols"))
                .take(11)
                .collect::<Vec<_>>(),
            [
                // Filed with its type and a list, before anything is written.
                "list_document_types",
                "create_document_type",
                "link_document",
                "create_document_list",
                "apply_model_proposal",
                "review_process_model",
                // Linked: the document again (it is reused), then attached to the symbol.
                "list_document_types",
                "create_document_type",
                "link_document",
                "link_document",
                // Reviewed again, since a link is a write.
                "review_process_model",
            ]
        );
        let mut calls = backend.calls.lock().unwrap().clone();
        calls.retain(|call| !call.0.contains("search_symbols"));
        assert_eq!(calls[2].1["documentTypeIds"], json!(["template"]));
        assert_eq!(
            calls[2].1["relativePath"],
            "Stöd/Mall GSPR checklista v1.0.docx"
        );
        assert_eq!(calls[2].1["languageId"], "sv");
        assert_eq!(calls[2].1["titles"]["en"], "Mall GSPR checklista v1.0");
        assert_eq!(
            calls[3].1["titles"],
            json!({"sv": "Mallar", "en": "Templates"})
        );
        assert_eq!(calls[9].1["symbolId"], "d1");
        assert_eq!(calls[9].1["documentIds"], json!(["doc"]));
        let answer = provider.requests.lock().unwrap()[1].join("\n");
        assert!(answer.contains("do not link them again"), "{answer}");
        assert!(answer.contains("Okänd blankett"), "{answer}");
    }

    #[tokio::test]
    async fn a_file_that_could_not_be_filed_is_tried_again() {
        let (store, run, epoch) = super::build_items("link-files-retry");
        store
            .tx(|tx| {
                tx.execute(
                    "INSERT INTO run_languages (run_id, languages) VALUES (?1, '[\"sv_SE\",\"en_GB\"]')",
                    [&run],
                )?;
                Ok(())
            })
            .unwrap();
        store
            .remember_manifest(&run, epoch, &[super::template_source()])
            .unwrap();
        let backend = super::FilingBackend::default();
        backend
            .lose_one
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let provider = Provider::new(vec![
            vec![(
                "apply_model_proposal",
                json!({"repositoryId": REPO, "modelId": super::MODEL_A, "proposalId": "p"}),
            )],
            vec![("ims_block", json!({"reason":"test complete"}))],
        ]);
        let sources: Arc<dyn Sources> = Arc::new(FakeSources);
        let catalogue = json!(["apply_model_proposal", "link_document", "create_document_list", "review_process_model"]
            .map(|name| json!({"type": "function", "function": {"name": name, "parameters": {"properties": {"repositoryId": {}}}}, "baseFor": ["model"]})));
        drive(Drive {
            provider: &provider,
            backend: &backend,
            store: &store,
            sources: &sources,
            data: std::path::Path::new(""),
            job: &job(&store, &run, epoch, RunMode::Continue),
            modelm8_tools: &catalogue,
            method: Default::default(),
            call_timeout: Duration::from_secs(2),
            inference_policy: Default::default(),
        })
        .await;
        let filed = backend
            .tools()
            .iter()
            .filter(|tool| *tool == "link_document")
            .count();
        assert!(filed >= 2, "the lost file is sent again");
        assert!(
            store.documents_registered(&run, REPO),
            "a file that was filed on the second try completes the registration"
        );
    }

    #[tokio::test]
    async fn finishing_a_build_item_gives_the_next_brief_without_an_extra_round() {
        let (store, run, epoch) = super::build_items("next-brief");
        let provider = Provider::new(vec![
            vec![(
                "ims_work_item",
                json!({"action":"finish","modelId":super::MODEL_A}),
            )],
            vec![("ims_block", json!({"reason":"test complete"}))],
        ]);
        run_drive(
            &store,
            &Mock::new(Mode::Ok),
            &provider,
            &job(&store, &run, epoch, RunMode::Continue),
        )
        .await;
        let requests = provider.requests.lock().unwrap();
        // The block is refused while a review is missing, which costs one more round.
        assert_eq!(requests.len(), 3);
        assert!(requests[0][1].contains("Active: Alpha"));
        assert_eq!(requests[1].len(), 2);
        assert!(requests[1][1].contains("Active: Beta"));
        assert!(
            requests[1][1].contains("JAIne started this item and reported it as the current step")
        );
        assert!(!requests[1][1].contains("Active: Alpha"));
        assert_eq!(requests[0][0], requests[1][0]);
        let schemas = provider.schemas.lock().unwrap();
        assert_eq!(schemas[0], schemas[1]);
        assert!(requests[0][0].contains("JAIne reports the active work item automatically"));
        let events = store.events_after(&run, 0, 500).unwrap().events;
        assert_eq!(
            events.iter().filter(|e| e.kind == "item.changed").count(),
            3
        );
        assert_eq!(
            events
                .iter()
                .filter(
                    |e| e.kind == "provider.finished" && e.data["context"]["briefParts"].is_array()
                )
                .count(),
            2
        );
    }

    #[tokio::test]
    async fn a_flow_is_drafted_when_its_turn_comes_and_not_before() {
        let (store, run, epoch) = super::build_items("draft-in-turn");
        let register = json!({"language":"sv_SE","processes":[
            {"id":"a","name":"Alpha","level":"L1","kind":"detail","flowId":"fa"},
            {"id":"b","name":"Beta","level":"L1","kind":"detail","flowId":"fb"},
            {"id":"c","name":"Gamma","level":"L1","kind":"detail","flowId":"fc"}]});
        let saved = store
            .save_artifact(
                &run,
                epoch,
                "reg-2",
                "register",
                &register.to_string(),
                &json!([]),
            )
            .unwrap();
        store
            .tx(|tx| {
                tx.execute(
                    "INSERT INTO ims_detail_runs (run_id, version) VALUES (?1, 1)",
                    [&run],
                )?;
                Ok(())
            })
            .unwrap();
        store
            .record_plan_evidence(&run, epoch, "register", &saved.artifact_id)
            .unwrap();
        let provider = Provider::new(vec![
            vec![(
                "ims_work_item",
                json!({"action":"finish","modelId":super::MODEL_A}),
            )],
            vec![("ims_block", json!({"reason":"test complete"}))],
        ]);
        run_drive(
            &store,
            &Mock::new(Mode::Ok),
            &provider,
            &job(&store, &run, epoch, RunMode::Continue),
        )
        .await;
        let events = store.events_after(&run, 0, 500).unwrap().events;
        let drafts: Vec<_> = events
            .iter()
            .filter(|e| e.message.starts_with("Tar fram detaljförslag"))
            .map(|e| e.message.as_str())
            .collect();
        assert_eq!(
            drafts,
            [
                "Tar fram detaljförslag: Alpha",
                "Tar fram detaljförslag: Beta"
            ]
        );
    }

    #[tokio::test]
    #[ignore = "requires a dedicated synthetic 2c8 repository and live modelM8"]
    async fn live_build_after_pilot_approval() {
        use crate::ims_run::{
            agent::RunBackend,
            gate::{Backend, Outcome, RunHandle},
        };
        let directory =
            std::path::PathBuf::from(std::env::var_os("JAINE_IMS_PILOT_PROBE").unwrap());
        let seed: Value =
            serde_json::from_slice(&std::fs::read(directory.join("seed.json")).unwrap()).unwrap();
        let repo = seed["repositoryId"].as_str().unwrap();
        let pilot = &seed["pilot"];
        let pilot_id = pilot["modelId"].as_str().unwrap();
        let pilot_title = pilot["proposal"]["title"].as_str().unwrap();
        let drafts = seed["drafts"].as_array().unwrap();
        let full = std::env::var_os("JAINE_IMS_FULL_PROBE").is_some();
        let mut entries = std::iter::once(&pilot["proposal"])
            .chain(drafts)
            .map(|p| if full {json!({"id":p["processId"],"name":p["title"],"level":"L2","kind":"detail","parent":"services","sourceIds":["s1"]})} else {json!({"id":p["processId"],"name":p["title"],"level":"L1","kind":"detail"})})
            .collect::<Vec<_>>();
        if full {
            entries.extend([
                json!({"id":"services","name":"Manage services","level":"L1","kind":"grouping","parent":"main","band":"core","sourceIds":["s1"]}),
                json!({"id":"main","name":"Main process map","level":"L0","kind":"grouping","sourceIds":["s1"]}),
            ]);
        }
        let command = directory.join("modelm8");
        let start = || crate::mcp::StdioManager::start(&command, 60_000);
        let manager = Arc::new(start().await.unwrap());
        let backend = RunBackend {
            reader: manager.clone(),
            writer: Some(manager.clone()),
            deleter: None,
        };
        let name = seed["name"].as_str().unwrap();
        assert!(name.starts_with("IMS prov efter pilot "));
        super::provision::verify_target(&backend, repo, name, Duration::from_secs(30))
            .await
            .unwrap();
        let call = |tool, args| backend.call(tool, args);
        let prior = call("check_ims_model",json!({"repositoryId":repo,"modelId":pilot_id,"proposal":pilot["proposal"],"symbols":pilot["symbols"]})).await.unwrap();
        assert_eq!(prior["data"]["ok"], true, "{prior}");
        eprintln!("Verified existing pilot");
        let register = json!({"language":"en_GB","processes":entries});
        let (store, run, epoch) = super::approved_pilot_at(
            "live-after-pilot",
            &["en_GB", "sv_SE"],
            repo,
            pilot_title,
            Some(&register),
        );
        store.bind_test_pilot(&run, pilot_id);
        store
            .record_model(&run, epoch, pilot_id, pilot_title, true)
            .unwrap();
        store
            .record_model_review(&run, epoch, pilot_id, 0, 0)
            .unwrap();
        if full {
            let review = backend
                .call(
                    "review_process_model",
                    json!({"repositoryId":repo,"modelId":pilot_id}),
                )
                .await
                .unwrap();
            super::agent::record_review(
                &store,
                &store.view(&run).unwrap().unwrap(),
                RunMode::Continue,
                epoch,
                review.get("data").unwrap_or(&review),
                Some(pilot_id),
            )
            .unwrap()
            .unwrap();
        }
        let mut evidence = Vec::new();
        for (item, content) in [
            (
                "repository_setup",
                json!({"pilotModelId":pilot_id}).to_string(),
            ),
            ("pilot_build", json!({"pilotModelId":pilot_id}).to_string()),
        ] {
            let saved = store
                .save_artifact(&run, epoch, item, "evidence", &content, &json!([]))
                .unwrap();
            store
                .record_plan_evidence(&run, epoch, item, &saved.artifact_id)
                .unwrap();
            evidence.push(saved.artifact_id);
        }
        let mut decision = store
            .request_decision_with_identity(
                &run,
                epoch,
                &DecisionRequest {
                    title: "Pilotgranskning".into(),
                    summary: "Granska testpiloten".into(),
                    evidence: evidence.clone(),
                    repository_id: Some(repo.into()),
                    classes: vec![],
                    area: None,
                    new_repository: None,
                    languages: vec![],
                    options: vec![],
                },
                None,
                Some("pilot_review"),
            )
            .unwrap();
        let languages = backend
            .call("list_languages", json!({"repositoryId":repo}))
            .await
            .unwrap();
        let sv = crate::simple_web::first_array(&languages)
            .unwrap()
            .into_iter()
            .find(|l| l["name"] == "Svenska")
            .unwrap()["uuid"]
            .as_str()
            .unwrap()
            .to_owned();
        if full {
            let feedback = decision.decision_id;
            let mut change = cmd(
                "pilot-change",
                store.view(&run).unwrap().unwrap().revision,
                CommandKind::RequestChanges,
            );
            change.decision_id = Some(feedback.clone());
            change.note =
                Some("Förtydliga svenska modellrubriken till Förbereda tjänsteförslag.".into());
            store.command(&run, &change).unwrap();
            let epoch = store.current_epoch(&run).unwrap();
            let handle = RunHandle {
                store: &store,
                backend: &backend,
                run_id: &run,
                epoch,
                call_timeout: Duration::from_secs(60),
            };
            let result=probe_tool(&handle,"update_titles",json!({"repositoryId":repo,"modelId":pilot_id,"languageId":sv,"title":"Förbereda tjänsteförslag"})).await;
            assert_eq!(
                result["data"]["okCount"]
                    .as_u64()
                    .or_else(|| result["okCount"].as_u64()),
                Some(1),
                "{result}"
            );
            let review = backend
                .call(
                    "review_process_model",
                    json!({"repositoryId":repo,"modelId":pilot_id}),
                )
                .await
                .unwrap();
            let view = store.view(&run).unwrap().unwrap();
            let review = review.get("data").unwrap_or(&review);
            super::agent::record_review(
                &store,
                &view,
                RunMode::Continue,
                epoch,
                review,
                Some(pilot_id),
            )
            .unwrap()
            .unwrap();
            let revised = store
                .save_artifact(
                    &run,
                    epoch,
                    "pilot_build",
                    "evidence",
                    &json!({"pilotModelId":pilot_id,"comment":"Förbereda tjänsteförslag"})
                        .to_string(),
                    &json!([]),
                )
                .unwrap();
            store
                .record_plan_evidence(&run, epoch, "pilot_build", &revised.artifact_id)
                .unwrap();
            evidence[1] = revised.artifact_id.clone();
            decision = store
                .request_decision_with_identity(
                    &run,
                    epoch,
                    &DecisionRequest {
                        title: "Granska ändrad pilot".into(),
                        summary: "Det svenska modellnamnet är ändrat.".into(),
                        evidence,
                        repository_id: Some(repo.into()),
                        classes: vec![],
                        area: None,
                        new_repository: None,
                        languages: vec![],
                        options: vec![],
                    },
                    None,
                    Some("pilot_review"),
                )
                .unwrap();
            super::approve_review(&store, &run, &decision);
            let epoch = store.current_epoch(&run).unwrap();
            let approval=store.save_artifact(&run,epoch,"pilot-approval","decision",&json!({
                "pilotBuildArtifactId":revised.artifact_id,"pilotReviewDecisionId":decision.decision_id,
                "feedbackDecisionIds":[feedback],"feedbackMessageSeqs":[],"decisions":[{
                    "id":"pilot-title","description":"Förtydliga den svenska modellrubriken","appliesTo":"pilot",
                    "feedbackDecisionIds":[feedback],"feedbackMessageSeqs":[]
                }]
            }).to_string(),&json!([])).unwrap();
            store
                .record_plan_evidence(&run, epoch, "pilot_approval", &approval.artifact_id)
                .unwrap();
            eprintln!("Pilot comment applied and revision approved");
        } else {
            super::approve_review(&store, &run, &decision);
        }
        let epoch = store.current_epoch(&run).unwrap();
        if full {
            let view = store.view(&run).unwrap().unwrap();
            assert!(view.pending_decision.is_none());
            let mandate = view.mandate.unwrap();
            assert_eq!(mandate.repository_id, repo);
            assert!(
                store
                    .decision_history(&run)
                    .unwrap()
                    .iter()
                    .any(|d| d["decision"]["decisionId"] == mandate.decision_id
                        && d["decision"]["purpose"] == "build_write")
            );
        } else {
            super::assert_build_granted(&store, &run, &decision.decision_id);
        }
        eprintln!("Pilot approved; build mandate issued");
        store
            .tx(|tx| {
                tx.execute(
                    "INSERT INTO ims_detail_runs(run_id,version) VALUES(?1,1)",
                    [&run],
                )?;
                Ok(())
            })
            .unwrap();
        let fixture = super::proposal::cases();
        let source = &fixture["valid"]["sources"][0];
        let quote = source["quote"].as_str().unwrap();
        for draft in drafts {
            let mut draft = draft.clone();
            draft["sources"][0]["quote"] = json!(quote);
            draft["sources"][0]["textVersion"] = json!(super::store::digest(quote));
            draft["sources"][0]["endChar"] = json!(quote.chars().count());
            store
                .save_manifest_proposal(&run, epoch, &draft, "m1")
                .unwrap();
        }
        context::seed_work(&store, &store.view(&run).unwrap().unwrap());
        let active = store
            .change_work_item(&run, epoch, super::store::WorkAction::Next(None))
            .unwrap()
            .active
            .unwrap();
        assert_eq!(active.id, drafts[0]["processId"].as_str().unwrap());
        let handle = RunHandle {
            store: &store,
            backend: &backend,
            run_id: &run,
            epoch,
            call_timeout: Duration::from_secs(60),
        };
        let outcome = handle
            .execute(
                "create_process_model",
                json!({"repositoryId":repo,"title":active.name,"languageId":seed["languageId"]})
                    .as_object()
                    .unwrap()
                    .clone(),
                true,
            )
            .await;
        assert!(matches!(outcome, Outcome::Done { .. }), "{outcome:?}");
        let model = store
            .active_work_item(&run)
            .unwrap()
            .unwrap()
            .model_id
            .unwrap();
        eprintln!("Created model and bound work item before restart: {model}");
        manager.close().await.unwrap();
        store
            .command(&run, &cmd("live-stop", 0, CommandKind::Stop))
            .unwrap();
        let stopped = store.view(&run).unwrap().unwrap();
        store
            .command(
                &run,
                &cmd("live-resume", stopped.revision, CommandKind::Resume),
            )
            .unwrap();
        let epoch = store.current_epoch(&run).unwrap();
        let manager = Arc::new(start().await.unwrap());
        let backend = RunBackend {
            reader: manager.clone(),
            writer: Some(manager.clone()),
            deleter: None,
        };
        let catalogue = manager.marked_tools().unwrap();
        let provider = Provider::new(vec![
            vec![("ims_draw_detail", json!({}))],
            vec![(
                "review_process_model",
                json!({"modelId":model,"repositoryId":repo}),
            )],
            vec![(
                "ims_work_item",
                json!({"action":"finish","modelId":model,
                "warningsExplanation":"Synthetic fixture; intentionally limited to the tested handover and external receipt."}),
            )],
        ]);
        let sources: Arc<dyn Sources> = Arc::new(FakeSources);
        let job = job(&store, &run, epoch, RunMode::Reconcile);
        let stop = store.clone();
        let stop_run = run.clone();
        let cancel = job.cancel.clone();
        *provider.after_script.lock().unwrap() = Some(Box::new(move || {
            if !full {
                stop.command(&stop_run, &cmd("probe-complete", 0, CommandKind::Stop))
                    .unwrap();
            }
            cancel.cancel();
        }));
        let end = drive(Drive {
            provider: &provider,
            backend: &backend,
            store: &store,
            sources: &sources,
            data: std::path::Path::new(""),
            job: &job,
            modelm8_tools: &catalogue,
            method: Default::default(),
            call_timeout: Duration::from_secs(60),
            inference_policy: Default::default(),
        })
        .await;
        assert_eq!(end, End::Cancelled);
        if !full {
            assert_eq!(store.view(&run).unwrap().unwrap().state, RunState::Stopped);
        }
        let events = store.events_after(&run, 0, 500).unwrap().events;
        for event in events.iter().filter(|e| {
            matches!(
                e.kind.as_str(),
                "item.changed" | "model.reviewed" | "write.succeeded" | "run.failed"
            ) || (e.kind == "tool.completed" && e.data["ok"] == false)
        }) {
            eprintln!("{} {} {}", event.seq, event.kind, event.message);
            if event.data["ok"] == false {
                eprintln!("{}", event.data["error"]);
            }
        }
        let result = store
            .ims_result(&run, &format!("model/{}", active.id))
            .unwrap()
            .expect("missing drawing receipt");
        assert_eq!(result.payload["ok"], true, "{end:?} {}", result.payload);
        assert_eq!(result.payload["modelId"], model);
        assert!(store.model_review_current(&run, &model));
        let items = store.work_items(&run).unwrap();
        assert!(
            items
                .iter()
                .any(|i| i.id == active.id && i.status == "done"),
            "{end:?}"
        );
        assert_eq!(
            store.active_work_item(&run).unwrap().unwrap().id,
            drafts[1]["processId"].as_str().unwrap()
        );
        if full {
            run_live_delivery(
                &store, &run, &backend, &catalogue, &sources, epoch, &seed, &model, &sv, &directory,
            )
            .await;
            manager.close().await.unwrap();
            return;
        }
        let pilot_after=backend.call("check_ims_model",json!({"repositoryId":repo,"modelId":pilot_id,"proposal":pilot["proposal"],"symbols":pilot["symbols"]})).await.unwrap();
        assert_eq!(pilot_after, prior);
        let models = backend
            .call(
                "find_models",
                json!({"repositoryId":repo,"maxResults":"25"}),
            )
            .await
            .unwrap();
        let models = crate::simple_web::first_array(&models).unwrap();
        assert_eq!(models.len(), 2, "one pilot and one detail");
        let approved = events
            .iter()
            .find(|e| e.kind == "decision.approved" && e.data["decisionId"] == decision.decision_id)
            .unwrap();
        let receipt = events
            .iter()
            .find(|e| {
                e.kind == "proposal.result" && e.data["node"] == format!("model/{}", active.id)
            })
            .unwrap();
        eprintln!(
            "Pilot approval to first verified detail: {} ms",
            receipt.at - approved.at
        );
        std::fs::write(
            directory.join("events.json"),
            serde_json::to_vec_pretty(&events).unwrap(),
        )
        .unwrap();
        manager.close().await.unwrap();
    }

    async fn probe_tool<B: super::gate::Backend>(
        handle: &super::gate::RunHandle<'_, B>,
        tool: &str,
        args: Value,
    ) -> Value {
        use super::gate::Outcome;
        let result = handle
            .execute(tool, args.as_object().unwrap().clone(), true)
            .await;
        let Outcome::Done { result, .. } = result else {
            panic!("{tool}: {result:?}")
        };
        super::delivery::parsed(result)
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_live_delivery(
        store: &Arc<Store>,
        run: &str,
        backend: &super::agent::RunBackend,
        catalogue: &Value,
        sources: &Arc<dyn Sources>,
        epoch: i64,
        seed: &Value,
        first: &str,
        sv: &str,
        directory: &std::path::Path,
    ) {
        use super::gate::{Backend, RunHandle};
        let repo = seed["repositoryId"].as_str().unwrap();
        let en = seed["languageId"].as_str().unwrap();
        let pilot = &seed["pilot"];
        let pilot_id = pilot["modelId"].as_str().unwrap();
        let handle = RunHandle {
            store,
            backend,
            run_id: run,
            epoch,
            call_timeout: Duration::from_secs(60),
        };
        let backend_call = async |tool: &str, args: Value| backend.call(tool, args).await.unwrap();
        let script = async |rounds, epoch| {
            let provider = Provider::new(rounds);
            let job = job(store, run, epoch, RunMode::Continue);
            let cancel = job.cancel.clone();
            *provider.after_script.lock().unwrap() = Some(Box::new(move || cancel.cancel()));
            drive(Drive {
                provider: &provider,
                backend,
                store,
                sources,
                data: std::path::Path::new(""),
                job: &job,
                modelm8_tools: catalogue,
                method: Default::default(),
                call_timeout: Duration::from_secs(60),
                inference_policy: Default::default(),
            })
            .await
        };
        let report = || {
            let events = store.events_after(run, 0, 500).unwrap().events;
            std::fs::write(
                directory.join("events.json"),
                serde_json::to_vec_pretty(&events).unwrap(),
            )
            .unwrap();
            for e in events.iter().rev().take(6).rev() {
                eprintln!(
                    "{} {} {} {}",
                    e.seq,
                    e.kind,
                    e.message,
                    e.data.get("error").unwrap_or(&Value::Null)
                );
            }
        };
        let new_model = async |title: &str, kind: &str| {
            let r = probe_tool(
                &handle,
                "create_process_model",
                json!({"repositoryId":repo,"languageId":en,"title":title,"modelType":kind}),
            )
            .await;
            r.pointer("/data/uuid")
                .or_else(|| r.pointer("/data/model/uuid"))
                .unwrap_or_else(|| panic!("{r}"))
                .as_str()
                .unwrap()
                .to_owned()
        };
        let review = |model: &str, kind: Option<&str>| {
            let mut args = json!({"repositoryId":repo,"modelId":model});
            if let Some(kind) = kind {
                args["overviewKind"] = json!(kind);
            }
            vec![("review_process_model", args)]
        };
        let finish = |model: &str| {
            vec![(
                "ims_work_item",
                json!({"action":"finish","modelId":model,
            "warningsExplanation":"Syntetiskt prov med avgränsade processer, överlämning och språk."}),
            )]
        };
        let second_item = store.active_work_item(run).unwrap().unwrap();
        let second = new_model(&second_item.name, "process").await;
        script(
            vec![
                vec![("ims_draw_detail", json!({}))],
                review(&second, None),
                finish(&second),
            ],
            epoch,
        )
        .await;
        report();
        let first_key = seed["drafts"][0]["processId"].as_str().unwrap();
        let second_key = seed["drafts"][1]["processId"].as_str().unwrap();
        let receipt = |id: &str| {
            store
                .ims_result(run, &format!("model/{id}"))
                .unwrap()
                .unwrap()
                .payload
        };
        let second_receipt = receipt(second_key);
        assert_eq!(second_receipt["ok"], true);
        assert_eq!(second_receipt["modelId"], second);
        assert_eq!(
            pilot["symbols"]["result"],
            second_receipt["symbols"]["input"]
        );
        let handoff = backend_call(
            "verify_handoffs",
            json!({"repositoryId":repo,"handoffs":[{
                "fromModelId":pilot_id,"toModelId":second,"symbolId":pilot["symbols"]["result"]
            }]}),
        )
        .await;
        assert_eq!(handoff["data"]["allPass"], true, "{handoff}");
        eprintln!("Second detail and handoff verified");
        probe_tool(&handle,"create_document_root",json!({"repositoryId":repo,"languageId":en,
            "key":"ims-synthetic","title":"Synthetic fixture","value":"https://example.org/ims-synthetic/"})).await;
        probe_tool(
            &handle,
            "link_document",
            json!({"repositoryId":repo,"languageId":en,
            "symbolId":second_receipt["symbols"]["a1"],"title":"Synthetic guide",
            "titles":{(en):"Synthetic guide",(sv):"Syntetisk guide"},
            "documentRootKey":"ims-synthetic","relativePath":"guide.pdf","type":"URL"}),
        )
        .await;

        let overview = store.active_work_item(run).unwrap().unwrap();
        assert_eq!(overview.id, "services");
        let l1 = new_model(&overview.name, "general").await;
        let mut titles = vec![json!({"modelId":l1,"title":"Förvalta tjänster","languageId":sv})];
        for (index, (model, proposal)) in [
            (pilot_id, &pilot["proposal"]),
            (first, &seed["drafts"][0]),
            (second.as_str(), &seed["drafts"][1]),
        ]
        .into_iter()
        .enumerate()
        {
            let title = proposal["title"].as_str().unwrap();
            let symbol = probe_tool(
                &handle,
                "create_symbol",
                json!({"repositoryId":repo,"languageId":en,
                "title":title,"objectType":"process","forceCreate":true}),
            )
            .await;
            let symbol_id = symbol
                .pointer("/data/uuid")
                .or_else(|| symbol.pointer("/data/symbolId"))
                .unwrap_or_else(|| panic!("{symbol}"));
            probe_tool(
                &handle,
                "reuse_symbol",
                json!({"repositoryId":repo,"modelId":l1,"symbolId":symbol_id,
                "languageId":en,"objectType":"process","x":80+200*index,"y":100}),
            )
            .await;
            probe_tool(
                &handle,
                "link_breakdown",
                json!({"repositoryId":repo,"detailModelId":model,"overviewSymbolId":symbol_id}),
            )
            .await;
            titles.push(json!({"symbolId":symbol_id,"currentTitle":title,"title":proposal["titles"]["sv_SE"],"languageId":sv}));
        }
        let t = probe_tool(
            &handle,
            "update_titles",
            json!({"repositoryId":repo,"items":titles}),
        )
        .await;
        assert_eq!(
            t["data"]["okCount"]
                .as_u64()
                .or_else(|| t["okCount"].as_u64()),
            Some(4),
            "{t}"
        );
        script(vec![review(&l1, Some("grouping")), finish(&l1)], epoch).await;
        report();
        let items = store.work_items(run).unwrap();
        let l0 = items
            .iter()
            .find(|i| i.id == "main")
            .unwrap()
            .model_id
            .clone()
            .expect("L0 was not created");
        // The automatic builder creates the map in the primary language. Fill its secondary
        // language slots before the normal overview review and finish.
        let links = backend_call("get_breakdowns", json!({"repositoryId":repo,"modelId":l1})).await;
        let links = links.get("data").unwrap_or(&links);
        let chevron = links["breakdowns"]
            .as_array()
            .unwrap()
            .iter()
            .find_map(|r| r.pointer("/symbol/uuid"))
            .unwrap();
        probe_tool(&handle,"update_titles",json!({"repositoryId":repo,"items":[
            {"modelId":l0,"title":"Main process map","languageId":en,"titles":{(sv):"Huvudprocesskarta"}},
            {"symbolId":chevron,"currentTitle":"Manage services","title":"Förvalta tjänster","languageId":sv}
        ]})).await;
        if store.active_work_item(run).unwrap().is_some() {
            script(vec![review(&l0, Some("grouping")), finish(&l0)], epoch).await;
        }
        report();
        assert!(
            store
                .work_items(run)
                .unwrap()
                .iter()
                .all(|i| i.status == "done"),
            "{}",
            store.delivery_check(run).unwrap()
        );

        let doc = store
            .save_artifact(
                run,
                epoch,
                "delivery",
                "text",
                "Syntetisk leverans med två detaljer efter pilot och verifierad navigering.",
                &json!([]),
            )
            .unwrap();
        store
            .record_plan_evidence(run, epoch, "delivery", &doc.artifact_id)
            .unwrap();
        // No evidence is named: JAIne reviews stale models and fills it in when asked.
        script(vec![vec![("ims_request_decision",json!({
            "purpose":"delivery_review","title":"Granska syntetisk leverans","summary":"Verifierad modellkedja med dokumentlänk och överlämning.",
            "evidence":[],"languages":["en_GB","sv_SE"]
        }))]],epoch).await;
        report();
        let view = store.view(run).unwrap().unwrap();
        let decision = view
            .pending_decision
            .as_ref()
            .expect("delivery decision was not requested");
        assert_eq!(decision.purpose.as_deref(), Some("delivery_review"));
        super::approve_pending(store, run, "approve-live-delivery");
        let epoch = store.current_epoch(run).unwrap();
        script(
            vec![vec![(
                "ims_complete",
                json!({"summary":"Det syntetiska leveransprovet är klart."}),
            )]],
            epoch,
        )
        .await;
        report();
        assert_eq!(store.view(run).unwrap().unwrap().state, RunState::Completed);
        for (model, proposal, symbols) in [
            (pilot_id, &pilot["proposal"], pilot["symbols"].clone()),
            (
                first,
                &seed["drafts"][0],
                receipt(first_key)["symbols"].clone(),
            ),
            (
                second.as_str(),
                &seed["drafts"][1],
                second_receipt["symbols"].clone(),
            ),
        ] {
            let read = backend_call(
                "check_ims_model",
                json!({"repositoryId":repo,"modelId":model,"proposal":proposal,"symbols":symbols}),
            )
            .await;
            assert_eq!(read["data"]["ok"], true, "{read}");
            assert!(store.model_review_current(run, model));
        }
        let models = backend_call(
            "find_models",
            json!({"repositoryId":repo,"maxResults":"25"}),
        )
        .await;
        assert_eq!(crate::simple_web::first_array(&models).unwrap().len(), 5);
        eprintln!("Complete: approved delivery and five models without duplicates");
    }

    #[tokio::test]
    async fn the_latest_draft_is_drawn_and_the_agent_never_gives_its_version() {
        let (store, run, epoch) = super::build_items("latest-draft");
        store
            .tx(|tx| {
                tx.execute(
                    "INSERT INTO ims_detail_runs (run_id, version) VALUES (?1, 1)",
                    [&run],
                )?;
                Ok(())
            })
            .unwrap();
        store
            .tx(|tx| {
                tx.execute(
                    "UPDATE work_items SET model_id=?1 WHERE run_id=?2 AND status='active'",
                    rusqlite::params![super::MODEL_A, run],
                )?;
                Ok(())
            })
            .unwrap();
        let manifest = store.view(&run).unwrap().unwrap().source_manifest_id;
        // The second one is a rename made after the first was written, and nobody reviewed it.
        for (revision, title) in [(1, "Granska"), (2, "Granska ärendet")] {
            let p = json!({"schemaVersion":1,"processId":"a","revision":revision,"language":"sv_SE",
                "title":"Alpha","sources":[],"activities":[{"id":"a1","title":title,"evidence":[]}],
                "relations":[],"objects":[],"openQuestions":[]});
            store
                .save_manifest_proposal(&run, epoch, &p, &manifest)
                .unwrap();
        }
        let backend = Mock::new(Mode::Answer(|tool, args| match tool {
            "validate_ims_proposal" => json!({"ok":true,"needsReview":false,"findings":[]}),
            "draw_ims_proposal" => {
                json!({"data":{"modelId":args["modelId"],"revision":args["proposal"]["revision"],"symbols":{},"ok":true,"findings":[]}})
            }
            _ => json!({"data": []}),
        }));
        store
            .record_model(&run, epoch, super::MODEL_B, "Beta", true)
            .unwrap();
        let job_for_review = job(&store, &run, epoch, RunMode::Continue);
        super::proposal_review::review(&job_for_review, &backend, Duration::from_secs(2), "a")
            .await
            .unwrap();
        let (_, draft) = store.active_proposal(&run, "a").unwrap().unwrap();
        let refused = |model: &str, proposal: Value| {
            let intent = store::OpIntent {
                tool: "draw_ims_proposal".into(),
                class: super::gate::classify("draw_ims_proposal").unwrap(),
                repository_id: super::REPO.into(),
                target: None,
                args_digest: "test".into(),
                summary: "draw".into(),
                args: json!({"modelId":model,"proposal":proposal}),
            };
            let reason = store
                .begin_operation(&run, epoch, &intent)
                .unwrap_err()
                .to_string();
            assert!(reason.contains("wrong or unbound"), "{reason}");
        };
        for tool in [
            "add_process_step",
            "create_symbol",
            "reuse_symbol",
            "create_canvas_edge",
            "set_activity_performer",
        ] {
            let intent = store::OpIntent {
                tool: tool.into(),
                class: super::gate::classify(tool).unwrap(),
                repository_id: super::REPO.into(),
                target: None,
                args_digest: "test".into(),
                summary: "manual".into(),
                args: json!({"modelId":super::MODEL_A}),
            };
            assert!(
                store
                    .begin_operation(&run, epoch, &intent)
                    .unwrap_err()
                    .to_string()
                    .contains("ims_draw_detail")
            );
        }
        refused(super::MODEL_B, draft.clone());
        let mut wrong = draft.clone();
        wrong["processId"] = json!("b");
        refused(super::MODEL_A, wrong);
        let mut stale = draft.clone();
        stale["activities"][0]["title"] = json!("Stale");
        refused(super::MODEL_A, stale);
        store
            .tx(|tx| {
                tx.execute(
                    "UPDATE work_items SET model_id=NULL WHERE run_id=?1 AND status='active'",
                    [&run],
                )?;
                Ok(())
            })
            .unwrap();
        refused(super::MODEL_A, draft);
        store
            .tx(|tx| {
                tx.execute(
                    "UPDATE ims_results SET current=0 WHERE run_id=?1 AND node='review/detail/a'",
                    [&run],
                )?;
                Ok(())
            })
            .unwrap();
        store
            .tx(|tx| {
                tx.execute(
                    "UPDATE work_items SET model_id=?1 WHERE run_id=?2 AND status='active'",
                    rusqlite::params![super::MODEL_A, run],
                )?;
                Ok(())
            })
            .unwrap();
        let mandate = store.view(&run).unwrap().unwrap().mandate.unwrap();
        let question = store
            .request_decision(
                &run,
                epoch,
                &DecisionRequest {
                    title: "How should this detail be built?".into(),
                    summary: "The active detail already has its model.".into(),
                    evidence: vec![],
                    repository_id: None,
                    classes: vec![],
                    area: None,
                    new_repository: None,
                    languages: vec![],
                    options: vec![],
                },
            )
            .unwrap();
        let waiting = store.view(&run).unwrap().unwrap();
        let mut reply = cmd(
            "continue-structured",
            waiting.revision,
            CommandKind::RequestChanges,
        );
        reply.decision_id = Some(question.decision_id);
        reply.note = Some("Continue using the structured proposal.".into());
        let next = store.command(&run, &reply).unwrap().run;
        assert_eq!(next.mandate, Some(mandate));
        assert_eq!(
            store
                .active_work_item(&run)
                .unwrap()
                .unwrap()
                .model_id
                .as_deref(),
            Some(super::MODEL_A)
        );
        let epoch = store.current_epoch(&run).unwrap();
        let provider = Provider::new(vec![
            vec![("ims_draw_detail", json!({}))],
            vec![("ims_block", json!({"reason":"test complete"}))],
        ]);
        run_drive(
            &store,
            &backend,
            &provider,
            &job(&store, &run, epoch, RunMode::Continue),
        )
        .await;
        let calls = backend.calls.lock().unwrap();
        let drawn: Vec<_> = calls
            .iter()
            .filter(|c| c.0 == "draw_ims_proposal")
            .collect();
        assert_eq!(drawn.len(), 1);
        assert_eq!(
            drawn[0].1["proposal"]["activities"][0]["title"],
            "Granska ärendet"
        );
        assert!(!calls.iter().any(|c| c.0 == "create_process_model"));
        let schemas = provider.schemas.lock().unwrap();
        for tool in [
            super::detail::tool(),
            super::proposal_review::tool(),
            super::proposal_review::draw_tool(),
        ] {
            let params = &tool["function"]["parameters"];
            assert!(params["properties"].get("baseRevision").is_none());
            assert!(
                !params["required"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|k| k == "baseRevision")
            );
        }
        assert!(!schemas[0].to_string().contains("baseRevision"));
        assert_eq!(drawn[0].1["modelId"], super::MODEL_A);
        let view = store.view(&run).unwrap().unwrap();
        let resumed = cmd("resume-after-draw", view.revision, CommandKind::Resume);
        store.command(&run, &resumed).unwrap();
        let epoch = store.current_epoch(&run).unwrap();
        store.finish_reconcile(&run, epoch).unwrap();

        let finish = || super::store::WorkAction::Finish {
            model: super::MODEL_A,
            explanation: None,
            advance: true,
        };
        assert!(
            store.change_work_item(&run, epoch, finish()).is_err(),
            "drawing alone is not model review"
        );
        store
            .record_model_review(&run, epoch, super::MODEL_A, 0, 0)
            .unwrap();
        let change = store.change_work_item(&run, epoch, finish()).unwrap();
        assert_eq!(change.finished.unwrap().id, "a");
        assert_eq!(change.active.unwrap().id, "b");
        assert!(store.change_work_item(&run, epoch, finish()).is_err());
    }

    /// A link written after the review of Alpha, and a finish with no review call of its own.
    async fn finish_after_a_link(key: &str, errors: i64) -> (Arc<Store>, String, Mock, Provider) {
        let (store, run, epoch) = super::build_items(key);
        let link = store::OpIntent {
            tool: "link_document".into(),
            class: gate::classify("link_document").unwrap(),
            repository_id: REPO.into(),
            target: None,
            args_digest: "digest".into(),
            summary: "link_document".into(),
            args: json!({"modelId": super::MODEL_A}),
        };
        let op = store.begin_operation(&run, epoch, &link).unwrap();
        store
            .finish_operation(&run, &op, store::OpResult::Succeeded, json!({}))
            .unwrap();
        assert!(!store.model_review_current(&run, super::MODEL_A));
        let backend = Mock::new(Mode::Reply(json!({
            "modelId": super::MODEL_A,
            "summary": {"errorCount": errors, "warningCount": 0},
        })));
        let provider = Provider::new(vec![
            vec![(
                "ims_work_item",
                json!({"action":"finish","modelId":super::MODEL_A}),
            )],
            vec![("ims_block", json!({"reason":"test complete"}))],
        ]);
        let sources: Arc<dyn Sources> = Arc::new(FakeSources);
        let catalogue = json!([{"type": "function", "function": {"name": "review_process_model", "parameters": {"properties": {"repositoryId": {}}}}}]);
        let j = job(&store, &run, epoch, RunMode::Continue);
        drive(Drive {
            provider: &provider,
            backend: &backend,
            store: &store,
            sources: &sources,
            data: std::path::Path::new(""),
            job: &j,
            modelm8_tools: &catalogue,
            method: Default::default(),
            call_timeout: Duration::from_secs(2),
            inference_policy: Default::default(),
        })
        .await;
        (store, run, backend, provider)
    }

    /// The server as the main process map is built: a new id for the model and each symbol.
    fn map_server(tool: &str, args: &Value) -> Value {
        match tool {
            "check_titles" => json!({"issues": []}),
            "create_process_model" => json!({"data": {"uuid": super::MODEL_B}}),
            "create_symbol" => json!({"data": {"symbolId": uuid::Uuid::new_v4().to_string()}}),
            "review_process_model" => json!({
                "modelId": args["modelId"], "modelTitle": "Huvudprocesskarta",
                "overviewKind": "grouping", "summary": {"errorCount": 0, "warningCount": 0},
            }),
            _ => json!({"data": []}),
        }
    }

    #[tokio::test]
    async fn jaine_builds_the_main_process_map_itself_as_a_general_model() {
        let (store, run, epoch) = super::build_items("start-map");
        store
            .tx(|tx| {
                tx.execute("DELETE FROM work_items WHERE run_id=?1", [&run])?;
                tx.execute("DELETE FROM models WHERE run_id=?1", [&run])?;
                Ok(())
            })
            .unwrap();
        store
            .seed_work_items(
                &run,
                &[
                    json!({"id":"top","name":"Ledningssystem","level":"L0","kind":"flow"}),
                    json!({"id":"a","name":"Alpha","level":"L1","kind":"grouping","parent":"top","band":"core"}),
                    json!({"id":"b","name":"Beta","level":"L1","kind":"detail","parent":"top","band":"support"}),
                ],
                None,
            )
            .unwrap();
        store
            .tx(|tx| {
                tx.execute("UPDATE work_items SET status='done', model_id=?2 WHERE run_id=?1 AND item_id='a'", [&run, super::MODEL_A])?;
                tx.execute("UPDATE work_items SET status='done', model_id=?2 WHERE run_id=?1 AND item_id='b'", [&run, &uuid::Uuid::new_v4().to_string()])?;
                Ok(())
            })
            .unwrap();
        store
            .change_work_item(&run, epoch, store::WorkAction::Next(Some("top")))
            .unwrap();
        let backend = Mock::new(Mode::Answer(map_server));
        let provider = Provider::new(vec![vec![("ims_block", json!({"reason":"test complete"}))]]);
        let sources: Arc<dyn Sources> = Arc::new(FakeSources);
        let catalogue: Value = [
            "create_process_model",
            "create_symbol",
            "reuse_symbol",
            "link_breakdown",
            "review_process_model",
        ]
        .iter()
        .map(|name| json!({"type": "function", "function": {"name": name, "parameters": {"properties": {"repositoryId": {}}}}}))
        .collect::<Vec<_>>()
        .into();
        let j = job(&store, &run, epoch, RunMode::Continue);
        drive(Drive {
            provider: &provider,
            backend: &backend,
            store: &store,
            sources: &sources,
            data: std::path::Path::new(""),
            job: &j,
            modelm8_tools: &catalogue,
            method: Default::default(),
            call_timeout: Duration::from_secs(2),
            inference_policy: Default::default(),
        })
        .await;
        let calls = backend.calls.lock().unwrap();
        let of = |tool: &str| -> Vec<&Value> {
            calls
                .iter()
                .filter(|(name, _)| name == tool)
                .map(|(_, args)| args)
                .collect()
        };
        let map = of("create_process_model");
        assert_eq!(map.len(), 1, "{calls:?}");
        assert_eq!(map[0]["title"], "Huvudprocesskarta");
        assert_eq!(map[0]["modelType"], "general");
        let boxes: Vec<(&str, i64)> = of("create_symbol")
            .iter()
            .zip(of("reuse_symbol"))
            .map(|(symbol, vertex)| {
                (
                    symbol["title"].as_str().unwrap(),
                    vertex["y"].as_i64().unwrap(),
                )
            })
            .collect();
        assert_eq!(boxes, [("Alpha", 153), ("Beta", 313)]);
        assert_eq!(of("link_breakdown").len(), 2);
        assert_eq!(of("link_breakdown")[0]["detailModelId"], super::MODEL_A);
        let items = store.work_items(&run).unwrap();
        assert_eq!(
            (
                items[0].name.as_str(),
                items[0].form.as_str(),
                items[0].status.as_str()
            ),
            ("Huvudprocesskarta", "grouping", "done")
        );
    }

    /// The canvas lists each symbol as the vertex of the same name.
    fn flow_server(tool: &str, args: &Value) -> Value {
        match tool {
            "check_titles" => json!({"issues": []}),
            "create_symbol" => {
                json!({"data": {"symbolId": format!("s-{}", args["title"].as_str().unwrap())}})
            }
            "list_canvas_vertices" => {
                let rows: Vec<Value> = ["P1", "P2", "s-Behov", "s-Lösning", "s-Tjänst"]
                    .iter()
                    .map(|name| json!({"uuid": format!("v-{name}"), "symbol": {"uuid": name}}))
                    .collect();
                json!({"data": rows})
            }
            _ => json!({"data": []}),
        }
    }

    #[tokio::test]
    async fn a_core_flow_is_drawn_through_the_core_boxes_in_order() {
        let (store, run, epoch) = super::build_items("core-flow");
        let backend = Mock::new(Mode::Answer(flow_server));
        let handle = super::handle(&store, &backend, &run, epoch);
        super::super::delivery::draw_flow(
            &handle,
            super::REPO,
            super::MODEL_A,
            super::OTHER,
            &["Behov".into(), "Lösning".into(), "Tjänst".into()],
            &["P1".into(), "P2".into()],
        )
        .await
        .unwrap();
        let calls = backend.calls.lock().unwrap();
        let edges: Vec<(&str, &str)> = calls
            .iter()
            .filter(|(tool, _)| tool == "create_canvas_edge")
            .map(|(_, args)| {
                (
                    args["fromVertexId"].as_str().unwrap(),
                    args["toVertexId"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            edges,
            [
                ("v-s-Behov", "v-P1"),
                ("v-P1", "v-s-Lösning"),
                ("v-s-Lösning", "v-P2"),
                ("v-P2", "v-s-Tjänst"),
            ]
        );
    }

    /// A proposal with one name in English, and name rules that only refuse that one.
    fn proposal_server(tool: &str, args: &Value) -> Value {
        match tool {
            "propose_model_from_text" => json!({
                "proposalId": super::MODEL_B, "title": "Sälja varor",
                "chain": [{"kind": "activity", "title": "Sales"}],
            }),
            "check_titles" => {
                let english = args["titles"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|title| title["title"] == "Sales");
                if english {
                    json!({"issues": [{"title": "Sales", "objectType": "activity", "rule": "title-language", "hint": "Skriv på svenska."}]})
                } else {
                    json!({"issues": []})
                }
            }
            _ => json!({"data": {}}),
        }
    }

    #[tokio::test]
    async fn a_refused_name_is_corrected_on_apply_without_proposing_again() {
        let (store, run, epoch) = super::build_items("proposal-renames");
        store
            .tx(|tx| {
                tx.execute("DELETE FROM run_languages WHERE run_id=?1", [&run])?;
                tx.execute(
                    "INSERT INTO run_languages (run_id, languages) VALUES (?1, '[\"sv_SE\"]')",
                    [&run],
                )?;
                Ok(())
            })
            .unwrap();
        let backend = Mock::new(Mode::Answer(proposal_server));
        let apply = |renames: Value| {
            (
                "apply_model_proposal",
                json!({"proposalId": super::MODEL_B, "modelId": super::MODEL_A, "renames": renames}),
            )
        };
        let provider = Provider::new(vec![
            vec![("propose_model_from_text", json!({"text": "Sales"}))],
            vec![apply(json!({}))],
            vec![apply(json!({"Sales": "Sälja en vara"}))],
            vec![("ims_block", json!({"reason":"test complete"}))],
        ]);
        let sources: Arc<dyn Sources> = Arc::new(FakeSources);
        let catalogue: Value = ["propose_model_from_text", "apply_model_proposal"]
            .iter()
            .map(|name| json!({"type": "function", "function": {"name": name, "parameters": {"properties": {"repositoryId": {}}}}}))
            .collect::<Vec<_>>()
            .into();
        let j = job(&store, &run, epoch, RunMode::Continue);
        drive(Drive {
            provider: &provider,
            backend: &backend,
            store: &store,
            sources: &sources,
            data: std::path::Path::new(""),
            job: &j,
            modelm8_tools: &catalogue,
            method: Default::default(),
            call_timeout: Duration::from_secs(2),
            inference_policy: Default::default(),
        })
        .await;
        let calls = backend.calls.lock().unwrap();
        let applied: Vec<&Value> = calls
            .iter()
            .filter(|(tool, _)| tool == "apply_model_proposal")
            .map(|(_, args)| args)
            .collect();
        // The first is refused for the name; the renamed one reaches modelM8.
        assert_eq!(applied.len(), 1, "{calls:?}");
        assert_eq!(applied[0]["renames"]["Sales"], "Sälja en vara");
    }

    #[tokio::test]
    async fn what_each_area_hands_over_is_written_into_the_register() {
        let (store, run, epoch) = super::build_items("linked-areas");
        let register = json!({"processes": [
            {"id": "area", "name": "Drifta", "level": "L1", "kind": "grouping"},
            {"id": "a", "name": "Hantera incidenter", "level": "L2", "kind": "detail", "parent": "area", "flowId": "f-a"},
            {"id": "b", "name": "Hantera problem", "level": "L2", "kind": "detail", "parent": "area", "flowId": "f-b"},
        ]});
        let saved = store
            .save_artifact(
                &run,
                epoch,
                "register",
                "register",
                &register.to_string(),
                &json!([]),
            )
            .unwrap();
        let provider = Provider::new(vec![]);
        // Five answers about the chain, one of them cut off and one the other way round, and
        // then the name of what is handed over.
        let chain = "{\"chains\":[[\"{f-a}\",\"{f-b}\"]]}";
        provider.briefs.lock().unwrap().extend([
            chain,
            "",
            chain,
            "{\"chains\":[[\"{f-b}\",\"{f-a}\"]]}",
            chain,
            "{\"k1\":\"incident\"}",
        ]);
        for id in ["f-a", "f-b"] {
            let flow = json!({"id": id, "name": id, "start": "s", "end": "e", "steps": ["a"]});
            store
                .save_inventory(
                    &run,
                    &crate::ims_run::inventory::Inventoried {
                        source_id: id.into(),
                        name: id.into(),
                        flows: vec![serde_json::from_value(flow).unwrap()],
                        no_flows: String::new(),
                    },
                )
                .unwrap();
        }
        let backend = Mock::new(Mode::Answer(proposal_server));
        let sources: Arc<dyn Sources> = Arc::new(FakeSources);
        let catalogue = json!([]);
        let j = job(&store, &run, epoch, RunMode::Continue);
        let drive = Drive {
            provider: &provider,
            backend: &backend,
            store: &store,
            sources: &sources,
            data: std::path::Path::new(""),
            job: &j,
            modelm8_tools: &catalogue,
            method: Default::default(),
            call_timeout: Duration::from_secs(2),
            inference_policy: Default::default(),
        };
        let linked = crate::ims_run::agent::link_areas(&drive, &saved.artifact_id)
            .await
            .unwrap()
            .unwrap();
        let (_, content, _) = store.artifact(&run, &linked).unwrap().unwrap();
        let register: Value = serde_json::from_str(&content).unwrap();
        assert_eq!(register["processes"][0]["kind"], "flow");
        assert_eq!(
            register["processes"][0]["handovers"][0]["object"],
            "Incident"
        );
        assert_eq!(provider.asked.lock().unwrap().len(), 6);
        // An area that has its answer is not asked about again.
        assert_eq!(
            crate::ims_run::agent::link_areas(&drive, &linked).await,
            Ok(None)
        );
    }

    #[test]
    fn a_tree_that_is_not_the_registers_is_told_apart() {
        let item = |id: &str, kind: &str, parent: Option<&str>, model: &str| store::WorkItem {
            id: id.into(),
            kind: kind.into(),
            name: id.into(),
            parent: parent.map(str::to_owned),
            band: None,
            form: "grouping".into(),
            status: "done".into(),
            model_id: Some(model.into()),
        };
        let items = [
            item("top", "L0", None, "m0"),
            item("area", "L1", Some("top"), "m1"),
            item("flow", "L2", Some("area"), "m2"),
        ];
        let node = |id: &str, children: Vec<Value>| json!({"modelId": id, "children": children});
        let tree = |roots: Vec<Value>| json!({"data": {"roots": roots}});
        let right = tree(vec![node("m0", vec![node("m1", vec![node("m2", vec![])])])]);
        assert!(super::super::delivery::tree_problems(&items, &right).is_empty());
        // The flow hangs on the main process map with its area under it.
        let turned = tree(vec![node(
            "m0",
            vec![
                node("m1", vec![node("m2", vec![])]),
                node("m2", vec![node("m1", vec![])]),
            ],
        )]);
        let problems = super::super::delivery::tree_problems(&items, &turned);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("belongs further down"));
        let lost = tree(vec![node("m0", vec![node("m1", vec![])])]);
        assert!(super::super::delivery::tree_problems(&items, &lost)[0].contains("parent"));
    }

    #[tokio::test]
    async fn asking_for_the_delivery_reviews_the_stale_models_first() {
        let (store, run, epoch) = super::build_items("delivery-sweep");
        let link = store::OpIntent {
            tool: "link_document".into(),
            class: gate::classify("link_document").unwrap(),
            repository_id: REPO.into(),
            target: None,
            args_digest: "digest".into(),
            summary: "link_document".into(),
            args: json!({"modelId": super::MODEL_A}),
        };
        let op = store.begin_operation(&run, epoch, &link).unwrap();
        store
            .finish_operation(&run, &op, store::OpResult::Succeeded, json!({}))
            .unwrap();
        store
            .tx(|tx| {
                tx.execute(
                    "UPDATE work_items SET status='done' WHERE run_id=?1",
                    [&run],
                )?;
                Ok(())
            })
            .unwrap();
        assert!(
            store
                .stale_models(&run)
                .contains(&super::MODEL_A.to_owned())
        );
        let backend = Mock::new(Mode::Reply(json!({
            "modelId": super::MODEL_A,
            "summary": {"errorCount": 0, "warningCount": 0},
        })));
        let provider = Provider::new(vec![
            vec![(
                "ims_request_decision",
                json!({"purpose":"delivery_review","title":"Leverans","summary":"Klart"}),
            )],
            vec![("ims_block", json!({"reason":"test complete"}))],
        ]);
        let sources: Arc<dyn Sources> = Arc::new(FakeSources);
        let catalogue = json!([{"type": "function", "function": {"name": "review_process_model", "parameters": {"properties": {"repositoryId": {}}}}}]);
        let j = job(&store, &run, epoch, RunMode::Continue);
        drive(Drive {
            provider: &provider,
            backend: &backend,
            store: &store,
            sources: &sources,
            data: std::path::Path::new(""),
            job: &j,
            modelm8_tools: &catalogue,
            method: Default::default(),
            call_timeout: Duration::from_secs(2),
            inference_policy: Default::default(),
        })
        .await;
        assert!(
            backend
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|(tool, _)| tool == "review_process_model")
        );
        assert!(store.model_review_current(&run, super::MODEL_A));
    }

    #[tokio::test]
    async fn finish_reviews_a_model_written_after_its_review() {
        let (store, run, backend, provider) = finish_after_a_link("finish-reviews", 0).await;
        assert!(
            backend
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|(tool, _)| tool == "review_process_model")
        );
        assert_eq!(store.work_items(&run).unwrap()[0].status, "done");
        assert!(provider.requests.lock().unwrap()[1][1].contains("Active: Beta"));
    }

    #[tokio::test]
    async fn a_finish_refused_by_that_review_says_what_it_found() {
        let (store, run, _, provider) = finish_after_a_link("finish-refused", 2).await;
        assert_eq!(store.work_items(&run).unwrap()[0].status, "active");
        let answer = provider.requests.lock().unwrap()[1].join("\n");
        assert!(answer.contains("has 2 review error(s)"), "{answer}");
        assert!(
            answer.contains("JAIne ran review_process_model"),
            "{answer}"
        );
    }

    #[tokio::test]
    async fn the_model_of_an_overview_is_made_so_that_the_map_tool_can_fill_it() {
        let (store, run, epoch) = super::build_items_of("overview-as-map", "grouping");
        let backend = Mock::new(Mode::Ok);
        let provider = Provider::new(vec![
            vec![(
                "create_process_model",
                json!({"repositoryId": REPO, "title": "Huvudprocesskarta"}),
            )],
            vec![("ims_block", json!({"reason":"test complete"}))],
        ]);
        run_drive(
            &store,
            &backend,
            &provider,
            &job(&store, &run, epoch, RunMode::Continue),
        )
        .await;
        // create_process_map needs a tracked model, so the model is made first; the name is
        // checked as a map's, which is not held to the verb form.
        assert!(
            backend
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|(tool, args)| tool == "create_process_model"
                    && args["title"] == "Huvudprocesskarta")
        );
    }

    struct PilotSources;
    impl Sources for PilotSources {
        fn context(&self, _: &std::path::Path, _: &str, _: &str) -> Result<AgentContext, String> {
            Ok(AgentContext {
                mission_text: "Bygg".into(),
                sources: vec![],
                manifest_summary: "1 källa".into(),
                tools: vec![],
            })
        }
        fn call(
            &self,
            _: &std::path::Path,
            _: &str,
            _: &str,
            _: &str,
            _: Map<String, Value>,
        ) -> Result<String, String> {
            Ok("källtext".into())
        }
        fn verify(&self, _: &std::path::Path, _: &str, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn smoke_candidate(
            &self,
            _: &std::path::Path,
            _: &str,
            _: &str,
        ) -> Option<(String, String)> {
            Some(("source-1".into(), "Praxis.docx".into()))
        }
        fn smoke_source_file(
            &self,
            _: &std::path::Path,
            _: &str,
            _: &str,
            _: &str,
            _: &str,
        ) -> Result<(String, String), String> {
            Ok(("/mapp/Praxis.docx".into(), "digest".into()))
        }
    }

    struct PilotRepository(std::sync::Mutex<Vec<String>>);
    impl Backend for PilotRepository {
        async fn call(&self, tool: &str, _: Value) -> Result<Value, super::BackendError> {
            self.0.lock().unwrap().push(tool.to_owned());
            Ok(match tool {
                "run_ims_document_smoke" => {
                    json!({"data":{"passed":true,"cleanupVerified":true,"reused":true,"allPass":true,"attachmentVerified":true,"repositoryId":REPO,"languageIds":["sv"],"documentTypeIds":["type"],"descriptionTypeIds":["description"],"documentId":"doc"}})
                }
                "list_languages" => {
                    json!({"data":[{"uuid":"language-sv","name":"Svenska","defaultLanguage":true}]})
                }
                "create_process_model" => {
                    json!({"data":{"uuid":"44444444-4444-4444-8444-444444444444"}})
                }
                _ => json!({"data":[]}),
            })
        }
    }

    #[tokio::test]
    async fn an_approved_pilot_is_set_up_by_jaine_before_the_agent_starts() {
        let (store, run, epoch) = super::approved_pilot("pilot-setup");
        let backend = PilotRepository(Default::default());
        let provider = Provider::new(vec![vec![("ims_block", json!({"reason": "slut"}))]]);
        let sources: Arc<dyn Sources> = Arc::new(PilotSources);
        let catalogue = json!([{"type": "function", "function": {"name": "run_ims_document_smoke", "parameters": {"properties": {"repositoryId": {}}}}}]);
        let j = job(&store, &run, epoch, RunMode::Continue);
        drive(Drive {
            provider: &provider,
            backend: &backend,
            store: &store,
            sources: &sources,
            data: std::path::Path::new(""),
            job: &j,
            modelm8_tools: &catalogue,
            method: Default::default(),
            call_timeout: Duration::from_secs(2),
            inference_policy: Default::default(),
        })
        .await;
        let calls = backend.0.lock().unwrap().clone();
        let writes: Vec<&str> = calls
            .iter()
            .map(String::as_str)
            .filter(|c| matches!(*c, "run_ims_document_smoke" | "create_process_model"))
            .collect();
        assert_eq!(writes, ["run_ims_document_smoke", "create_process_model"]);
        assert!(store.pilot_model_exists(&run).unwrap());
        assert!(
            provider.requests.lock().unwrap()[0]
                .join("\n")
                .contains("modelId 44444444-4444-4444-8444-444444444444")
        );
        // The repository setup is registered from what JAIne verified, without the agent.
        let view = store.view(&run).unwrap().unwrap();
        let setup = view
            .plan_items
            .iter()
            .find(|i| i.id == "repository_setup")
            .unwrap();
        assert_eq!(setup.status, "done");
        let (_, content) = store
            .artifact_by_name(&run, "repository-setup")
            .unwrap()
            .unwrap();
        assert!(
            content.contains("verified_tool_results")
                && content.contains("document_structure_verified")
                && content.contains("write_scope_verified"),
            "{content}"
        );
        let events = store.events_after(&run, 0, 500).unwrap().events;
        let auto = events
            .iter()
            .find(|e| e.kind == "evidence.auto")
            .expect("the registration is logged");
        assert_eq!(auto.data["outcome"], "registered");
        // The same result registered again changes nothing, and the next decision says what is left.
        assert!(
            !store
                .register_verified_evidence(
                    &run,
                    epoch,
                    "repository_setup",
                    "repository-setup",
                    &content
                )
                .unwrap()
        );
        assert_eq!(
            store
                .artifact_by_name(&run, "repository-setup")
                .unwrap()
                .unwrap()
                .0
                .version,
            1
        );
        let next = context::next_decision(&store, &view).unwrap();
        assert!(
            next.contains("Next decision: pilot_review")
                && next.contains("evidence in place: repository setup")
                && next.contains("evidence still missing: pilot build"),
            "{next}"
        );
    }

    struct ReviewedRepository(std::sync::Mutex<Vec<String>>);
    impl Backend for ReviewedRepository {
        async fn call(&self, tool: &str, args: Value) -> Result<Value, super::BackendError> {
            self.0.lock().unwrap().push(tool.to_owned());
            Ok(match tool {
                "propose_model_from_text" => {
                    let check = json!({"title":"Granska", "objectType":"Activity", "pass":true,
                        "hint":"Use a verb describing the action and an object in every activity title."});
                    json!({"proposalId":"p", "modelType":"process","title":"Pilot","steps":[],
                        "namingChecks":[check,check]})
                }
                "apply_model_proposal" => {
                    json!({"data":{"modelId":args["modelId"],"placed":[{"title":"Steg"}],"linked":{"usedBy":1}},"methodologyNotes":["allmänt råd"]})
                }
                "review_process_model" => {
                    json!({"modelId":args["modelId"],"modelTitle":"Pilot","summary":{"errorCount":0,"warningCount":2},"correctionTools":["get_model_properties","delete_model"],"translations":{"passed":true,"symbolIds":["77777777-7777-4777-8777-777777777777"]}})
                }
                "list_languages" => {
                    json!({"data":[{"uuid":"sv","name":"Svenska","defaultLanguage":true}]})
                }
                _ => json!({"data":[]}),
            })
        }
    }

    #[tokio::test]
    async fn a_built_model_is_reviewed_by_jaine_in_the_same_answer() {
        let (store, run, epoch) = super::approved_pilot("auto-review");
        let model = "44444444-4444-4444-8444-444444444444";
        let backend = ReviewedRepository(Default::default());
        // The pilot model exists, as after the setup.
        let smoke = store
            .begin_operation(
                &run,
                epoch,
                &super::store::OpIntent {
                    tool: "run_ims_document_smoke".into(),
                    class: ToolClass::Create,
                    repository_id: REPO.into(),
                    target: None,
                    args_digest: "d".into(),
                    summary: "smoke".into(),
                    args: json!({}),
                },
            )
            .unwrap();
        store
            .finish_operation(
                &run,
                &smoke,
                super::store::OpResult::Succeeded,
                json!({"smokePassed": true}),
            )
            .unwrap();
        let create = store
            .begin_operation(
                &run,
                epoch,
                &super::store::OpIntent {
                    tool: "create_process_model".into(),
                    class: ToolClass::Create,
                    repository_id: REPO.into(),
                    target: None,
                    args_digest: "d".into(),
                    summary: "create".into(),
                    args: json!({"title":"Pilot"}),
                },
            )
            .unwrap();
        store
            .finish_operation(
                &run,
                &create,
                super::store::OpResult::Succeeded,
                json!({"pilotModelId": model, "createdModelId": model}),
            )
            .unwrap();
        let provider = Provider::new(vec![
            vec![("propose_model_from_text", json!({"text":"Granska"}))],
            vec![(
                "apply_model_proposal",
                json!({"repositoryId": REPO, "modelId": model, "proposalId": "p"}),
            )],
            vec![("ims_block", json!({"reason": "slut"}))],
        ]);
        let sources: Arc<dyn Sources> = Arc::new(FakeSources);
        let catalogue = json!([
            {"type": "function", "function": {"name": "propose_model_from_text", "parameters": {}}, "baseFor": ["model"]},
            {"type": "function", "function": {"name": "apply_model_proposal", "parameters": {"properties": {"repositoryId": {}}}}, "baseFor": ["model"]},
            {"type": "function", "function": {"name": "review_process_model", "parameters": {"properties": {"repositoryId": {}}}}, "baseFor": ["model"]},
            {"type": "function", "function": {"name": "get_model_properties", "parameters": {"properties": {"repositoryId": {}}}}, "baseFor": []},
        ]);
        let j = job(&store, &run, epoch, RunMode::Continue);
        drive(Drive {
            provider: &provider,
            backend: &backend,
            store: &store,
            sources: &sources,
            data: std::path::Path::new(""),
            job: &j,
            modelm8_tools: &catalogue,
            method: Default::default(),
            call_timeout: Duration::from_secs(2),
            inference_policy: Default::default(),
        })
        .await;
        let calls = backend.0.lock().unwrap().clone();
        assert!(
            calls.iter().any(|c| c == "review_process_model"),
            "{calls:?}"
        );
        // The block is refused while a review is missing, which costs one more round.
        assert_eq!(provider.requests.lock().unwrap().len(), 4);
        for name in [
            "propose_model_from_text",
            "apply_model_proposal",
            "review_process_model",
        ] {
            assert_eq!(calls.iter().filter(|c| *c == name).count(), 1, "{name}");
        }
        let heard = provider.seen.lock().unwrap().join("\n");
        assert!(
            heard.contains("passedNamingHintsByObjectType")
                && heard.contains("Skip ims_record_model")
                && heard.contains("\"warningCount\":2")
                && heard.contains("\"review\":")
                && heard.contains("\"usedBy\":1")
                && !heard.contains("allmänt råd"),
            "{heard}"
        );
        assert_eq!(
            store.active_tools(&run, "pilot").unwrap(),
            ["get_model_properties"],
            "the tools for the findings are loaded"
        );
        let events = store.events_after(&run, 0, 500).unwrap().events;
        for kind in ["model.reviewed", "model.recorded"] {
            assert!(events.iter().any(|e| e.kind == kind), "{kind}");
        }
    }

    struct EnglishRole(std::sync::Mutex<Vec<(String, Value)>>);
    impl Backend for EnglishRole {
        async fn call(&self, tool: &str, args: Value) -> Result<Value, super::BackendError> {
            self.0.lock().unwrap().push((tool.to_owned(), args.clone()));
            Ok(match tool {
                "propose_model_from_text" => json!({"proposalId":"p", "modelType":"process",
                    "title":"Genomföra försäljning", "steps":[], "namingChecks":[],
                    "activities":[{"title":"Kvalificera affär","performers":["Account Manager"]}]}),
                "check_titles" => {
                    let issues: Vec<Value> = args["titles"].as_array().unwrap().iter()
                        .filter(|t| t["title"] == "Account Manager")
                        .map(|t| json!({"title": t["title"], "objectType": t["objectType"],
                            "rule": "title-language", "hint": "Looks en (manager), the model is sv."}))
                        .collect();
                    json!({"ok": issues.is_empty(), "issues": issues})
                }
                "list_languages" => {
                    json!({"data":[{"uuid":"sv","name":"Svenska","defaultLanguage":true}]})
                }
                _ => json!({"data":[]}),
            })
        }
    }

    #[tokio::test]
    async fn a_name_refused_twice_is_let_through_and_noted() {
        let (store, run, epoch) = super::approved_pilot_in("released-names", &["sv_SE"]);
        let backend = EnglishRole(Default::default());
        let propose = || {
            vec![(
                "propose_model_from_text",
                json!({"text":"Kvalificera affär"}),
            )]
        };
        let provider = Provider::new(vec![
            propose(),
            propose(),
            propose(),
            vec![(
                "apply_model_proposal",
                json!({"repositoryId": REPO, "modelId": OTHER, "proposalId": "p"}),
            )],
            vec![("ims_block", json!({"reason": "slut"}))],
        ]);
        let sources: Arc<dyn Sources> = Arc::new(FakeSources);
        let catalogue = json!([
            {"type": "function", "function": {"name": "propose_model_from_text", "parameters": {}}, "baseFor": ["model"]},
            {"type": "function", "function": {"name": "apply_model_proposal", "parameters": {"properties": {"repositoryId": {}}}}, "baseFor": ["model"]},
        ]);
        let j = job(&store, &run, epoch, RunMode::Continue);
        drive(Drive {
            provider: &provider,
            backend: &backend,
            store: &store,
            sources: &sources,
            data: std::path::Path::new(""),
            job: &j,
            modelm8_tools: &catalogue,
            method: Default::default(),
            call_timeout: Duration::from_secs(2),
            inference_policy: Default::default(),
        })
        .await;
        let heard = provider.seen.lock().unwrap().join("\n");
        assert_eq!(
            heard.matches("this proposal is NOT applied").count(),
            2,
            "{heard}"
        );
        assert!(!heard.contains("has names that break"), "{heard}");
        let events = store.events_after(&run, 0, 500).unwrap().events;
        let count = |kind: &str| events.iter().filter(|e| e.kind == kind).count();
        assert_eq!(count("names.refused"), 2);
        // JAIne says where the run is without waiting for the model to.
        assert!(
            events
                .iter()
                .any(|e| e.kind == "step.progress" && e.message == "Bygger piloten"),
            "{:?}",
            events.iter().map(|e| &e.kind).collect::<Vec<_>>()
        );
        let accepted = events.iter().find(|e| e.kind == "names.accepted").unwrap();
        assert!(
            accepted.message.contains("Account Manager"),
            "{}",
            accepted.message
        );
    }

    #[tokio::test]
    async fn a_proposal_with_a_name_against_the_rules_is_not_applied() {
        let (store, run, epoch) = super::approved_pilot_in("proposal-names", &["sv_SE"]);
        let backend = EnglishRole(Default::default());
        let provider = Provider::new(vec![
            vec![(
                "propose_model_from_text",
                json!({"text":"Kvalificera affär"}),
            )],
            vec![(
                "apply_model_proposal",
                json!({"repositoryId": REPO, "modelId": OTHER, "proposalId": "p"}),
            )],
            vec![("ims_block", json!({"reason": "slut"}))],
        ]);
        let sources: Arc<dyn Sources> = Arc::new(FakeSources);
        let catalogue = json!([
            {"type": "function", "function": {"name": "propose_model_from_text", "parameters": {}}, "baseFor": ["model"]},
            {"type": "function", "function": {"name": "apply_model_proposal", "parameters": {"properties": {"repositoryId": {}}}}, "baseFor": ["model"]},
        ]);
        let j = job(&store, &run, epoch, RunMode::Continue);
        drive(Drive {
            provider: &provider,
            backend: &backend,
            store: &store,
            sources: &sources,
            data: std::path::Path::new(""),
            job: &j,
            modelm8_tools: &catalogue,
            method: Default::default(),
            call_timeout: Duration::from_secs(2),
            inference_policy: Default::default(),
        })
        .await;
        let calls = backend.0.lock().unwrap().clone();
        let proposed = calls
            .iter()
            .find(|(tool, _)| tool == "propose_model_from_text")
            .unwrap();
        assert_eq!(
            proposed.1["language"], "sv_SE",
            "the proposal is made in the default language"
        );
        assert!(
            calls.iter().any(|(tool, _)| tool == "check_titles"),
            "{calls:?}"
        );
        assert!(
            !calls.iter().any(|(tool, _)| tool == "apply_model_proposal"),
            "{calls:?}"
        );
        let heard = provider.seen.lock().unwrap().join("\n");
        assert!(
            heard.contains("this proposal is NOT applied") && heard.contains("Account Manager"),
            "{heard}"
        );
        assert!(
            heard.contains("the proposal p has names that break"),
            "{heard}"
        );
    }

    /// A document of two pages.
    struct PagedSources;
    impl Sources for PagedSources {
        fn context(&self, _: &std::path::Path, _: &str, _: &str) -> Result<AgentContext, String> {
            Ok(AgentContext {
                mission_text: "Bygg ledningssystemet.".into(),
                sources: ["it", "next"]
                    .into_iter()
                    .map(|id| super::inventory::SourceEntry {
                        source_id: id.into(),
                        name: format!("{id}.docx"),
                        chars: 16000,
                        status: "readable".into(),
                    })
                    .collect(),
                manifest_summary: "- a long manifest entry\n".repeat(160),
                tools: vec![
                    json!({"type": "function", "function": {"name": "ims_source_read", "parameters": {}}}),
                ],
            })
        }
        fn call(
            &self,
            _: &std::path::Path,
            _: &str,
            _: &str,
            _: &str,
            args: Map<String, Value>,
        ) -> Result<String, String> {
            let offset = args
                .get("offset")
                .and_then(Value::as_u64)
                .ok_or("missing offset")?;
            let next = (offset == 0).then_some(8000);
            Ok(json!({"sourceId":"it", "name":"IT-Practice.docx", "offset":offset, "text":"avsnitt", "nextOffset":next, "hasMore":next.is_some()}).to_string())
        }
        fn verify(&self, _: &std::path::Path, _: &str, _: &str) -> Result<(), String> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_source_is_inventoried_when_read_to_its_end_and_the_next_one_starts_fresh() {
        let store = store();
        let (view, _) = store
            .create_run("p", "inventory", "m1", "ims-plan-v3", &super::agent())
            .unwrap();
        let (run, epoch) = (view.run_id.clone(), store.claim(&view.run_id).unwrap());
        let inventory = || {
            (
                "ims_flow_inventory",
                json!({"sourceId": "it", "flows": [{"id": "inc", "name": "Hantera incident", "start": "Incident", "end": "Återställd drift", "steps": ["Registrera", "Lösa"]}]}),
            )
        };
        let provider = Provider::new(vec![
            vec![("ims_source_read", json!({"sourceId": "it"}))],
            vec![inventory()],
            // Missing offset continues at the first unread character.
            vec![("ims_source_read", json!({"sourceId": "it"})), inventory()],
            vec![inventory()],
            vec![inventory()],
            vec![(
                "ims_flow_inventory",
                json!({"sourceId": "it", "noFlows": "a template"}),
            )],
            vec![("ims_block", json!({"reason": "slut"}))],
        ]);
        let backend = NamingRepository(Default::default());
        let sources: Arc<dyn Sources> = Arc::new(PagedSources);
        let j = job(&store, &run, epoch, RunMode::Continue);
        drive(Drive {
            provider: &provider,
            backend: &backend,
            store: &store,
            sources: &sources,
            data: std::path::Path::new(""),
            job: &j,
            modelm8_tools: &json!([]),
            method: Default::default(),
            call_timeout: Duration::from_secs(2),
            inference_policy: Default::default(),
        })
        .await;
        let requests = provider.requests.lock().unwrap();
        assert!(
            requests[2]
                .join("\n")
                .contains("read the whole source first"),
            "half a source is not inventoried"
        );
        let content = |round: usize| {
            requests[round]
                .iter()
                .map(|message| {
                    serde_json::from_str::<Value>(message).unwrap()["content"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned()
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let initial = content(0);
        let expected =
            |id: &str| format!("Call ims_source_read {}", json!({"sourceId":id,"offset":0}));
        assert!(initial.contains(&expected("it")));
        assert!(!initial.contains("Get every one"));
        let guidance = json!({"sourceId":"it","offset":8000});
        assert!(content(1).contains(&guidance.to_string()));
        assert!(content(3).contains("The entire source has been read"));
        assert!(content(3).contains("Inspect the source text"));
        let fresh = content(4);
        assert!(fresh.contains(&expected("next")));
        assert!(
            fresh.contains("# Flow inventory")
                && fresh.contains("inc: Hantera incident (Incident -> Återställd drift, 2 steps)"),
            "{fresh}"
        );
        assert!(
            fresh.find("# Flow inventory") < fresh.find("# Run state"),
            "the inventory precedes what changes with each source: {fresh}"
        );
        assert_eq!(
            requests[4].len(),
            2,
            "the next document starts from a brief"
        );
        assert!(requests[5].len() > 2, "saved again: the context is kept");
        assert!(requests[5].join("\n").contains("already saved exactly so"));
        assert!(requests[6].len() > requests[5].len(), "also when changed");
        let saved = store.inventory(&run).unwrap();
        assert_eq!(saved[0].name, "IT-Practice.docx");
        assert_eq!(saved[0].no_flows, "a template", "the change is saved");
    }

    /// Keeps the arguments of each review and answers as modelM8 does: the declared names it
    /// found on the model, and lists that are only for JAIne.
    struct NamingRepository(std::sync::Mutex<Vec<Value>>);
    impl Backend for NamingRepository {
        async fn call(&self, tool: &str, args: Value) -> Result<Value, super::BackendError> {
            Ok(match tool {
                "review_process_model" => {
                    self.0.lock().unwrap().push(args.clone());
                    json!({"modelId":args["modelId"],"modelTitle":"M","summary":{"errorCount":0,"warningCount":0},"methodologyNotes":["allmänt råd"],
                        "translations":{"passed":true,"symbolIds":["77777777-7777-4777-8777-777777777777"],"forms":[{"title":"Alla titlar"}],"unchangedProperNames":args.get("unchangedTitles").cloned().unwrap_or(json!([]))}})
                }
                "list_languages" => {
                    json!({"data":[{"uuid":"sv","name":"Svenska","defaultLanguage":true}]})
                }
                _ => json!({"data":[]}),
            })
        }
    }

    #[tokio::test]
    async fn a_declared_name_goes_with_later_reviews_of_that_model_and_long_lists_are_left_out() {
        let (store, run, epoch) = super::approved_pilot("proper-names");
        let review = |model: &str, names: Value| {
            let mut args = json!({"repositoryId": REPO, "modelId": model});
            if !names.is_null() {
                args["unchangedTitles"] = names;
            }
            vec![("review_process_model", args)]
        };
        let provider = Provider::new(vec![
            review(
                "44444444-4444-4444-8444-444444444444",
                json!(["Cinode CRM"]),
            ),
            review("44444444-4444-4444-8444-444444444444", Value::Null),
            review("55555555-5555-4555-8555-555555555555", Value::Null),
            review("44444444-4444-4444-8444-444444444444", json!(["Fortnox"])),
            vec![("ims_block", json!({"reason": "slut"}))],
        ]);
        let backend = NamingRepository(Default::default());
        let sources: Arc<dyn Sources> = Arc::new(FakeSources);
        let catalogue = json!([{"type": "function", "function": {"name": "review_process_model", "parameters": {"properties": {"repositoryId": {}}}}, "baseFor": ["model"]}]);
        let j = job(&store, &run, epoch, RunMode::Continue);
        drive(Drive {
            provider: &provider,
            backend: &backend,
            store: &store,
            sources: &sources,
            data: std::path::Path::new(""),
            job: &j,
            modelm8_tools: &catalogue,
            method: Default::default(),
            call_timeout: Duration::from_secs(2),
            inference_policy: Default::default(),
        })
        .await;
        let sent: Vec<Value> = backend
            .0
            .lock()
            .unwrap()
            .iter()
            .map(|args| args["unchangedTitles"].clone())
            .collect();
        assert_eq!(
            sent,
            [
                json!(["Cinode CRM"]),
                json!(["Cinode CRM"]),
                Value::Null,
                json!(["Fortnox", "Cinode CRM"])
            ]
        );
        let heard = provider.seen.lock().unwrap().join("\n");
        assert!(heard.contains("unchangedProperNames"), "{heard}");
        for left_out in ["symbolIds", "Alla titlar", "allmänt råd"] {
            assert!(!heard.contains(left_out), "{left_out}: {heard}");
        }
    }

    #[tokio::test]
    async fn a_title_for_a_symbol_added_since_the_last_review_is_checked_against_a_new_one() {
        let (store, run, epoch) = super::approved_pilot("new-symbol");
        let model = "44444444-4444-4444-8444-444444444444";
        let backend = ReviewedRepository(Default::default());
        let smoke = store
            .begin_operation(
                &run,
                epoch,
                &super::store::OpIntent {
                    tool: "run_ims_document_smoke".into(),
                    class: ToolClass::Create,
                    repository_id: REPO.into(),
                    target: None,
                    args_digest: "d".into(),
                    summary: "smoke".into(),
                    args: json!({}),
                },
            )
            .unwrap();
        store
            .finish_operation(
                &run,
                &smoke,
                super::store::OpResult::Succeeded,
                json!({"smokePassed": true}),
            )
            .unwrap();
        let create = store
            .begin_operation(
                &run,
                epoch,
                &super::store::OpIntent {
                    tool: "create_process_model".into(),
                    class: ToolClass::Create,
                    repository_id: REPO.into(),
                    target: None,
                    args_digest: "d".into(),
                    summary: "create".into(),
                    args: json!({"title":"Pilot"}),
                },
            )
            .unwrap();
        store
            .finish_operation(
                &run,
                &create,
                super::store::OpResult::Succeeded,
                json!({"pilotModelId": model, "createdModelId": model}),
            )
            .unwrap();
        let provider = Provider::new(vec![
            vec![(
                "update_titles",
                json!({"repositoryId": REPO, "symbolId": "77777777-7777-4777-8777-777777777777", "title": "Sales"}),
            )],
            vec![("ims_block", json!({"reason": "slut"}))],
        ]);
        let sources: Arc<dyn Sources> = Arc::new(FakeSources);
        let catalogue = json!([
            {"type": "function", "function": {"name": "update_titles", "parameters": {"properties": {"repositoryId": {}}}}, "baseFor": ["model"]},
            {"type": "function", "function": {"name": "review_process_model", "parameters": {"properties": {"repositoryId": {}}}}, "baseFor": ["model"]},
        ]);
        let j = job(&store, &run, epoch, RunMode::Continue);
        drive(Drive {
            provider: &provider,
            backend: &backend,
            store: &store,
            sources: &sources,
            data: std::path::Path::new(""),
            job: &j,
            modelm8_tools: &catalogue,
            method: Default::default(),
            call_timeout: Duration::from_secs(2),
            inference_policy: Default::default(),
        })
        .await;
        let calls = backend.0.lock().unwrap().clone();
        let order: Vec<&str> = calls
            .iter()
            .map(String::as_str)
            .filter(|c| matches!(*c, "review_process_model" | "update_titles"))
            .collect();
        assert_eq!(order, ["review_process_model", "update_titles"]);
        let missing = store
            .decision_evidence(&run, "pilot_review")
            .unwrap_err()
            .to_string();
        assert!(
            missing.contains("repository_setup") && missing.contains("pilot_build"),
            "{missing}"
        );
        assert_eq!(
            store.decision_evidence(&run, "pilot_write").unwrap().len(),
            2
        );
    }

    #[tokio::test]
    async fn each_phase_asks_for_its_own_reasoning_level() {
        let store = store();
        let backend = Mock::new(Mode::Ok);
        let choice = AgentChoice {
            reasoning_effort: Some("low".into()),
            reasoning_by_phase: [("design".to_owned(), "high".to_owned())].into(),
            ..agent()
        };
        assert_eq!(
            (choice.effort_for("design"), choice.effort_for("build")),
            (Some("high"), Some("low"))
        );
        let (run, _) = store
            .create_run(PROJECT, "phase-effort", "m1", "i1", &choice)
            .unwrap();
        let epoch = store.claim(&run.run_id).unwrap();
        let provider = Provider::new(vec![vec![(
            "ims_request_decision",
            json!({"title":"Granska", "summary":"x", "purpose":"preparation_review"}),
        )]]);
        run_drive(
            &store,
            &backend,
            &provider,
            &job(&store, &run.run_id, epoch, RunMode::Fresh),
        )
        .await;
        assert_eq!(
            provider.efforts.lock().unwrap().as_slice(),
            [Some("high".to_owned())]
        );
        let events = store.events_after(&run.run_id, 0, 100).unwrap().events;
        assert!(events.iter().any(|e| e.kind == "reasoning.changed"
            && e.data["role"] == "design"
            && e.data["level"] == "high"));
    }

    #[tokio::test]
    async fn redundant_activations_keep_the_prefix_and_only_restart_if_redirection_fails() {
        for stuck in [false, true] {
            let store = store();
            let backend = Mock::new(Mode::Ok);
            let choice = AgentChoice {
                reasoning_effort: Some("high".into()),
                reasoning_by_phase: [("design".into(), "minimal".into())].into(),
                ..agent()
            };
            let (run, _) = store
                .create_run(PROJECT, "loop", "m1", "i1", &choice)
                .unwrap();
            let epoch = store.claim(&run.run_id).unwrap();
            let activate = || {
                (
                    "ims_activate_tools",
                    json!({"names":["propose_model_from_text"]}),
                )
            };
            let read = || ("ims_source_read", json!({"sourceId":"it"}));
            let mut script = vec![vec![activate()], vec![read()]];
            for _ in 0..3 {
                script.push(vec![
                    activate(),
                    ("ims_report_step", json!({"step":"Test"})),
                ]);
            }
            if stuck {
                for _ in 0..7 {
                    script.push(vec![activate()]);
                }
            } else {
                // The preserved first page requires an explicit continuation offset.
                script.push(vec![read()]);
                script.push(vec![(
                    "ims_source_read",
                    json!({"sourceId":"it","offset":8000}),
                )]);
                script.push(vec![("ims_block", json!({"reason":"slut"}))]);
            }
            let provider = Provider::new(script);
            let sources: Arc<dyn Sources> = Arc::new(PagedSources);
            let catalogue = json!([{"type":"function","function":{"name":"find_models","parameters":{}},"baseFor":["explore"]},{"type":"function","function":{"name":"propose_model_from_text","parameters":{}}}]);
            drive(Drive {
                store: &store,
                provider: &provider,
                backend: &backend,
                job: &job(&store, &run.run_id, epoch, RunMode::Fresh),
                data: std::path::Path::new(""),
                sources: &sources,
                method: Default::default(),
                modelm8_tools: &catalogue,
                call_timeout: Duration::from_secs(2),
                inference_policy: Default::default(),
            })
            .await;
            let requests = provider.requests.lock().unwrap();
            assert!(
                requests[5]
                    .join("\n")
                    .contains("Already available: propose_model_from_text")
            );
            assert!(requests[5].starts_with(&requests[4]));
            let page = requests[2].last().unwrap();
            assert!(page.contains("avsnitt"));
            assert!(requests[5].contains(page));
            let schemas = provider.schemas.lock().unwrap();
            assert!(schemas[1..].iter().all(|tools| tools == &schemas[1]));
            assert_eq!(requests.len(), if stuck { 12 } else { 8 });
            if stuck {
                assert_eq!(requests[6].len(), 2);
                assert!(!requests[6].contains(page));
            } else {
                assert!(requests[6].join("\n").contains("missing offset"));
                assert!(store.source_progress(&run.run_id, "it").unwrap().complete);
            }
            assert_eq!(
                *provider.efforts.lock().unwrap(),
                vec![
                    Some("minimal".into()),
                    Some("low".into()),
                    Some("minimal".into())
                ]
            );
            let current = store.view(&run.run_id).unwrap().unwrap();
            assert_eq!(current.agent.effort_for("design"), Some("minimal"));
            assert_eq!(current.state, RunState::Blocked);
            let events = store.events_after(&run.run_id, 0, 500).unwrap().events;
            assert_eq!(
                events.iter().filter(|e| e.kind == "tools.redirect").count(),
                1
            );
            assert_eq!(
                events.iter().filter(|e| e.kind == "tools.recovery").count(),
                usize::from(stuck)
            );
            let briefs: Vec<_> = events
                .iter()
                .filter(|e| {
                    e.kind == "provider.finished" && e.data["context"]["briefParts"].is_array()
                })
                .collect();
            assert_eq!(briefs.len(), 1 + usize::from(stuck));
            if stuck {
                assert!(
                    briefs[1].seq
                        > events
                            .iter()
                            .find(|e| e.kind == "tools.recovery")
                            .unwrap()
                            .seq
                );
                assert!(
                    events
                        .iter()
                        .any(|e| e.message.contains("slå på verktyg som redan är på"))
                );
            }
        }
    }

    #[tokio::test]
    async fn a_model_that_only_reports_steps_is_told_to_call_the_tool() {
        let store = store();
        let backend = Mock::new(Mode::Ok);
        let (run, _) = store
            .create_run(PROJECT, "idle", "m1", "i1", &agent())
            .unwrap();
        let epoch = store.claim(&run.run_id).unwrap();
        let mut rounds: Vec<Vec<(&str, Value)>> = (0..7)
            .map(|i| vec![("ims_report_step", json!({"step": format!("Test {i}")}))])
            .collect();
        rounds.push(vec![(
            "ims_request_decision",
            json!({"title":"Granska", "summary":"x", "purpose":"preparation_review"}),
        )]);
        let provider = Provider::new(rounds);
        run_drive(
            &store,
            &backend,
            &provider,
            &job(&store, &run.run_id, epoch, RunMode::Fresh),
        )
        .await;
        let heard = provider
            .requests
            .lock()
            .unwrap()
            .iter()
            .flatten()
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            heard.contains("only loaded tools and reported steps"),
            "{heard}"
        );
    }

    #[tokio::test]
    async fn a_tool_call_the_server_could_not_read_is_given_back_to_the_model_a_few_times() {
        let store = store();
        let backend = Mock::new(Mode::Ok);
        let (run, _) = store
            .create_run(PROJECT, "malformed", "m1", "i1", &agent())
            .unwrap();
        let epoch = store.claim(&run.run_id).unwrap();
        let bad = || {
            vec![(
                "__malformed__",
                json!("tool call parsing failed: invalid character ']'"),
            )]
        };
        let provider = Provider::new(vec![
            bad(),
            bad(),
            vec![(
                "ims_request_decision",
                json!({"title":"Granska", "summary":"x", "purpose":"preparation_review"}),
            )],
        ]);
        run_drive(
            &store,
            &backend,
            &provider,
            &job(&store, &run.run_id, epoch, RunMode::Fresh),
        )
        .await;
        let heard = provider
            .requests
            .lock()
            .unwrap()
            .iter()
            .flatten()
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            heard.contains("could not be read by the model server")
                && heard.contains("invalid character"),
            "{heard}"
        );
        assert_eq!(
            store.view(&run.run_id).unwrap().unwrap().state,
            RunState::WaitingForDecision,
            "the run went on to its decision"
        );

        // Four in a row is more than it is worth: the run stops with the reason.
        let second = super::store();
        let (run, _) = second
            .create_run(PROJECT, "malformed-4", "m1", "i1", &agent())
            .unwrap();
        let epoch = second.claim(&run.run_id).unwrap();
        let provider = Provider::new(vec![bad(), bad(), bad(), bad()]);
        run_drive(
            &second,
            &backend,
            &provider,
            &job(&second, &run.run_id, epoch, RunMode::Fresh),
        )
        .await;
        assert_eq!(
            second.view(&run.run_id).unwrap().unwrap().state,
            RunState::Blocked
        );
    }

    #[test]
    fn reasoning_levels_can_be_changed_while_the_run_goes_on() {
        let store = store();
        let (run, _) = store
            .create_run(PROJECT, "set-effort", "m1", "i1", &agent())
            .unwrap();
        store
            .set_reasoning(
                &run.run_id,
                Some("medium".into()),
                [("build".to_owned(), "low".to_owned())].into(),
                None,
            )
            .unwrap();
        let view = store.view(&run.run_id).unwrap().unwrap();
        assert_eq!(
            (
                view.agent.effort_for("build"),
                view.agent.effort_for("pilot")
            ),
            (Some("low"), Some("medium"))
        );
        assert_eq!(
            super::super::context::reasoning_role(&store, &view),
            "design"
        );
    }

    #[test]
    fn the_model_of_a_local_run_can_be_changed_but_not_the_provider() {
        let store = store();
        let (run, _) = store
            .create_run(PROJECT, "set-model", "m1", "i1", &agent())
            .unwrap();
        store
            .set_reasoning(&run.run_id, None, Default::default(), Some("bigger".into()))
            .unwrap();
        let view = store.view(&run.run_id).unwrap().unwrap();
        assert_eq!(
            (view.agent.provider.as_str(), view.agent.model.as_str()),
            ("ollama", "bigger")
        );
        assert!(
            store
                .set_reasoning(&run.run_id, None, Default::default(), Some("  ".into()))
                .is_err()
        );
        assert_eq!(
            store.view(&run.run_id).unwrap().unwrap().agent.model,
            "bigger"
        );
        let other = AgentChoice {
            provider: "codex".into(),
            ..agent()
        };
        let (remote, _) = store
            .create_run(PROJECT, "set-model-remote", "m2", "i2", &other)
            .unwrap();
        assert!(
            store
                .set_reasoning(&remote.run_id, None, Default::default(), Some("x".into()))
                .is_err()
        );
    }

    #[tokio::test]
    async fn the_register_cannot_be_changed_after_the_pilot_is_approved_not_even_as_a_new_version()
    {
        let (store, run, epoch) = super::approved_pilot("register-lock");
        let review = DecisionRequest {
            title: "Pilot".into(),
            summary: "Granska".into(),
            evidence: vec![],
            repository_id: None,
            classes: vec![],
            area: None,
            new_repository: None,
            languages: vec![],
            options: Vec::new(),
        };
        let decision = store
            .request_decision_with_identity(&run, epoch, &review, None, None)
            .unwrap();
        store.call_it_a_pilot_review(&decision.decision_id);
        let mut approve = cmd(
            "review",
            store.view(&run).unwrap().unwrap().revision,
            CommandKind::Approve,
        );
        approve.decision_id = Some(decision.decision_id);
        store.command(&run, &approve).unwrap();
        let epoch = store.current_epoch(&run).unwrap();
        let provider = Provider::new(vec![
            vec![(
                "ims_save_artifact",
                json!({"name":"register", "kind":"evidence", "content":"{}"}),
            )],
            vec![("ims_block", json!({"reason":"slut"}))],
        ]);
        run_drive(
            &store,
            &Mock::new(Mode::Ok),
            &provider,
            &job(&store, &run, epoch, RunMode::Fresh),
        )
        .await;
        assert_eq!(
            store.artifact_by_name(&run, "register").unwrap().unwrap().1,
            "underlag"
        );
    }

    #[tokio::test]
    async fn the_pilot_evidence_stays_as_approved() {
        let (store, run, epoch) = super::approved_pilot("pilot-lock");
        let pilot = store
            .save_artifact(
                &run,
                epoch,
                "pilot-build",
                "evidence",
                "som godkänd",
                &json!([]),
            )
            .unwrap();
        store
            .record_plan_evidence(&run, epoch, "pilot_build", &pilot.artifact_id)
            .unwrap();
        let review = DecisionRequest {
            title: "Pilot".into(),
            summary: "Granska".into(),
            evidence: vec![],
            repository_id: None,
            classes: vec![],
            area: None,
            new_repository: None,
            languages: vec![],
            options: Vec::new(),
        };
        let decision = store
            .request_decision_with_identity(&run, epoch, &review, None, None)
            .unwrap();
        store.call_it_a_pilot_review(&decision.decision_id);
        let mut approve = cmd(
            "review",
            store.view(&run).unwrap().unwrap().revision,
            CommandKind::Approve,
        );
        approve.decision_id = Some(decision.decision_id);
        store.command(&run, &approve).unwrap();
        let epoch = store.current_epoch(&run).unwrap();
        let other = store
            .save_artifact(&run, epoch, "other", "evidence", "annat", &json!([]))
            .unwrap();
        let provider = Provider::new(vec![
            vec![(
                "ims_save_artifact",
                json!({"name":"pilot-build", "kind":"evidence", "content":"ändrad"}),
            )],
            vec![(
                "ims_record_plan_item",
                json!({"itemId":"pilot_build", "artifactId": other.artifact_id}),
            )],
            vec![(
                "ims_record_plan_item",
                json!({"itemId":"pilot_build", "artifactId": pilot.artifact_id}),
            )],
            vec![("ims_block", json!({"reason":"slut"}))],
        ]);
        run_drive(
            &store,
            &Mock::new(Mode::Ok),
            &provider,
            &job(&store, &run, epoch, RunMode::Fresh),
        )
        .await;
        assert_eq!(
            store
                .artifact_by_name(&run, "pilot-build")
                .unwrap()
                .unwrap()
                .1,
            "som godkänd"
        );
        let item = store
            .view(&run)
            .unwrap()
            .unwrap()
            .plan_items
            .into_iter()
            .find(|i| i.id == "pilot_build")
            .unwrap();
        assert_eq!(item.status, "done");
        assert_eq!(
            item.artifact_id.as_deref(),
            Some(pilot.artifact_id.as_str())
        );
    }

    #[tokio::test]
    async fn the_build_corrects_the_register_it_was_approved_with() {
        let (store, run, epoch) = super::build_items("register-draft");
        let register = json!({"processes": [
            {"id":"a","name":"Alpha","level":"L1","kind":"flow","sourceIds":["s1"],
             "handovers":[{"from":"b","to":"c","object":"Avtalad pris och startdatum"}]},
            {"id":"b","name":"Beta","level":"L2","kind":"detail","parent":"a","sourceIds":["s1"]},
            {"id":"c","name":"Gamma","level":"L2","kind":"detail","parent":"a","sourceIds":["s1"]},
        ]});
        let artifact = store
            .save_artifact(
                &run,
                epoch,
                "register",
                "analysis",
                &register.to_string(),
                &json!([]),
            )
            .unwrap();
        store
            .record_plan_evidence(&run, epoch, "register", &artifact.artifact_id)
            .unwrap();
        let provider = Provider::new(vec![
            vec![(
                "ims_record_plan_item",
                json!({"itemId":"register", "artifactId": artifact.artifact_id,
                    "changes":[{"id":"c","remove":true},
                               {"id":"b","output":"Avtalat pris och startdatum"}]}),
            )],
            // The register is no reason to stop and ask.
            vec![(
                "ims_request_decision",
                json!({"title":"Registret", "summary":"Får registret ändras?"}),
            )],
            vec![("ims_block", json!({"reason":"slut"}))],
        ]);
        run_drive(
            &store,
            &Mock::new(Mode::Ok),
            &provider,
            &job(&store, &run, epoch, RunMode::Fresh),
        )
        .await;
        let view = store.view(&run).unwrap().unwrap();
        assert!(view.pending_decision.is_none());
        let held = super::super::context::register_value(&store, &view).unwrap();
        assert_eq!(held["processes"].as_array().unwrap().len(), 2);
        assert_eq!(
            held["processes"][1]["output"],
            "Avtalat pris och startdatum"
        );
        let items = store.work_items(&run).unwrap();
        assert!(items.iter().all(|item| item.id != "c"));
        let adjustments = store.register_adjustments(&run);
        assert_eq!(adjustments.len(), 1);
        assert_eq!(
            adjustments[0]["note"],
            "”Gamma” togs bort; ”Beta”: utdata rättade."
        );
        // The approved register itself is left as it was.
        let (_, content, _) = store
            .artifact(&run, &artifact.artifact_id)
            .unwrap()
            .unwrap();
        assert_eq!(content, register.to_string());
    }

    #[tokio::test]
    async fn a_run_moves_to_the_model_picked_while_it_goes_on() {
        let store = store();
        let backend = Mock::new(Mode::Ok);
        let (run, epoch) = running(&store, REPO);
        let provider = Provider::new(vec![
            vec![("ims_source_list", json!({}))],
            vec![(
                "ims_request_decision",
                json!({"title":"Granska", "summary":"x", "purpose":"preparation_review"}),
            )],
        ]);
        let (changing, id) = (store.clone(), run.clone());
        *provider.during_first.lock().unwrap() = Some(Box::new(move || {
            changing
                .set_reasoning(&id, None, Default::default(), Some("bigger".into()))
                .unwrap();
        }));
        run_drive(
            &store,
            &backend,
            &provider,
            &job(&store, &run, epoch, RunMode::Fresh),
        )
        .await;
        assert_eq!(
            provider.models.lock().unwrap().as_slice(),
            ["bigger".to_owned()]
        );
    }

    #[tokio::test]
    async fn text_after_a_json_artifact_is_saved_and_pointed_out() {
        let store = store();
        let backend = Mock::new(Mode::Ok);
        let (run, epoch) = running(&store, REPO);
        let content = "{\"processes\": []}\n\n## Nivå två\n- {\"id\": \"a\"}";
        let provider = Provider::new(vec![
            vec![(
                "ims_save_artifact",
                json!({"name":"process-register", "kind":"evidence", "content": content}),
            )],
            vec![("ims_complete", json!({"summary": "Klart"}))],
        ]);
        run_drive(
            &store,
            &backend,
            &provider,
            &job(&store, &run, epoch, RunMode::Continue),
        )
        .await;
        assert_eq!(
            store
                .artifact_by_name(&run, "process-register")
                .unwrap()
                .unwrap()
                .1,
            content
        );
        let heard = provider.seen.lock().unwrap().join("\n");
        assert!(
            heard.contains("not valid JSON: trailing characters at line 3 column 1"),
            "{heard}"
        );
        assert!(heard.contains("## Nivå två"), "{heard}");
    }

    #[tokio::test]
    async fn a_review_decision_asks_for_no_permission_and_a_missing_artifact_names_the_saved_ones()
    {
        let store = store();
        let backend = Mock::new(Mode::Ok);
        let (run, _) = store
            .create_run(PROJECT, "review-classes", "m1", "i1", &agent())
            .unwrap();
        let epoch = store.claim(&run.run_id).unwrap();
        let provider = Provider::new(vec![
            vec![
                (
                    "ims_save_artifact",
                    json!({"name":"pilot_scope", "kind":"evidence", "content":"x"}),
                ),
                ("ims_read_artifact", json!({"name":"pilot-scope"})),
            ],
            vec![(
                "ims_request_decision",
                json!({"title":"Granska", "summary":"x", "purpose":"pilot_review", "classes":["create","modify"]}),
            )],
        ]);
        assert_eq!(
            run_drive(
                &store,
                &backend,
                &provider,
                &job(&store, &run.run_id, epoch, RunMode::Fresh)
            )
            .await,
            End::Settled
        );
        let heard = provider.seen.lock().unwrap().join("\n");
        assert!(
            heard.contains("no such artifact; saved: pilot_scope"),
            "{heard}"
        );
        let view = store.view(&run.run_id).unwrap().unwrap();
        assert!(view.pending_decision.unwrap().classes.is_empty());
    }

    #[tokio::test]
    async fn a_placeholder_sent_back_is_refused_and_the_reason_is_kept() {
        let store = store();
        let backend = Mock::new(Mode::Ok);
        let (run, epoch) = running(&store, REPO);
        let line = "[Left out to fit the context: argument of ims_save_artifact. Read it with ims_read_result id=x; do not send this text.]";
        let provider = Provider::new(vec![
            vec![
                (
                    "ims_save_artifact",
                    json!({"name":"preparation", "kind":"notes", "content": line}),
                ),
                (
                    "create_process_model",
                    json!({"repositoryId": REPO, "title": line}),
                ),
                ("ims_read_artifact", json!({"name":"saknas"})),
            ],
            vec![("ims_complete", json!({"summary": "Klart"}))],
        ]);
        run_drive(
            &store,
            &backend,
            &provider,
            &job(&store, &run, epoch, RunMode::Continue),
        )
        .await;
        assert!(
            store
                .artifact_by_name(&run, "preparation")
                .unwrap()
                .is_none()
        );
        assert_eq!(backend.count(), 0, "nothing reached modelM8");
        let errors: Vec<String> = store
            .events_after(&run, 0, 500)
            .unwrap()
            .events
            .into_iter()
            .filter(|e| e.kind == "tool.completed" && e.data["ok"] == false)
            .filter_map(|e| e.data["error"].as_str().map(str::to_owned))
            .collect();
        assert_eq!(errors.len(), 3, "{errors:?}");
        assert!(
            errors[0].contains("Write the content itself")
                && errors[2].starts_with("no such artifact")
        );
    }

    #[tokio::test]
    async fn read_summary_is_bounded_stable_and_the_complete_list_is_paged() {
        let store = store();
        let (run, epoch) = running(&store, REPO);
        let view = store.view(&run).unwrap().unwrap();
        let mut history = vec![Message::new("system", "s"), Message::new("user", "brief")];
        for i in 0..253 {
            let name = format!("Källa \"{i}\" med lång titel om kvalitet.pdf");
            store
                .note_source_read(&run, &format!("source-{i}"), &name)
                .unwrap();
        }
        context::refresh_read_summary(&mut history, &store, &view);
        let summary = history[2].content.clone();
        assert!(serde_json::to_vec(&history[2]).unwrap().len() <= 2048);
        assert!(summary.contains("253 sources read"));
        assert!(summary.contains("source-252") && !summary.contains("source-0)"));
        assert!(summary.contains("ims_read_result id=sources-read"));
        history.push(Message::new("user", "later update"));
        context::refresh_read_summary(&mut history, &store, &view);
        assert_eq!(history.len(), 4);
        assert_eq!(history[2].content, summary);
        assert_eq!(history[3].content, "later update");

        let mut from_brief = vec![
            history[0].clone(),
            Message::new("user", brief_of(&store, &run)),
        ];
        assert!(from_brief[1].content.contains(summary.trim_end()));
        context::refresh_read_summary(&mut from_brief, &store, &view);
        assert_eq!(from_brief.len(), 2);

        let provider = Provider::new(vec![
            vec![("ims_read_result", json!({"id":"sources-read"}))],
            vec![(
                "ims_read_result",
                json!({"id":"sources-read","offset":10000}),
            )],
            vec![("ims_complete", json!({"summary":"Klart"}))],
        ]);
        run_drive(
            &store,
            &Mock::new(Mode::Ok),
            &provider,
            &job(&store, &run, epoch, RunMode::Continue),
        )
        .await;
        let seen = provider.seen.lock().unwrap();
        let pages: Vec<Value> = seen
            .iter()
            .map(|text| serde_json::from_str(text).unwrap())
            .collect();
        assert_eq!(pages[0]["nextOffset"], 10000);
        assert!(pages[1]["nextOffset"].is_null());
        let text = format!(
            "{}{}",
            pages[0]["content"].as_str().unwrap(),
            pages[1]["content"].as_str().unwrap()
        );
        assert_eq!(
            text,
            context::full_read_list(&store.sources_read(&run).unwrap())
        );
        assert_eq!(text.lines().count(), 253);
    }

    #[tokio::test]
    async fn before_a_mandate_write_tools_are_not_loaded_and_read_sources_are_remembered() {
        let store = store();
        let backend = Mock::new(Mode::Ok);
        let (run, _) = store
            .create_run(PROJECT, "prepare-tools", "m1", "i1", &agent())
            .unwrap();
        let epoch = store.claim(&run.run_id).unwrap();
        let catalogue = json!([
            {"type": "function", "function": {"name": "find_models", "parameters": {}}, "baseFor": ["explore"]},
            {"type": "function", "function": {"name": "describe_process", "parameters": {}}},
            {"type": "function", "function": {"name": "update_titles", "parameters": {}}},
        ]);
        let provider = Provider::new(vec![
            vec![
                (
                    "ims_activate_tools",
                    json!({"names": ["describe_process", "update_titles"]}),
                ),
                ("update_titles", json!({})),
            ],
            vec![(
                "ims_request_decision",
                json!({"title": "Stäm av", "summary": "x"}),
            )],
        ]);
        let sources: Arc<dyn Sources> = Arc::new(FakeSources);
        let j = job(&store, &run.run_id, epoch, RunMode::Fresh);
        drive(Drive {
            provider: &provider,
            backend: &backend,
            store: &store,
            sources: &sources,
            data: std::path::Path::new(""),
            job: &j,
            modelm8_tools: &catalogue,
            method: Default::default(),
            call_timeout: Duration::from_secs(2),
            inference_policy: Default::default(),
        })
        .await;
        assert!(provider.seen.lock().unwrap()[0].contains("needsWriteMandate"));
        assert_eq!(
            store.active_tools(&run.run_id, "prepare").unwrap(),
            vec!["describe_process".to_owned()]
        );
        assert!(
            store.active_tools(&run.run_id, "pilot").unwrap().is_empty(),
            "another phase starts from its own basics"
        );

        let (run, epoch) = running(&store, OTHER);
        let provider = Provider::new(vec![
            vec![("ims_source_read", json!({"sourceId": "s1", "offset": 0}))],
            vec![("ims_complete", json!({"summary": "Klart"}))],
        ]);
        // FakeSources lists only ims_source_list as a source tool.
        let sources: Arc<dyn Sources> = Arc::new(ReadingSources);
        let j = job(&store, &run, epoch, RunMode::Continue);
        drive(Drive {
            provider: &provider,
            backend: &backend,
            store: &store,
            sources: &sources,
            data: std::path::Path::new(""),
            job: &j,
            modelm8_tools: &json!([]),
            method: Default::default(),
            call_timeout: Duration::from_secs(2),
            inference_policy: Default::default(),
        })
        .await;
        assert_eq!(
            store.sources_read(&run).unwrap(),
            vec![("s1".to_owned(), "Direktiv.pdf".to_owned())]
        );
        assert!(brief_of(&store, &run).contains("\"Direktiv.pdf\" (sourceId s1)"));
    }

    struct ReadingSources;
    impl Sources for ReadingSources {
        fn context(&self, _: &std::path::Path, _: &str, _: &str) -> Result<AgentContext, String> {
            Ok(AgentContext {
                mission_text: "Läs.".into(),
                sources: vec![],
                manifest_summary: "1 källa".into(),
                tools: vec![
                    json!({"type": "function", "function": {"name": "ims_source_read", "parameters": {}}}),
                ],
            })
        }
        fn call(
            &self,
            data: &std::path::Path,
            project: &str,
            manifest: &str,
            tool: &str,
            args: Map<String, Value>,
        ) -> Result<String, String> {
            FakeSources.call(data, project, manifest, tool, args)
        }
        fn verify(&self, _: &std::path::Path, _: &str, _: &str) -> Result<(), String> {
            Ok(())
        }
    }

    static SEARCHES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    struct SearchingSources;
    impl Sources for SearchingSources {
        fn context(&self, _: &std::path::Path, _: &str, _: &str) -> Result<AgentContext, String> {
            Ok(AgentContext {
                mission_text: "Sök.".into(),
                sources: vec![],
                manifest_summary: "1 källa".into(),
                tools: vec![
                    json!({"type": "function", "function": {"name": "ims_source_search", "parameters": {}}}),
                ],
            })
        }
        fn call(
            &self,
            _: &std::path::Path,
            _: &str,
            _: &str,
            _: &str,
            _: Map<String, Value>,
        ) -> Result<String, String> {
            SEARCHES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(json!({"matches": [], "more": false}).to_string())
        }
        fn verify(&self, _: &std::path::Path, _: &str, _: &str) -> Result<(), String> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_search_that_found_nothing_is_not_made_twice_and_the_need_outlives_the_conversation()
    {
        let store = store();
        let backend = Mock::new(Mode::Ok);
        let (run, epoch) = running(&store, OTHER);
        let provider = Provider::new(vec![
            vec![(
                "ims_source_search",
                json!({"query": "TechSeed Qualification Template"}),
            )],
            vec![(
                "ims_source_search",
                json!({"query": "  techseed   qualification template "}),
            )],
            vec![(
                "ims_information_need",
                json!({"action": "register", "title": "TechSeed Qualification Template", "kind": "document_reference",
                "status": "not_found", "criticality": "non_blocking", "scopes": ["run_sources"], "reason": "Named in Sales Practice, not among the sources"}),
            )],
            vec![(
                "ims_information_need",
                json!({"action": "reopen", "title": "TechSeed Qualification Template"}),
            )],
            vec![("ims_complete", json!({"summary": "Klart"}))],
        ]);
        let sources: Arc<dyn Sources> = Arc::new(SearchingSources);
        let j = job(&store, &run, epoch, RunMode::Continue);
        let before = SEARCHES.load(std::sync::atomic::Ordering::SeqCst);
        drive(Drive {
            provider: &provider,
            backend: &backend,
            store: &store,
            sources: &sources,
            data: std::path::Path::new(""),
            job: &j,
            modelm8_tools: &json!([]),
            method: Default::default(),
            call_timeout: Duration::from_secs(2),
            inference_policy: Default::default(),
        })
        .await;
        assert_eq!(
            SEARCHES.load(std::sync::atomic::Ordering::SeqCst) - before,
            1,
            "the repeat was answered without searching"
        );
        let needs = store.needs(&run).unwrap();
        assert_eq!(needs.len(), 1);
        assert_eq!(
            (
                needs[0]["status"].as_str(),
                needs[0]["criticality"].as_str()
            ),
            (Some("not_found"), Some("non_blocking")),
            "a reopen without a reason changed nothing"
        );
        let brief = brief_of(&store, &run);
        assert!(
            brief.contains("Known information needs")
                && brief.contains(
                    "TechSeed Qualification Template (document_reference): not_found, non-blocking"
                ),
            "{brief}"
        );
        let seen = provider.seen.lock().unwrap().join("\n");
        assert!(seen.contains("already_investigated"), "{seen}");
        assert!(seen.contains("reopen needs a reason"), "{seen}");
        // Another run does not inherit it.
        let (other, _) = store
            .create_run(PROJECT, "other-needs", "m1", "i1", &agent())
            .unwrap();
        assert!(store.needs(&other.run_id).unwrap().is_empty());
        // Reopening says what changed and makes the need open again.
        let reopened = store
            .put_need(
                &run,
                &crate::ims_run::store::NeedChange {
                    title: "techseed qualification template".into(),
                    reopen: true,
                    reason: Some("New material".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(
            (reopened["status"].as_str(), reopened["reason"].as_str()),
            (Some("investigating"), Some("New material"))
        );
        assert_eq!(
            store.needs(&run).unwrap().len(),
            1,
            "the title identifies the need"
        );
    }

    #[tokio::test]
    async fn a_new_repository_request_drops_what_it_cannot_ask() {
        let store = store();
        let backend = Mock::new(Mode::Ok);
        let (run, _) = store
            .create_run(PROJECT, "new-repo-extras", "m1", "i1", &agent())
            .unwrap();
        let epoch = store.claim(&run.run_id).unwrap();
        let provider = Provider::new(vec![vec![(
            "ims_request_decision",
            json!({
                "title": "Skapa repo", "summary": "x", "purpose": "pilot_write", "classes": ["create"], "area": "Pilot", "repositoryId": "nytt",
                "newRepository": {"name": "Nytt IMS", "primaryLocale": "sv_SE"}
            }),
        )]]);
        assert_eq!(
            run_drive(
                &store,
                &backend,
                &provider,
                &job(&store, &run.run_id, epoch, RunMode::Fresh)
            )
            .await,
            End::Settled
        );
        let decision = store
            .view(&run.run_id)
            .unwrap()
            .unwrap()
            .pending_decision
            .expect("the creation was asked");
        assert!(
            decision.classes.is_empty()
                && decision.repository_id.is_none()
                && decision.area.is_none()
        );
        assert!(
            serde_json::to_value(&decision)
                .unwrap()
                .get("purpose")
                .is_none_or(Value::is_null)
        );
    }

    #[tokio::test]
    async fn decided_languages_hold_at_every_later_step() {
        let store = store();
        // The mock repository has Swedish, the default, and English.
        let backend = Mock::new(Mode::Ok);
        let (run, _) = store
            .create_run(PROJECT, "languages", "m1", "i1", &agent())
            .unwrap();
        let run = run.run_id;
        let epoch = store.claim(&run).unwrap();
        let ask = |languages: Value| {
            (
                "ims_request_decision",
                json!({"title":"Skriv", "summary":"x", "repositoryId": REPO, "classes":["create"], "languages": languages}),
            )
        };
        let provider = Provider::new(vec![
            vec![ask(json!(["sv_SE", "en_US", "de_DE"]))],
            vec![ask(json!(["sv_SE", "en_US"]))],
        ]);
        run_drive(
            &store,
            &backend,
            &provider,
            &job(&store, &run, epoch, RunMode::Fresh),
        )
        .await;
        assert!(
            provider
                .seen
                .lock()
                .unwrap()
                .join("\n")
                .contains("saknar språken de_DE")
        );
        assert!(
            store.decided_languages(&run).unwrap().is_empty(),
            "nothing is binding before the approval"
        );
        let waiting = store.view(&run).unwrap().unwrap();
        let mut approve = cmd("go", waiting.revision, CommandKind::Approve);
        approve.decision_id = Some(waiting.pending_decision.unwrap().decision_id);
        store.command(&run, &approve).unwrap();
        assert_eq!(
            store.decided_languages(&run).unwrap(),
            vec!["sv_SE", "en_US"]
        );
        assert!(
            brief_of(&store, &run)
                .contains("binding for the whole run (the first is the default): sv_SE, en_US")
        );

        // A later decision cannot say anything else.
        let epoch = store.current_epoch(&run).unwrap();
        let provider = Provider::new(vec![
            vec![ask(json!(["sv_SE"]))],
            vec![("ims_block", json!({"reason": "x"}))],
        ]);
        run_drive(
            &store,
            &backend,
            &provider,
            &job(&store, &run, epoch, RunMode::Continue),
        )
        .await;
        assert!(
            provider
                .seen
                .lock()
                .unwrap()
                .join("\n")
                .contains("decided and cannot change")
        );
    }

    #[tokio::test]
    async fn a_repository_that_lacks_a_decided_language_stops_writes_and_the_run() {
        let store = store();
        let backend = Mock::new(Mode::Ok);
        let (run, _) = store
            .create_run(PROJECT, "missing-language", "m1", "i1", &agent())
            .unwrap();
        let run = run.run_id;
        let epoch = store.claim(&run).unwrap();
        // Approved with a language the repository does not have, as when it is removed afterwards.
        let request = DecisionRequest {
            title: "Skriv".into(),
            summary: "x".into(),
            evidence: vec![],
            repository_id: Some(REPO.into()),
            classes: vec![ToolClass::Create],
            area: None,
            new_repository: None,
            languages: vec!["sv_SE".into(), "de_DE".into()],
            options: Vec::new(),
        };
        store
            .request_decision_with_identity(&run, epoch, &request, None, None)
            .unwrap();
        let waiting = store.view(&run).unwrap().unwrap();
        let mut approve = cmd("go", waiting.revision, CommandKind::Approve);
        approve.decision_id = Some(waiting.pending_decision.unwrap().decision_id);
        store.command(&run, &approve).unwrap();
        let epoch = store.current_epoch(&run).unwrap();
        let outcome = handle(&store, &backend, &run, epoch)
            .execute(
                "create_process_model",
                args(json!({"repositoryId": REPO})),
                true,
            )
            .await;
        assert!(
            matches!(&outcome, Outcome::Refused { reason } if reason.contains("de_DE")),
            "{outcome:?}"
        );
        let provider = Provider::new(vec![vec![("ims_complete", json!({"summary": "Klart"}))]]);
        run_drive(
            &store,
            &backend,
            &provider,
            &job(&store, &run, epoch, RunMode::Continue),
        )
        .await;
        assert_eq!(store.view(&run).unwrap().unwrap().state, RunState::Blocked);
        assert!(
            provider.requests.lock().unwrap().is_empty(),
            "the agent is not even asked"
        );
        assert_eq!(backend.count(), 0, "nothing was written");
    }

    #[tokio::test]
    async fn a_pilot_mandate_always_covers_creating_and_changing() {
        let store = store();
        let backend = Mock::new(Mode::Ok);
        let (run, _) = store
            .create_run(PROJECT, "pilot-classes", "m1", "ims-plan-v3", &agent())
            .unwrap();
        let run = run.run_id;
        let epoch = store.claim(&run).unwrap();
        let mut ids = Vec::new();
        for item in [
            "sources",
            "register",
            "preparation",
            "design",
            "pilot_scope",
        ] {
            let content = if item == "pilot_scope" {
                r#"{"pilotTitle":"Pilot"}"#
            } else {
                "underlag"
            };
            let artifact = store
                .save_artifact(&run, epoch, item, "analysis", content, &json!([]))
                .unwrap();
            store
                .record_plan_evidence(&run, epoch, item, &artifact.artifact_id)
                .unwrap();
            ids.push(artifact.artifact_id);
        }
        let review = DecisionRequest {
            title: "Underlag".into(),
            summary: "Granska".into(),
            evidence: ids.clone(),
            repository_id: None,
            classes: vec![],
            area: None,
            new_repository: None,
            languages: vec!["sv_SE".into(), "en_GB".into()],
            options: Vec::new(),
        };
        store
            .request_decision_with_identity(&run, epoch, &review, None, Some("preparation_review"))
            .unwrap();
        let waiting = store.view(&run).unwrap().unwrap();
        let mut approve = cmd("prep", waiting.revision, CommandKind::Approve);
        approve.decision_id = Some(waiting.pending_decision.unwrap().decision_id);
        store.command(&run, &approve).unwrap();
        let epoch = store.current_epoch(&run).unwrap();
        let provider = Provider::new(vec![vec![(
            "ims_request_decision",
            json!({"title":"Pilot", "summary":"x", "purpose":"pilot_write", "repositoryId": REPO, "classes":["create"], "evidence": ids[3..5]}),
        )]]);
        run_drive(
            &store,
            &backend,
            &provider,
            &job(&store, &run, epoch, RunMode::Continue),
        )
        .await;
        let view = store.view(&run).unwrap().unwrap();
        assert_eq!(
            view.pending_decision
                .expect("the mandate was asked")
                .classes,
            vec![ToolClass::Create, ToolClass::Modify]
        );
    }

    #[tokio::test]
    async fn decision_rejects_unknown_or_missing_repository_and_uses_server_identity() {
        let store = store();
        let backend = Mock::new(Mode::Ok);
        let (run, _) = store
            .create_run(PROJECT, "repo-check", "m1", "i1", &agent())
            .unwrap();
        let epoch = store.claim(&run.run_id).unwrap();
        let provider = Provider::new(vec![
            vec![
                (
                    "ims_request_decision",
                    json!({"title":"Skriv", "summary":"x", "classes":["create"]}),
                ),
                (
                    "ims_request_decision",
                    json!({"title":"Skriv", "summary":"x", "repositoryId":"44444444-4444-4444-8444-444444444444", "classes":["create"]}),
                ),
            ],
            vec![(
                "ims_request_decision",
                json!({"title":"Skriv", "summary":"Agenten påstår annat", "repositoryId": REPO, "repositoryName":"Fel namn", "classes":["create"]}),
            )],
        ]);
        assert_eq!(
            run_drive(
                &store,
                &backend,
                &provider,
                &job(&store, &run.run_id, epoch, RunMode::Fresh)
            )
            .await,
            End::Settled
        );
        let heard = provider.seen.lock().unwrap().join("\n");
        assert!(
            heard.contains("must propose a target repository"),
            "{heard}"
        );
        assert!(heard.contains("repository id not found"), "{heard}");
        let view = store.view(&run.run_id).unwrap().unwrap();
        let decision = view.pending_decision.unwrap();
        assert_eq!(decision.repository_name.as_deref(), Some("Serverrepo"));
        assert_eq!(decision.primary_locale.as_deref(), Some("sv_SE"));
        assert_eq!(decision.secondary_locale.as_deref(), Some("en_GB"));
        assert_eq!(
            (
                decision.is_empty,
                decision.models_empty,
                decision.model_count
            ),
            (None, Some(true), Some(0))
        );
        let json = serde_json::to_value(&decision).unwrap();
        assert_eq!(json["repositoryName"], "Serverrepo");
        assert_eq!(json["modelsEmpty"], true);
        assert_eq!(json["modelCount"], 0);
        assert!(
            json.get("isEmpty").is_none(),
            "documents have not been checked"
        );
        assert!(view.mandate.is_none());
        assert_eq!(store.reserved_by(REPO).unwrap(), None);
        assert!(matches!(
            handle(&store, &backend, &run.run_id, epoch)
                .execute(
                    "create_process_model",
                    args(json!({"repositoryId":REPO})),
                    true
                )
                .await,
            Outcome::Refused { .. }
        ));
    }

    #[tokio::test]
    async fn codex_planner_drives_ims_source_tool_and_receives_its_result() {
        let _guard = crate::codex::TEST_RUNTIME_LOCK.lock().await;
        let parent = crate::codex::mock_parent("codex-ims");
        let agent = crate::config::Config {
            port: 0,
            agent_token: "synthetic-agent-secret".into(),
            cors_origin: None,
            modelm8_url: String::new(),
            modelm8_command: None,
            modelm8_process: None,
            mcp_timeout_ms: 100,
            ollama_base_url: String::new(),
            ollama_model: String::new(),
            ollama_timeout_ms: 100,
            use_llm: true,
            max_tool_rounds: 1,
            source_grounded: true,
            copilot: None,
            logins: Default::default(),
        };
        let provider = crate::codex::test_planner(&parent, &agent);
        let store = store();
        let backend = Mock::new(Mode::Ok);
        let (run, _) = store
            .create_run(PROJECT, "codex", "m1", "i1", &super::agent())
            .unwrap();
        let epoch = store.claim(&run.run_id).unwrap();
        let job = job(&store, &run.run_id, epoch, RunMode::Fresh);
        let sources: Arc<dyn Sources> = Arc::new(FakeSources);
        let end = drive(Drive {
            provider: &provider,
            backend: &backend,
            store: &store,
            sources: &sources,
            data: std::path::Path::new(""),
            job: &job,
            modelm8_tools: &json!([]),
            method: Default::default(),
            call_timeout: Duration::from_secs(2),
            inference_policy: Default::default(),
        })
        .await;
        assert_eq!(end, End::Settled);
        let view = store.view(&run.run_id).unwrap().unwrap();
        assert_eq!(view.state, RunState::Blocked);
        let events = store.events_after(&run.run_id, 0, 100).unwrap().events;
        assert!(events.iter().any(|event| event.kind == "tool.completed"
            && event.data.to_string().contains("ims_source_list")));
        assert!(
            events
                .iter()
                .any(|event| event.message.contains("Källan lästes av JAIne"))
        );
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[tokio::test]
    async fn what_was_sent_stays_and_the_conversation_goes_on_after_an_approval() {
        let store = store();
        let backend = Mock::new(Mode::Ok);
        let (run, _) = store
            .create_run(PROJECT, "stable", "m1", "i1", &agent())
            .unwrap();
        let run = run.run_id;
        let epoch = store.claim(&run).unwrap();
        store.post_message(&run, "c1", "Börja med inköp.").unwrap();
        let provider = Provider::new(vec![
            vec![(
                "ims_save_artifact",
                json!({"name": "work-notes", "kind": "notes", "content": "första"}),
            )],
            vec![
                (
                    "ims_save_artifact",
                    json!({"name": "work-notes", "kind": "notes", "content": " andra", "append": true}),
                ),
                ("ims_report_step", json!({"step": "Utformar"})),
            ],
            vec![(
                "ims_request_decision",
                json!({"title": "Stäm av", "summary": "Underlaget är klart."}),
            )],
        ]);
        assert_eq!(
            run_drive(
                &store,
                &backend,
                &provider,
                &job(&store, &run, epoch, RunMode::Fresh)
            )
            .await,
            End::Settled
        );
        let requests = provider.requests.lock().unwrap().clone();
        for pair in requests.windows(2) {
            assert_eq!(
                pair[0][..],
                pair[1][..pair[0].len()],
                "an earlier message was rewritten"
            );
        }
        let said = requests
            .last()
            .unwrap()
            .iter()
            .filter(|m| m.contains("Börja med inköp."))
            .count();
        assert_eq!(said, 1, "a comment is sent once");
        assert_eq!(
            store
                .artifact_by_name(&run, "work-notes")
                .unwrap()
                .unwrap()
                .1,
            "första andra"
        );

        // An approval without writes keeps the phase, so the conversation continues.
        let waiting = store.view(&run).unwrap().unwrap();
        let mut approve = cmd("go", waiting.revision, CommandKind::Approve);
        approve.decision_id = Some(waiting.pending_decision.unwrap().decision_id);
        store.command(&run, &approve).unwrap();
        let epoch = store.current_epoch(&run).unwrap();
        let provider = Provider::new(vec![vec![("ims_complete", json!({"summary": "Klart"}))]]);
        assert_eq!(
            run_drive(
                &store,
                &backend,
                &provider,
                &job(&store, &run, epoch, RunMode::Continue)
            )
            .await,
            End::Settled
        );
        let next = provider.requests.lock().unwrap()[0].clone();
        let last = requests.last().unwrap();
        assert_eq!(next[..last.len()], last[..]);
        assert!(
            next.last().unwrap().contains("Run state update")
                && next.last().unwrap().contains("Stäm av")
        );
        let reasons: Vec<Value> = store
            .events_after(&run, 0, 500)
            .unwrap()
            .events
            .into_iter()
            .filter(|e| {
                e.kind == "provider.finished" && !e.data["context"]["workerContextReason"].is_null()
            })
            .map(|e| e.data["context"]["workerContextReason"].clone())
            .collect();
        assert_eq!(
            reasons,
            vec![json!("newRun"), json!("continuedConversation")]
        );
    }

    #[tokio::test]
    async fn a_marked_catalogue_loads_by_phase_and_a_guessed_write_is_not_sent() {
        let store = store();
        let backend = Mock::new(Mode::Ok);
        let (run, epoch) = running(&store, REPO);
        let catalogue = json!([
            {"type": "function", "function": {"name": "find_models", "parameters": {}}, "baseFor": ["explore", "model"]},
            {"type": "function", "function": {"name": "update_titles", "parameters": {"properties": {"repositoryId": {}}}}},
        ]);
        let provider = Provider::new(vec![
            vec![("update_titles", json!({"repositoryId": REPO}))],
            vec![("ims_complete", json!({"summary": "Klart"}))],
        ]);
        let sources: Arc<dyn Sources> = Arc::new(FakeSources);
        let j = job(&store, &run, epoch, RunMode::Continue);
        drive(Drive {
            provider: &provider,
            backend: &backend,
            store: &store,
            sources: &sources,
            data: std::path::Path::new(""),
            job: &j,
            modelm8_tools: &catalogue,
            method: Default::default(),
            call_timeout: Duration::from_secs(2),
            inference_policy: Default::default(),
        })
        .await;
        assert!(provider.seen.lock().unwrap()[0].contains("was not loaded; it is now"));
        assert_eq!(backend.count(), 0, "nothing reached modelM8");
        assert_eq!(
            store.active_tools(&run, "pilot").unwrap(),
            vec!["update_titles".to_owned()]
        );
    }

    #[tokio::test]
    async fn a_request_over_the_providers_limit_is_reported_once_and_still_sent() {
        let store = store();
        let backend = Mock::new(Mode::Ok);
        let (run, epoch) = running(&store, REPO);
        let provider = Provider::new(vec![
            vec![("ims_report_step", json!({"step": "a"}))],
            vec![("ims_complete", json!({"summary": "Klart"}))],
        ]);
        let sources: Arc<dyn Sources> = Arc::new(FakeSources);
        let j = job(&store, &run, epoch, RunMode::Continue);
        let policy = crate::ims_run::inference::Policy {
            context_limit: Some(5000),
            ..Default::default()
        };
        drive(Drive {
            provider: &provider,
            backend: &backend,
            store: &store,
            sources: &sources,
            data: std::path::Path::new(""),
            job: &j,
            modelm8_tools: &json!([]),
            method: Default::default(),
            call_timeout: Duration::from_secs(2),
            inference_policy: policy,
        })
        .await;
        assert_eq!(
            store.view(&run).unwrap().unwrap().state,
            RunState::Completed
        );
        let events = store.events_after(&run, 0, 500).unwrap().events;
        assert_eq!(
            events
                .iter()
                .filter(|e| e.kind == "context.warning")
                .count(),
            1
        );
        assert!(
            events.iter().any(|e| e.kind == "provider.finished"
                && e.data["context"]["budget"]["overBudget"] == true)
        );
    }

    #[tokio::test]
    async fn the_agent_works_from_mission_to_decision_to_verified_completion() {
        let store = store();
        let backend = Mock::new(Mode::Reply(
            json!({"models": [{"modelId": "m-1", "title": "Sälj"}]}),
        ));
        let (run, _) = store
            .create_run(PROJECT, "k", "m1", "i1", &agent())
            .unwrap();
        let run = run.run_id;
        let epoch = store.claim(&run).unwrap();

        // First turn: reads, tries to write before any approval (refused), saves notes, asks.
        let provider = Provider::new(vec![
            vec![
                ("ims_report_step", json!({"step": "Läser uppdraget"})),
                ("ims_source_list", json!({})),
                ("find_models", json!({})),
            ],
            vec![
                ("create_process_model", json!({"title": "Sälj"})),
                ("delete_model", json!({"modelId": "x"})),
            ],
            vec![
                (
                    "ims_save_artifact",
                    json!({"name": "work-notes", "kind": "notes", "content": "Pilot: Sälj. Antagande: svenska."}),
                ),
                (
                    "ims_request_decision",
                    json!({"title": "Börja bygga", "summary": "Designen är klar.", "repositoryId": REPO, "classes": ["create", "modify"], "area": "Sälj"}),
                ),
            ],
        ]);
        let end = run_drive(
            &store,
            &backend,
            &provider,
            &job(&store, &run, epoch, RunMode::Fresh),
        )
        .await;
        assert_eq!(end, End::Settled);
        let view = store.view(&run).unwrap().unwrap();
        assert_eq!(view.state, RunState::WaitingForDecision);
        assert_eq!(view.step.as_deref(), Some("Läser uppdraget"));
        assert_eq!(backend.count(), 1, "only the read reached modelM8");
        let heard = provider.seen.lock().unwrap().join("\n");
        assert!(
            heard.contains("Nothing was changed"),
            "the agent was told its write did not happen: {heard}"
        );
        assert!(
            heard.contains("not available in IMS runs"),
            "delete is not offered: {heard}"
        );
        assert!(
            heard.contains("källtext"),
            "a source tool named ims_* reaches the source adapter: {heard}"
        );

        // The user approves; a new worker continues from the server's state and the notes.
        let waiting = store.view(&run).unwrap().unwrap();
        let mut approve = cmd("ap", waiting.revision, CommandKind::Approve);
        approve.decision_id = Some(waiting.pending_decision.unwrap().decision_id);
        store.command(&run, &approve).unwrap();
        let epoch = store.current_epoch(&run).unwrap();
        let provider = Provider::new(vec![
            vec![
                ("lock_write_repository", json!({"repositoryId": REPO})),
                ("create_process_model", json!({"title": "Sälj"})),
            ],
            // A model is not verified before a read returned its id.
            vec![
                (
                    "ims_record_model",
                    json!({"modelId": "m-1", "title": "Sälj"}),
                ),
                ("ims_save_checkpoint", json!({"label": "för tidigt"})),
            ],
            vec![
                ("find_models", json!({})),
                (
                    "ims_record_model",
                    json!({"modelId": "m-1", "title": "Sälj"}),
                ),
                ("ims_save_checkpoint", json!({"label": "Pilot klar"})),
            ],
            vec![("ims_complete", json!({"summary": "Klart"}))],
        ]);
        let end = run_drive(
            &store,
            &backend,
            &provider,
            &job(&store, &run, epoch, RunMode::Continue),
        )
        .await;
        assert_eq!(end, End::Settled);
        let done = store.view(&run).unwrap().unwrap();
        assert_eq!(done.state, RunState::Completed);
        assert!(done.last_checkpoint.unwrap().verified);
        assert_eq!(done.models.len(), 1);
        assert!(done.models[0].verified);
        let events = store.events_after(&run, 0, 500).unwrap().events;
        for event in events.iter().filter(|event| {
            matches!(
                event.kind.as_str(),
                "checkpoint.saved" | "write.intent" | "decision.requested"
            )
        }) {
            assert!(event.data["toolCallId"].is_string());
            let request_id = &event.data["inference"]["requestId"];
            assert!(request_id.is_string());
            assert!(
                events.iter().any(|entry| entry.kind == "provider.finished"
                    && &entry.data["requestId"] == request_id)
            );
        }
        let first = events
            .iter()
            .position(|e| e.kind == "model.recorded")
            .unwrap();
        assert_eq!(
            events[first].data["verified"], false,
            "unverified until read back"
        );
        let checkpoints: Vec<bool> = events
            .iter()
            .filter(|e| e.kind == "checkpoint.saved")
            .map(|e| e.data["verified"].as_bool().unwrap())
            .collect();
        assert_eq!(
            checkpoints,
            vec![false, true],
            "the agent cannot claim verification"
        );
        assert_eq!(
            done.artifacts
                .iter()
                .find(|a| a.name == "work-notes")
                .map(|a| a.version),
            Some(1)
        );
    }

    #[tokio::test]
    async fn an_unknown_write_blocks_the_run_and_reconcile_needs_evidence_from_a_read() {
        let store = store();
        let hang = Mock::new(Mode::Hang);
        let (run, epoch) = running(&store, REPO);
        let provider = Provider::new(vec![vec![(
            "create_process_model",
            json!({"title": "Sälj"}),
        )]]);
        let end = {
            let sources: Arc<dyn Sources> = Arc::new(FakeSources);
            let catalogue = json!([{"type": "function", "function": {"name": "create_process_model", "parameters": {"properties": {"repositoryId": {}}}}}]);
            let j = job(&store, &run, epoch, RunMode::Continue);
            drive(Drive {
                provider: &provider,
                backend: &hang,
                store: &store,
                sources: &sources,
                data: std::path::Path::new(""),
                job: &j,
                modelm8_tools: &catalogue,
                method: Default::default(),
                call_timeout: Duration::from_millis(100),
                inference_policy: Default::default(),
            })
            .await
        };
        assert_eq!(end, End::Settled);
        let view = store.view(&run).unwrap().unwrap();
        assert_eq!(view.state, RunState::Blocked);
        assert_eq!(view.unresolved_operations.len(), 1);
        let op = view.unresolved_operations[0].op_id.clone();

        // Resume → reconciling; the agent must read before it may settle, and by id.
        let resumed = store
            .command(&run, &cmd("r", view.revision, CommandKind::Resume))
            .unwrap()
            .run;
        assert_eq!(resumed.state, RunState::Reconciling);
        let epoch = store.current_epoch(&run).unwrap();
        let backend = Mock::new(Mode::Reply(
            json!({"models": [{"modelId": "m-9", "title": "Sälj"}]}),
        ));
        let provider = Provider::new(vec![
            vec![(
                "ims_resolve_write",
                json!({"opId": op, "applied": true, "modelId": "m-9", "evidence": "gissning"}),
            )],
            vec![("find_models", json!({}))],
            vec![(
                "ims_resolve_write",
                json!({"opId": op, "applied": true, "modelId": "not-read", "evidence": "titel"}),
            )],
            vec![(
                "ims_resolve_write",
                json!({"opId": op, "applied": true, "modelId": "m-9", "evidence": "find_models returnerade m-9 'Sälj'"}),
            )],
            vec![("ims_complete", json!({"summary": "Klart efter avstämning"}))],
        ]);
        let end = run_drive(
            &store,
            &backend,
            &provider,
            &job(&store, &run, epoch, RunMode::Reconcile),
        )
        .await;
        assert_eq!(end, End::Settled);
        let heard = provider.seen.lock().unwrap().clone();
        assert!(
            heard
                .iter()
                .any(|h| h.contains("read the repository first"))
        );
        assert!(heard.iter().any(|h| h.contains("not returned by a read")));
        let done = store.view(&run).unwrap().unwrap();
        assert_eq!(done.state, RunState::Completed);
        assert!(done.unresolved_operations.is_empty());
    }

    #[tokio::test]
    async fn resuming_a_cleanly_stopped_run_needs_no_settling_and_carries_on() {
        let store = store();
        let backend = Mock::new(Mode::Ok);
        let (run, epoch) = running(&store, REPO);
        let view = store.view(&run).unwrap().unwrap();
        store
            .command(&run, &cmd("s", view.revision, CommandKind::Stop))
            .unwrap();
        let _ = epoch;
        let stopped = store.view(&run).unwrap().unwrap();
        assert_eq!(stopped.state, RunState::Stopped);
        let resumed = store
            .command(&run, &cmd("r", stopped.revision, CommandKind::Resume))
            .unwrap()
            .run;
        assert_eq!(resumed.state, RunState::Reconciling);
        let epoch = store.current_epoch(&run).unwrap();
        let provider = Provider::new(vec![vec![("ims_complete", json!({"summary": "Klart"}))]]);
        let end = run_drive(
            &store,
            &backend,
            &provider,
            &job(&store, &run, epoch, RunMode::Reconcile),
        )
        .await;
        assert_eq!(end, End::Settled);
        assert_eq!(
            store.view(&run).unwrap().unwrap().state,
            RunState::Completed
        );
        let kinds: Vec<String> = store
            .events_after(&run, 0, 500)
            .unwrap()
            .events
            .into_iter()
            .map(|e| e.kind)
            .collect();
        assert!(kinds.contains(&"reconcile.done".to_owned()));
    }

    #[test]
    fn repository_set_up_tools_are_creates_and_deletes_stay_closed() {
        use super::super::gate::classify;
        assert_eq!(classify("create_document_root"), Some(ToolClass::Create));
        assert_eq!(classify("create_document_type"), Some(ToolClass::Create));
        assert_eq!(classify("delete_document_root"), None);
        assert_eq!(classify("create_repository"), None);
    }

    #[tokio::test]
    async fn completing_with_open_review_errors_needs_an_explanation() {
        let store = store();
        let review = json!({"modelId": "m-1", "summary": {"errorCount": 2, "warningCount": 0}});
        let backend = Mock::new(Mode::Reply(review));
        let (run, epoch) = running(&store, REPO);
        let provider = Provider::new(vec![
            vec![(
                "review_process_model",
                json!({"repositoryId": REPO, "modelId": "m-1"}),
            )],
            vec![("ims_complete", json!({"summary": "Klart"}))],
            vec![(
                "ims_complete",
                json!({"summary": "Klart", "openFindings": ["Notering i CRM är ett sekundärt utfall under det primära."]}),
            )],
        ]);
        let end = run_drive(
            &store,
            &backend,
            &provider,
            &job(&store, &run, epoch, RunMode::Continue),
        )
        .await;
        assert_eq!(end, End::Settled);
        let heard = provider.seen.lock().unwrap().join("\n");
        assert!(
            heard.contains("still reports errors"),
            "the first completion was refused: {heard}"
        );
        let events = store.events_after(&run, 0, 500).unwrap().events;
        let done = events
            .iter()
            .find(|e| e.kind == "run.completed")
            .expect("completed with the explanation");
        assert!(
            done.message.contains("Kvarstående fynd"),
            "{}",
            done.message
        );
        assert!(done.message.contains("Notering i CRM"));
    }

    #[tokio::test]
    async fn the_agent_can_be_cancelled_between_calls() {
        let store = store();
        let backend = Mock::new(Mode::Ok);
        let (run, epoch) = running(&store, REPO);
        let provider = Provider::new(vec![vec![("find_models", json!({}))]]);
        let j = job(&store, &run, epoch, RunMode::Continue);
        j.cancel.cancel();
        assert_eq!(
            run_drive(&store, &backend, &provider, &j).await,
            End::Cancelled
        );
        assert_eq!(backend.count(), 0);
    }
}

#[test]
fn other_write_paths_are_blocked_for_a_reserved_repository() {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("ims-reserved-{}", uuid::Uuid::new_v4()));
    let store = store::for_data(&dir).unwrap();
    assert_eq!(write_blocked(&dir, REPO), None);
    let (run, epoch) = running(&store, REPO);
    let reason = write_blocked(&dir, REPO).expect("reserved");
    assert!(reason.contains(&run));
    assert_eq!(write_blocked(&dir, OTHER), None);
    store.complete(&run, epoch, "klart").unwrap();
    assert_eq!(
        write_blocked(&dir, REPO),
        None,
        "completion releases the repository"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn activity_does_not_change_the_revision_and_stop_works_from_a_stale_view() {
    let store = store();
    let (run, epoch) = running(&store, REPO);
    let before = store.view(&run).unwrap().unwrap();
    store
        .activity(
            &run,
            epoch,
            "tool.started",
            "find_models",
            json!({"toolName": "find_models"}),
        )
        .unwrap();
    store
        .activity(&run, epoch, "provider.waiting", "Väntar", json!({}))
        .unwrap();
    assert!(
        store
            .activity(&run, epoch, "run.completed", "x", json!({}))
            .is_err(),
        "no other kind may be emitted"
    );
    let after = store.view(&run).unwrap().unwrap();
    assert_eq!(after.revision, before.revision);
    assert_eq!(after.event_seq, before.event_seq + 2);
    // A decision-bound command from the old view is still stale after a real change…
    store.report_step(&run, epoch, "Nästa").unwrap();
    assert_eq!(
        store.command(&run, &cmd("c", before.revision, CommandKind::Resume)),
        Err(StoreError::Stale)
    );
    // …but stopping is accepted from any view.
    let stopped = store
        .command(&run, &cmd("s", before.revision, CommandKind::Stop))
        .unwrap()
        .run;
    assert_eq!(stopped.state, RunState::Stopped);
}

#[test]
fn a_run_holds_its_local_model_while_it_works_and_for_a_while_when_it_waits() {
    let store = store();
    let (run, _) = running(&store, REPO);
    let view = store.view(&run).unwrap().unwrap();
    assert_eq!(view.agent.provider, "ollama", "the test agent is local");
    let model = view.agent.model.clone();
    assert_eq!(
        store.run_holding_model(&model, 0).unwrap().as_deref(),
        Some(run.as_str())
    );
    assert_eq!(store.run_holding_model("another-model", 0).unwrap(), None);
    let epoch = store.current_epoch(&run).unwrap();
    store
        .request_decision(
            &run,
            epoch,
            &DecisionRequest {
                title: "Vänta".into(),
                summary: "Granska".into(),
                evidence: vec![],
                repository_id: None,
                classes: vec![],
                area: None,
                new_repository: None,
                languages: vec![],
                options: Vec::new(),
            },
        )
        .unwrap();
    assert_eq!(
        store.run_holding_model(&model, 60_000).unwrap().as_deref(),
        Some(run.as_str())
    );
    assert_eq!(store.run_holding_model(&model, 0).unwrap(), None);
    let before = store.view(&run).unwrap().unwrap();
    store.add_notice(&run, "chatten använder modellen").unwrap();
    assert_eq!(
        store.view(&run).unwrap().unwrap().revision,
        before.revision,
        "a notice changes no state"
    );
}

pub(crate) mod provisioning {
    use super::*;
    use crate::ims_run::NewRepository;
    use crate::ims_run::provision::{self, Provisioned};

    const NEW: &str = "55555555-5555-4555-8555-555555555555";

    /// A 2c8 where the repository appears once it has been created.
    struct World {
        created: Mutex<bool>,
        answer: fn() -> Result<Value, BackendError>,
        sent: Mutex<Vec<String>>,
        described: bool,
    }

    impl World {
        fn new(answer: fn() -> Result<Value, BackendError>) -> Self {
            Self {
                created: Mutex::new(false),
                answer,
                sent: Mutex::new(vec![]),
                described: true,
            }
        }
    }

    impl Backend for World {
        async fn call(&self, tool: &str, _: Value) -> Result<Value, BackendError> {
            match tool {
                "list_repositories" => {
                    let mut rows = vec![json!({"uuid": REPO, "name": "Serverrepo"})];
                    if *self.created.lock().unwrap() {
                        rows.push(json!({"uuid": NEW, "name": "Nytt IMS"}));
                    }
                    Ok(json!({"data": rows}))
                }
                "create_repository" => {
                    self.sent.lock().unwrap().push(tool.to_owned());
                    *self.created.lock().unwrap() = true;
                    (self.answer)()
                }
                "list_description_types" if self.described => {
                    Ok(json!({"data": [{"uuid": "d", "titles": {"sv": {"title": "Beskrivning"}}}]}))
                }
                _ => Ok(json!({})),
            }
        }
    }

    fn approved(store: &Store, name: &str) -> (String, i64) {
        approved_target(store, name, None)
    }

    fn approved_target(store: &Store, name: &str, required: Option<&str>) -> (String, i64) {
        let (view, _) = store
            .create_run_with_target(
                PROJECT,
                &format!("p{}", uuid::Uuid::new_v4()),
                "m1",
                "i1",
                &agent(),
                required,
            )
            .unwrap();
        let epoch = store.claim(&view.run_id).unwrap();
        store
            .request_decision(
                &view.run_id,
                epoch,
                &DecisionRequest {
                    title: "Skapa repot".into(),
                    summary: "Behövs".into(),
                    evidence: vec![],
                    repository_id: None,
                    classes: vec![],
                    area: None,
                    new_repository: Some(NewRepository {
                        name: name.into(),
                        primary_locale: "sv_SE".into(),
                        secondary_locale: None,
                    }),
                    languages: vec![],
                    options: Vec::new(),
                },
            )
            .unwrap();
        let waiting = store.view(&view.run_id).unwrap().unwrap();
        assert!(
            store.pending_provision(&view.run_id).unwrap().is_none(),
            "nothing happens before approval"
        );
        let mut approve = cmd(
            &format!("a{}", uuid::Uuid::new_v4()),
            waiting.revision,
            CommandKind::Approve,
        );
        approve.decision_id = Some(waiting.pending_decision.unwrap().decision_id);
        store.command(&view.run_id, &approve).unwrap();
        let epoch = store.current_epoch(&view.run_id).unwrap();
        (view.run_id, epoch)
    }

    async fn carry_out(store: &Store, world: &World, run: &str, epoch: i64) -> Provisioned {
        provision::carry_out(store, world, run, epoch, Duration::from_millis(200)).await
    }

    #[tokio::test]
    async fn approval_creates_and_binds_the_repository_without_a_write_mandate() {
        let store = store();
        let world = World::new(|| Ok(json!({"data": {"uuid": NEW}})));
        let (run, epoch) = approved(&store, "Nytt IMS");
        assert!(matches!(
            carry_out(&store, &world, &run, epoch).await,
            Provisioned::Continue(_)
        ));
        let view = store.view(&run).unwrap().unwrap();
        assert_eq!(view.repository_id.as_deref(), Some(NEW));
        assert!(view.mandate.is_none());
        assert_eq!(
            store.reserved_by(NEW).unwrap().as_deref(),
            Some(run.as_str())
        );
        assert!(matches!(
            carry_out(&store, &world, &run, epoch).await,
            Provisioned::Nothing
        ));
        assert_eq!(world.sent.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn strict_target_never_adopts_an_existing_repo_even_after_an_uncertain_create() {
        let store = store();
        let world = World::new(|| Ok(json!({})));
        let (run, epoch) = approved_target(&store, "Serverrepo", Some("Serverrepo"));
        assert!(matches!(
            carry_out(&store, &world, &run, epoch).await,
            Provisioned::Block(_)
        ));
        assert!(world.sent.lock().unwrap().is_empty());
        assert!(store.view(&run).unwrap().unwrap().repository_id.is_none());

        let (run, epoch) = approved_target(&store, "Nytt IMS", Some("Nytt IMS"));
        for _ in 0..2 {
            assert!(matches!(
                carry_out(&store, &world, &run, epoch).await,
                Provisioned::Block(_)
            ));
            assert!(store.view(&run).unwrap().unwrap().repository_id.is_none());
        }
        assert_eq!(world.sent.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn strict_target_binds_only_the_returned_id() {
        let store = store();
        let world = World::new(|| Ok(json!({"data":{"id":NEW}})));
        let (run, epoch) = approved_target(&store, "Nytt IMS", Some("Nytt IMS"));
        assert!(matches!(
            carry_out(&store, &world, &run, epoch).await,
            Provisioned::Continue(_)
        ));
        let view = store.view(&run).unwrap().unwrap();
        assert_eq!(view.repository_id.as_deref(), Some(NEW));
        assert_eq!(view.approved_repository_name.as_deref(), Some("Nytt IMS"));
        assert!(view.mandate.is_none());
        provision::verify_target(&world, NEW, "Nytt IMS", Duration::from_secs(1))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_taken_name_creates_nothing_and_is_not_taken_over() {
        let store = store();
        let world = World::new(|| Ok(json!({})));
        let (run, epoch) = approved(&store, "serverrepo");
        let Provisioned::Continue(note) = carry_out(&store, &world, &run, epoch).await else {
            panic!("the run goes on")
        };
        assert!(note.contains("already taken"));
        assert!(world.sent.lock().unwrap().is_empty());
        assert_eq!(store.view(&run).unwrap().unwrap().repository_id, None);
    }

    #[tokio::test]
    async fn a_lost_answer_is_checked_instead_of_creating_again() {
        let store = store();
        let world = World::new(|| Err(BackendError::Unknown("lost".into())));
        let (run, epoch) = approved(&store, "Nytt IMS");
        assert!(matches!(
            carry_out(&store, &world, &run, epoch).await,
            Provisioned::Block(_)
        ));
        assert!(matches!(
            carry_out(&store, &world, &run, epoch).await,
            Provisioned::Continue(_)
        ));
        assert_eq!(world.sent.lock().unwrap().len(), 1, "no second repository");
        assert_eq!(
            store.view(&run).unwrap().unwrap().repository_id.as_deref(),
            Some(NEW)
        );
    }

    #[tokio::test]
    async fn a_repository_that_did_not_become_complete_is_neither_used_nor_made_again() {
        let store = store();
        let mut world = World::new(|| {
            Err(BackendError::Rejected(
                "was created but is not complete".into(),
            ))
        });
        world.described = false;
        let (run, epoch) = approved(&store, "Nytt IMS");
        for _ in 0..2 {
            assert!(matches!(
                carry_out(&store, &world, &run, epoch).await,
                Provisioned::Block(_)
            ));
        }
        assert_eq!(world.sent.lock().unwrap().len(), 1);
        assert_eq!(store.view(&run).unwrap().unwrap().repository_id, None);
        world.described = true;
        assert!(matches!(
            carry_out(&store, &world, &run, epoch).await,
            Provisioned::Continue(_)
        ));
    }

    #[test]
    fn the_agent_has_no_tool_that_creates_a_repository() {
        assert_eq!(crate::ims_run::gate::classify("create_repository"), None);
        assert_eq!(
            provision::parse(&json!({"name": "x", "primaryLocale": "sv-SE"}))
                .unwrap()
                .primary_locale,
            "sv_SE"
        );
        let error = provision::parse(
            &json!({"name": "x", "primaryLocale": "sv_SE", "secondaryLocale": "en"}),
        )
        .unwrap_err();
        assert!(
            error.contains("\"en\"") && error.contains("en_GB"),
            "{error}"
        );
        assert!(provision::parse(&json!({"name": " ", "primaryLocale": "sv_SE"})).is_err());
    }
}

#[test]
fn a_review_without_a_translation_result_is_not_read_as_one() {
    assert_eq!(super::agent::translations_of(&json!({"summary":{}})), None);
    let result =
        json!({"translations":{"passed":false,"symbolIds":["a"],"unchangedProperNames":["SAP"]}});
    assert_eq!(
        super::agent::translations_of(&serde_json::Value::String(result.to_string())),
        Some((false, vec!["a".into()], vec!["SAP".into()]))
    );
}

#[tokio::test]
async fn a_write_locks_the_runs_own_process_and_never_another_repository() {
    use super::agent::RunBackend;
    use super::gate::{Backend, BackendError};
    let command = crate::test_support::mock_mcp();
    let dir = command.parent().unwrap().to_owned();
    std::fs::write(dir.join("write-lock"), "").unwrap();
    let manager = Arc::new(
        crate::mcp::StdioManager::start(&command, 5000)
            .await
            .unwrap(),
    );
    let backend = RunBackend {
        reader: manager.clone(),
        writer: Some(manager.clone()),
        deleter: None,
    };
    backend
        .call("create_process_model", json!({"repositoryId": REPO}))
        .await
        .unwrap();
    assert_eq!(std::fs::read_to_string(dir.join("locked")).unwrap(), REPO);
    let other = backend
        .call(
            "create_process_model",
            json!({"repositoryId": "44444444-4444-4444-8444-444444444444"}),
        )
        .await;
    assert!(matches!(other, Err(BackendError::NotSent(_))));
    assert_eq!(
        std::fs::read_to_string(dir.join("locked")).unwrap(),
        REPO,
        "an existing lock is not moved"
    );
}

#[test]
fn the_delivery_names_every_missing_final_check_at_once() {
    let store = store();
    let (run, epoch) = running(&store, REPO);
    store
        .record_model(&run, epoch, OTHER, "Sälj", true)
        .unwrap();
    let missing = store.delivery_missing(&run);
    let joined = missing.join(" | ");
    assert_eq!(missing.len(), 4, "{joined}");
    assert!(
        joined.contains("no review after the last write") && joined.contains(OTHER),
        "{joined}"
    );
    assert!(
        joined.contains("verify_document_links")
            && joined.contains("navigation tree")
            && joined.contains("verify_process_coverage"),
        "{joined}"
    );
}

#[test]
fn a_new_run_is_in_its_first_phase_and_the_others_wait() {
    let store = store();
    let (run, _) = store
        .create_run(PROJECT, "phases", "m1", "ims-plan-v3", &agent())
        .unwrap();
    let ids: Vec<(&str, &str)> = run
        .phases
        .iter()
        .map(|p| (p.id.as_str(), p.status.as_str()))
        .collect();
    assert_eq!(
        ids,
        [
            ("preparation", "current"),
            ("pilot_review", "waiting"),
            ("build", "waiting"),
            ("delivery", "waiting")
        ]
    );
    assert!(run.phases.iter().all(|p| p.at.is_none()) && run.work.is_empty());
    // A run on an older plan has no phases to show.
    let (old, _) = store
        .create_run(PROJECT, "phases-old", "m1", "ims-plan-v2", &agent())
        .unwrap();
    assert!(old.phases.is_empty());
}

#[test]
fn a_write_only_makes_the_review_of_the_models_it_touches_out_of_date() {
    let store = store();
    let (run, epoch) = running(&store, REPO);
    let (first, second) = (OTHER, "55555555-5555-4555-8555-555555555555");
    let (a, b) = (
        "66666666-6666-4666-8666-666666666666",
        "77777777-7777-4777-8777-777777777777",
    );
    for (model, symbol) in [(first, a), (second, b)] {
        store.record_model(&run, epoch, model, "M", true).unwrap();
        store
            .record_translation_review(&run, epoch, model, true, &[symbol.into()], &[])
            .unwrap();
        store.record_model_review(&run, epoch, model, 0, 0).unwrap();
    }
    let stale = |store: &Store| store.delivery_missing(&run).join(" | ");
    assert!(
        !stale(&store).contains("no review after the last write"),
        "{}",
        stale(&store)
    );
    let write = |args: Value| {
        let intent = store::OpIntent {
            tool: "update_titles".into(),
            class: ToolClass::Modify,
            repository_id: REPO.into(),
            target: None,
            args_digest: "d".into(),
            summary: "update_titles".into(),
            args,
        };
        let op = store.begin_operation(&run, epoch, &intent).unwrap();
        store
            .finish_operation(&run, &op, store::OpResult::Succeeded, json!({}))
            .unwrap();
    };
    write(json!({"items":[{"symbolId":a,"currentTitle":"x","title":"y"}]}));
    let after = stale(&store);
    assert!(
        after.contains("1 model(s) have no review after the last write")
            && after.contains(first)
            && !after.contains(second),
        "{after}"
    );
    store.record_model_review(&run, epoch, first, 0, 0).unwrap();
    assert!(!stale(&store).contains("no review after the last write"));
    // A write that names nothing, or a symbol no review has seen, can have changed any model.
    write(json!({"languageId":"sv"}));
    assert!(
        stale(&store).contains("2 model(s) have no review"),
        "{}",
        stale(&store)
    );
}

#[test]
fn creating_a_model_does_not_make_the_review_of_other_models_out_of_date() {
    let store = store();
    let (run, epoch) = running(&store, REPO);
    store.record_model(&run, epoch, OTHER, "M", true).unwrap();
    store
        .record_translation_review(&run, epoch, OTHER, true, &[], &[])
        .unwrap();
    store.record_model_review(&run, epoch, OTHER, 0, 0).unwrap();
    let intent = store::OpIntent {
        tool: "create_process_model".into(),
        class: ToolClass::Create,
        repository_id: REPO.into(),
        target: None,
        args_digest: "d".into(),
        summary: "create_process_model".into(),
        args: json!({"title":"New"}),
    };
    let op = store.begin_operation(&run, epoch, &intent).unwrap();
    store
        .finish_operation(&run, &op, store::OpResult::Succeeded, json!({}))
        .unwrap();
    let missing = store.delivery_missing(&run).join(" | ");
    assert!(
        !missing.contains("no review after the last write"),
        "{missing}"
    );
}

#[test]
fn the_refusals_to_complete_and_to_block_name_the_reviews_that_are_missing() {
    let store = store();
    let (view, _) = store
        .create_run(PROJECT, "refusals", "m1", "ims-plan-v3", &agent())
        .unwrap();
    let run = view.run_id;
    let epoch = store.claim(&run).unwrap();
    store.record_model(&run, epoch, OTHER, "M", true).unwrap();
    let block = store
        .block_refusal(&run)
        .expect("the model can still do this");
    assert!(
        block.contains(OTHER) && block.contains("review_process_model"),
        "{block}"
    );
    let complete = store.complete(&run, epoch, "done").unwrap_err().to_string();
    assert!(
        complete.contains(OTHER) && complete.contains("review_process_model"),
        "{complete}"
    );
    store
        .record_translation_review(&run, epoch, OTHER, true, &[], &[])
        .unwrap();
    store.record_model_review(&run, epoch, OTHER, 0, 0).unwrap();
    let after = store.block_refusal(&run).unwrap_or_default();
    assert!(!after.contains("no review after the last write"), "{after}");
}

#[test]
fn failed_calls_get_a_hint_on_how_to_make_them_right() {
    assert!(super::agent::error_hint_for_tests("update_titles", r#"{"error":"MCP error -32602: Input validation error: Invalid arguments for tool update_titles"}"#).unwrap().contains("currentTitle"));
    assert!(
        super::agent::error_hint_for_tests(
            "link_document",
            r#"{"error":"2c8 API GET /symbols failed with 404"}"#
        )
        .unwrap()
        .contains("search_symbols")
    );
    assert!(super::agent::error_hint_for_tests("find_models", r#"{"error":"x"}"#).is_none());
}

/// The state a real run left after its build (run 6b8cf2a1: 13 models, all built and reviewed), used to test
/// the delivery checks in seconds instead of after a three hour run.
mod delivery_after_build {
    use super::*;

    const RUN: &str = "6b8cf2a1-5178-4f92-8364-cfbb6e1771a8";

    /// A checkout is readable by others, and the store only opens a private file.
    fn private_copy(from: &str, to: &std::path::Path) {
        crate::platform::private_fs::replace_private(to, &std::fs::read(from).unwrap()).unwrap();
    }

    fn fixture() -> (Store, i64, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("jaine-fixture-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("runs.sqlite3");
        private_copy(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/ims_run/delivery-after-build.sqlite3"
            ),
            &path,
        );
        let store = Store::open(&path).unwrap();
        let epoch = store.claim(RUN).unwrap();
        (store, epoch, dir)
    }

    fn delivery_request(store: &Store) -> DecisionRequest {
        let view = store.view(RUN).unwrap().unwrap();
        let evidence = ["build", "review", "delivery"]
            .iter()
            .filter_map(|item| {
                view.plan_items
                    .iter()
                    .find(|i| i.id == *item)?
                    .artifact_id
                    .clone()
            })
            .collect();
        DecisionRequest {
            title: "Leverans".into(),
            summary: "Klar".into(),
            evidence,
            repository_id: None,
            classes: vec![],
            area: None,
            new_repository: None,
            languages: vec![],
            options: Vec::new(),
        }
    }

    #[test]
    fn the_agents_own_build_record_is_refused_with_every_fault_at_once() {
        let (store, epoch, _dir) = fixture();
        let refused = store
            .request_decision_with_identity(
                RUN,
                epoch,
                &delivery_request(&store),
                None,
                Some("delivery_review"),
            )
            .unwrap_err()
            .to_string();
        // The record the model wrote used another field name than the one the check reads.
        assert!(refused.contains("appliedDecisionIds"), "{refused}");
        assert!(
            refused.contains("pro-sal") && refused.contains("techseed-ims"),
            "every process is named: {refused}"
        );
    }

    #[test]
    fn jaine_restores_its_own_build_evidence_and_the_delivery_then_needs_only_a_new_coverage_run() {
        let (store, epoch, _dir) = fixture();
        super::agent::register_build_evidence(&store, RUN, epoch).unwrap();
        let refused = store
            .request_decision_with_identity(
                RUN,
                epoch,
                &delivery_request(&store),
                None,
                Some("delivery_review"),
            )
            .unwrap_err()
            .to_string();
        assert!(
            !refused.contains("appliedDecisionIds") && !refused.contains("not bound"),
            "{refused}"
        );
        assert!(
            refused.contains("older build evidence"),
            "the coverage run belongs to the record that was replaced: {refused}"
        );
        let models: Vec<String> = store
            .model_review_counts(RUN)
            .unwrap()
            .unwrap()
            .into_iter()
            .map(|(model, _, _)| model)
            .collect();
        store
            .record_coverage_review(
                RUN,
                epoch,
                "110c9ac3-7204-442c-8fb1-81e00a8c5dd2",
                13,
                &models,
                true,
            )
            .unwrap();
        let asked = store.request_decision_with_identity(
            RUN,
            epoch,
            &delivery_request(&store),
            None,
            Some("delivery_review"),
        );
        assert!(asked.is_ok(), "{asked:?}");
    }

    #[test]
    fn every_model_of_the_run_has_a_current_review_in_the_fixture() {
        let (store, _, _dir) = fixture();
        let missing = store.delivery_missing(RUN).join(" | ");
        assert!(
            !missing.contains("no review after the last write")
                && !missing.contains("titles are missing"),
            "{missing}"
        );
    }

    #[test]
    fn the_delivery_check_names_what_a_stopped_run_still_lacks_without_asking_for_a_review() {
        let (store, epoch, _dir) = fixture();
        let before = store.delivery_check(RUN).unwrap();
        assert_eq!(before["ready"], false);
        assert!(
            before["gate"]
                .as_str()
                .unwrap()
                .contains("appliedDecisionIds"),
            "{before}"
        );
        assert!(
            store.view(RUN).unwrap().unwrap().pending_decision.is_none(),
            "nothing is asked"
        );
        super::agent::register_build_evidence(&store, RUN, epoch).unwrap();
        let after = store.delivery_check(RUN).unwrap();
        assert!(
            after["gate"]
                .as_str()
                .unwrap()
                .contains("older build evidence"),
            "{after}"
        );
        assert!(
            after["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["status"] == "satisfied"),
            "{after}"
        );
    }

    #[test]
    fn once_the_delivery_is_approved_the_agent_is_told_to_finish_and_not_to_check_again() {
        let (store, epoch, _dir) = fixture();
        super::agent::register_build_evidence(&store, RUN, epoch).unwrap();
        let models: Vec<String> = store
            .model_review_counts(RUN)
            .unwrap()
            .unwrap()
            .into_iter()
            .map(|(model, _, _)| model)
            .collect();
        store
            .record_coverage_review(
                RUN,
                epoch,
                "110c9ac3-7204-442c-8fb1-81e00a8c5dd2",
                13,
                &models,
                true,
            )
            .unwrap();
        let asked = store
            .request_decision_with_identity(
                RUN,
                epoch,
                &delivery_request(&store),
                None,
                Some("delivery_review"),
            )
            .unwrap();
        let view = store.view(RUN).unwrap().unwrap();
        let before = super::context::next_decision(&store, &view).unwrap();
        assert!(before.contains("Next decision"), "{before}");
        let mut approve = cmd("approve-delivery", view.revision, CommandKind::Approve);
        approve.decision_id = Some(asked.decision_id);
        store.command(RUN, &approve).unwrap();
        let repeat = store
            .request_decision_with_identity(
                RUN,
                store.current_epoch(RUN).unwrap(),
                &delivery_request(&store),
                None,
                Some("delivery_review"),
            )
            .unwrap_err();
        assert!(repeat.to_string().contains("already approved"), "{repeat}");
        let after =
            super::context::next_decision(&store, &store.view(RUN).unwrap().unwrap()).unwrap();
        assert!(
            after.contains("ims_complete") && after.contains("Do not review"),
            "{after}"
        );
        let epoch = store.current_epoch(RUN).unwrap();
        store.complete(RUN, epoch, "Leveransen är klar").unwrap();
        assert_eq!(store.view(RUN).unwrap().unwrap().state, RunState::Completed);
    }

    #[test]
    fn after_the_approval_only_finishing_is_left_and_saving_again_is_what_breaks_it() {
        let (store, epoch, _dir) = fixture();
        super::agent::register_build_evidence(&store, RUN, epoch).unwrap();
        let models: Vec<String> = store
            .model_review_counts(RUN)
            .unwrap()
            .unwrap()
            .into_iter()
            .map(|(model, _, _)| model)
            .collect();
        store
            .record_coverage_review(
                RUN,
                epoch,
                "110c9ac3-7204-442c-8fb1-81e00a8c5dd2",
                13,
                &models,
                true,
            )
            .unwrap();
        assert!(
            !store.delivery_approved_current(RUN),
            "nothing is approved yet"
        );
        let asked = store
            .request_decision_with_identity(
                RUN,
                epoch,
                &delivery_request(&store),
                None,
                Some("delivery_review"),
            )
            .unwrap();
        let view = store.view(RUN).unwrap().unwrap();
        let mut approve = cmd("approve-delivery", view.revision, CommandKind::Approve);
        approve.decision_id = Some(asked.decision_id);
        store.command(RUN, &approve).unwrap();
        // The run is stopped in the fixture, so the approval alone is not enough: it also needs the pilot approval.
        let current = store.delivery_approved_current(RUN);
        // Saving the delivery artifact again after the approval makes it stale, and completion says why.
        let epoch = store.current_epoch(RUN).unwrap();
        store
            .save_artifact(RUN, epoch, "delivery", "json", "{}", &json!([]))
            .unwrap();
        assert!(!store.delivery_approved_current(RUN));
        let refused = store.complete(RUN, epoch, "klart").unwrap_err().to_string();
        assert!(
            refused.contains("was saved again after the approval")
                || refused.contains("plan items need current evidence"),
            "{refused} (current before: {current})"
        );
    }

    #[test]
    fn deleting_a_project_removes_its_runs_and_everything_that_belongs_to_them() {
        let (store, _epoch, dir) = fixture();
        let raw = rusqlite::Connection::open(dir.join("runs.sqlite3")).unwrap();
        let project = store.view(RUN).unwrap().unwrap().project_id;
        // A worker may be using a run that is working: nothing is removed then.
        raw.execute("UPDATE runs SET state = 'running' WHERE run_id = ?1", [RUN])
            .unwrap();
        assert!(store.delete_project_runs(&project).is_err());
        assert!(
            store.view(RUN).unwrap().is_some(),
            "a working run blocks the deletion"
        );
        raw.execute("UPDATE runs SET state = 'stopped' WHERE run_id = ?1", [RUN])
            .unwrap();
        assert_eq!(store.delete_project_runs(&project).unwrap(), 1);
        assert!(store.view(RUN).unwrap().is_none());
        for table in [
            "events",
            "artifacts",
            "decisions",
            "operations",
            "models",
            "transcripts",
            "reservations",
        ] {
            let left: i64 = raw
                .query_row(
                    &format!("SELECT COUNT(*) FROM {table} WHERE run_id = ?1"),
                    [RUN],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(left, 0, "{table} still has rows of the deleted run");
        }
    }

    fn data_with_fixture() -> (std::path::PathBuf, std::sync::Arc<Store>, String) {
        let data = std::env::temp_dir().join(format!("jaine-leftovers-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(data.join("ims-runs")).unwrap();
        private_copy(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/ims_run/delivery-after-build.sqlite3"
            ),
            &data.join("ims-runs").join(super::store::DB_NAME),
        );
        let store = std::sync::Arc::new(
            Store::open(&data.join("ims-runs").join(super::store::DB_NAME)).unwrap(),
        );
        let project = store.view(RUN).unwrap().unwrap().project_id;
        (data, store, project)
    }

    #[test]
    fn what_a_deleted_project_left_behind_is_removed_at_start_and_nothing_else() {
        let (data, store, project) = data_with_fixture();
        let other = uuid::Uuid::new_v4().to_string();
        for id in [&project, &other] {
            std::fs::create_dir_all(data.join("ims-sources").join(id).join("m")).unwrap();
            std::fs::write(
                data.join("ims-sources")
                    .join(id)
                    .join("m")
                    .join("manifest.json"),
                "{}",
            )
            .unwrap();
        }
        std::fs::create_dir_all(data.join("ims-workflows").join("old")).unwrap();
        let folder = data.join("UserFolder");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("underlag.txt"), "min fil").unwrap();

        // No project list to read: nothing may be removed.
        super::engine::remove_leftovers_of_deleted_projects(&store, &data);
        assert!(
            store.view(RUN).unwrap().is_some() && data.join("ims-sources").join(&other).exists()
        );

        // The project exists: its run and manifest stay, the other project's leftovers go.
        std::fs::create_dir_all(data.join("projects")).unwrap();
        std::fs::write(data.join("projects").join(format!("{project}.json")), "{}").unwrap();
        super::engine::remove_leftovers_of_deleted_projects(&store, &data);
        assert!(store.view(RUN).unwrap().is_some());
        assert!(data.join("ims-sources").join(&project).exists());
        assert!(!data.join("ims-sources").join(&other).exists());
        assert!(!data.join("ims-workflows").exists());

        // The project is gone: its run and manifest go too, the user's own folder never. (At start a
        // run that was working has been marked stopped by then.)
        rusqlite::Connection::open(data.join("ims-runs").join(super::store::DB_NAME))
            .unwrap()
            .execute("UPDATE runs SET state = 'stopped'", [])
            .unwrap();
        std::fs::remove_file(data.join("projects").join(format!("{project}.json"))).unwrap();
        super::engine::remove_leftovers_of_deleted_projects(&store, &data);
        assert!(store.view(RUN).unwrap().is_none());
        assert!(!data.join("ims-sources").join(&project).exists());
        assert_eq!(
            std::fs::read_to_string(folder.join("underlag.txt")).unwrap(),
            "min fil"
        );
    }
}

#[test]
fn a_result_read_again_is_counted_so_the_model_can_be_told_to_stop() {
    use super::agent::count_read;
    assert_eq!(count_read("run-x", "result-1"), 1);
    assert_eq!(count_read("run-x", "result-2"), 1);
    assert_eq!(count_read("run-x", "result-1"), 2);
    assert_eq!(count_read("run-y", "result-1"), 1);
}

#[test]
fn the_choices_of_a_decision_reach_the_user_with_their_consequences() {
    let request = DecisionRequest {
        title: "Sales".into(),
        summary: "Hur ska de tre flödena nås?".into(),
        evidence: Vec::new(),
        repository_id: None,
        classes: Vec::new(),
        area: None,
        new_repository: None,
        languages: Vec::new(),
        options: vec![
            super::DecisionOption {
                label: "Lägg till tre rutor".into(),
                consequence: "De går att nå.".into(),
            },
            super::DecisionOption {
                label: "Lämna dem utanför".into(),
                consequence: "De är onåbara.".into(),
            },
        ],
    };
    let json = serde_json::to_value(&request).unwrap();
    assert_eq!(json["options"][1]["label"], "Lämna dem utanför");
    let back: DecisionRequest = serde_json::from_value(json).unwrap();
    assert_eq!(back.options.len(), 2);
    let old: DecisionRequest =
        serde_json::from_value(serde_json::json!({"title": "t", "summary": "s"})).unwrap();
    assert!(old.options.is_empty());
}

#[test]
fn a_coverage_answer_with_only_the_failing_rows_is_recorded_when_the_counts_add_up() {
    let a = "44444444-4444-4444-8444-444444444444";
    let b = "55555555-5555-4555-8555-555555555555";
    let expected = json!([{"title":"A"},{"title":"B"},{"title":"C"}]);
    let all_pass = json!({"data":{"failingOnly":true,"allPass":true,"total":3,"passCount":3,"rows":[],"matchedModelIds":[a,b]}});
    assert_eq!(
        super::agent::process_coverage_of(&all_pass, &expected, a),
        Some((3, vec![a.to_owned(), b.to_owned()], true))
    );
    let one_fails = json!({"data":{"failingOnly":true,"allPass":false,"total":3,"passCount":2,"matchedModelIds":[a],
        "rows":[{"expected":{"title":"C"},"pass":false,"covered":false,"reachableFromRoot":false,"matches":[]}]}});
    let (_, _, passed) = super::agent::process_coverage_of(&one_fails, &expected, a).unwrap();
    assert!(!passed);
    // Counts that do not add up, a row that was not asked for, or a pass claimed with a
    // failing row are not recorded.
    let mut wrong_count = one_fails.clone();
    wrong_count["data"]["passCount"] = json!(3);
    assert!(super::agent::process_coverage_of(&wrong_count, &expected, a).is_none());
    let mut foreign = one_fails.clone();
    foreign["data"]["rows"][0]["expected"] = json!({"title":"Z"});
    assert!(super::agent::process_coverage_of(&foreign, &expected, a).is_none());
    let mut claims_pass = one_fails.clone();
    claims_pass["data"]["allPass"] = json!(true);
    assert!(super::agent::process_coverage_of(&claims_pass, &expected, a).is_none());
}

#[test]
fn evidence_recorded_as_the_work_notes_stays_current_when_the_notes_are_saved_again() {
    let store = store();
    let (run, _) = store
        .create_run(PROJECT, "notes-evidence", "m1", "ims-plan-v3", &agent())
        .unwrap();
    let epoch = store.claim(&run.run_id).unwrap();
    let notes = store
        .save_artifact(
            &run.run_id,
            epoch,
            "work-notes",
            "notes",
            "första",
            &json!([]),
        )
        .unwrap();
    store
        .record_plan_evidence(&run.run_id, epoch, "sources", &notes.artifact_id)
        .unwrap();
    store
        .save_artifact(
            &run.run_id,
            epoch,
            "work-notes",
            "notes",
            "andra",
            &json!([]),
        )
        .unwrap();
    let view = store.view(&run.run_id).unwrap().unwrap();
    assert_eq!(view.plan_items[0].status, "done");
}

#[tokio::test]
async fn renamed_repository_cannot_receive_pilot_or_writes_under_an_old_approval() {
    let store = store();
    let (run, _) = store
        .create_run(PROJECT, "rename", "m1", "i1", &agent())
        .unwrap();
    let epoch = store.claim(&run.run_id).unwrap();
    let request = DecisionRequest {
        title: "Pilot i T8".into(),
        summary: "Godkänn".into(),
        repository_id: Some(REPO.into()),
        classes: vec![ToolClass::Create],
        area: None,
        new_repository: None,
        evidence: vec![],
        languages: vec![],
        options: vec![],
    };
    let mut identity = RepositoryIdentity {
        id: REPO.into(),
        name: "T8".into(),
        primary_locale: None,
        secondary_locale: None,
        model_count: Some(82),
        is_empty: false,
    };
    let decision = store
        .request_decision_with_identity(&run.run_id, epoch, &request, Some(&identity), None)
        .unwrap();
    let mut approve = cmd(
        "approve",
        store.view(&run.run_id).unwrap().unwrap().revision,
        CommandKind::Approve,
    );
    approve.decision_id = Some(decision.decision_id);
    let approved = store.command(&run.run_id, &approve).unwrap().run;
    assert_eq!(approved.approved_repository_name.as_deref(), Some("T8"));
    let epoch = store.current_epoch(&run.run_id).unwrap();
    identity.name = "T8-old".into();
    let err = store
        .request_decision_with_identity(&run.run_id, epoch, &request, Some(&identity), None)
        .unwrap_err();
    assert!(err.to_string().contains("different name"));
    let backend = Mock::new(Mode::Ok);
    let outcome = handle(&store, &backend, &run.run_id, epoch)
        .execute(
            "create_process_model",
            args(json!({"repositoryId": REPO})),
            true,
        )
        .await;
    assert!(
        matches!(outcome,Outcome::Refused{reason} if reason.contains("T8") && reason.contains("Serverrepo"))
    );
    assert_eq!(backend.count(), 0);
}

#[test]
fn fresh_target_never_accepts_an_existing_repository_or_inherits_permissions() {
    let store = store();
    let (old, _) = running(&store, REPO);
    let create =
        |name| store.create_run_with_target(PROJECT, "fresh", "m1", "i1", &agent(), Some(name));
    let (run, created) = create(" T8 ").unwrap();
    assert!(created);
    assert_eq!(create("T8").unwrap().0.run_id, run.run_id);
    assert!(matches!(create("T8-old"), Err(StoreError::KeyReused)));
    assert!(create("  ").is_err());
    assert_eq!(run.new_repository_name.as_deref(), Some("T8"));
    assert!(run.repository_id.is_none() && run.mandate.is_none() && run.models.is_empty());
    let epoch = store.claim(&run.run_id).unwrap();
    let mut request = DecisionRequest {
        title: "T8".into(),
        summary: "Skapa".into(),
        repository_id: Some(OTHER.into()),
        classes: vec![],
        area: None,
        new_repository: None,
        evidence: vec![],
        languages: vec![],
        options: vec![],
    };
    assert!(
        store
            .request_decision(&run.run_id, epoch, &request)
            .is_err()
    );
    assert!(store.bind_repository(&run.run_id, epoch, OTHER).is_err());
    request.repository_id = None;
    request.new_repository = Some(NewRepository {
        name: "T8-old".into(),
        primary_locale: "sv_SE".into(),
        secondary_locale: None,
    });
    assert!(
        store
            .request_decision(&run.run_id, epoch, &request)
            .is_err()
    );
    request.new_repository.as_mut().unwrap().name = "T8".into();
    let d = store
        .request_decision(&run.run_id, epoch, &request)
        .unwrap();
    let mut approve = cmd(
        "approve",
        store.view(&run.run_id).unwrap().unwrap().revision,
        CommandKind::Approve,
    );
    approve.decision_id = Some(d.decision_id);
    store.command(&run.run_id, &approve).unwrap();
    let epoch = store.current_epoch(&run.run_id).unwrap();
    store.finish_provision(&run.run_id, epoch, OTHER).unwrap();
    assert!(store.view(&run.run_id).unwrap().unwrap().mandate.is_none());
    request.new_repository = None;
    request.repository_id = Some(REPO.into());
    assert!(
        store
            .request_decision(&run.run_id, epoch, &request)
            .is_err()
    );
    request.repository_id = Some(OTHER.into());
    let identity = RepositoryIdentity {
        id: OTHER.into(),
        name: "T8".into(),
        primary_locale: None,
        secondary_locale: None,
        model_count: Some(0),
        is_empty: true,
    };
    store
        .request_decision_with_identity(&run.run_id, epoch, &request, Some(&identity), None)
        .unwrap();
    assert_eq!(store.reserved_by(REPO).unwrap(), Some(old));
}

fn pilot_review_fixture(key: &str) -> (Arc<Store>, String, DecisionRequest, PendingDecision) {
    pilot_review_fixture_in(key, &[])
}

fn pilot_review_fixture_in(
    key: &str,
    languages: &[&str],
) -> (Arc<Store>, String, DecisionRequest, PendingDecision) {
    let (store, run, epoch) = approved_pilot_in(key, languages);
    store.bind_test_pilot(&run, OTHER);
    store
        .record_model(&run, epoch, OTHER, "Pilot", true)
        .unwrap();
    store.record_model_review(&run, epoch, OTHER, 0, 0).unwrap();
    let mut evidence = vec![];
    for item in ["repository_setup", "pilot_build"] {
        let artifact = store
            .save_artifact(
                &run,
                epoch,
                item,
                "evidence",
                &json!({"pilotModelId":OTHER}).to_string(),
                &json!([]),
            )
            .unwrap();
        store
            .record_plan_evidence(&run, epoch, item, &artifact.artifact_id)
            .unwrap();
        evidence.push(artifact.artifact_id);
    }
    let request = DecisionRequest {
        title: "Pilot".into(),
        summary: "Granska".into(),
        repository_id: Some(REPO.into()),
        evidence,
        area: None,
        new_repository: None,
        classes: vec![],
        languages: vec![],
        options: vec![],
    };
    let pending = store
        .request_decision_with_identity(&run, epoch, &request, None, Some("pilot_review"))
        .unwrap();
    (store, run, request, pending)
}

#[test]
fn a_comment_that_was_not_carried_out_stands_first_in_the_next_question() {
    let (store, run, request, pending) = pilot_review_fixture("unmet-comment");
    let mut change = cmd(
        "comment",
        store.view(&run).unwrap().unwrap().revision,
        CommandKind::RequestChanges,
    );
    change.decision_id = Some(pending.decision_id.clone());
    change.note = Some("Beskrivningarna ska finnas på båda språken".into());
    store.command(&run, &change).unwrap();
    let epoch = store.current_epoch(&run).unwrap();
    let comment = store.unmet_comment(&run, "pilot_review").unwrap().unwrap();
    assert!(!comment.written && !comment.told);
    assert!(
        store
            .unmet_comment(&run, "delivery_review")
            .unwrap()
            .is_none()
    );
    store
        .activity(
            &run,
            epoch,
            "comment.unmet",
            "x",
            json!({"reason":"Verktyget nekade."}),
        )
        .unwrap();
    let again = store
        .request_decision_with_identity(&run, epoch, &request, None, Some("pilot_review"))
        .unwrap();
    assert!(
        again.summary.starts_with(
            "**Din kommentar är inte genomförd.** Inget har ändrats i 2c8 sedan du skrev den. Verktyget nekade.\n\nGodkänner du"
        ),
        "{}",
        again.summary
    );
}

fn approve_review(store: &Store, run: &str, pending: &PendingDecision) {
    let mut command = cmd(
        "approve-review",
        store.view(run).unwrap().unwrap().revision,
        CommandKind::Approve,
    );
    command.decision_id = Some(pending.decision_id.clone());
    store.command(run, &command).unwrap();
}

/// The user's yes to the pilot let the rest be built: no build question follows.
fn assert_build_granted(store: &Store, run: &str, approved: &str) {
    let view = store.view(run).unwrap().unwrap();
    assert!(view.pending_decision.is_none());
    let mandate = view
        .mandate
        .clone()
        .expect("the approved pilot lets the rest be built");
    let granted = store
        .decision_history(run)
        .unwrap()
        .into_iter()
        .find(|d| d["decision"]["decisionId"] == mandate.decision_id.as_str())
        .unwrap();
    assert_eq!(granted["status"], "approved");
    assert_eq!(granted["decision"]["purpose"], "build_write");
    let evidence = store.decision_evidence(run, "build_write").unwrap();
    let content = store.artifact(run, &evidence[0]).unwrap().unwrap().1;
    let record: Value = serde_json::from_str(&content).unwrap();
    assert_eq!(record["pilotReviewDecisionId"], approved);
    assert_eq!(record["decisions"], json!([]));
    let hint = context::next_decision(store, &view).unwrap();
    assert!(!hint.contains("Next decision: build_write"), "{hint}");
}

const MODEL_A: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const MODEL_B: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";

fn build_items(key: &str) -> (Arc<Store>, String, i64) {
    build_items_of(key, "detail")
}

/// As `build_items`, with the first item of the given kind.
fn build_items_of(key: &str, kind: &str) -> (Arc<Store>, String, i64) {
    use store::WorkAction;
    let (store, run, _, pending) = pilot_review_fixture(key);
    approve_review(&store, &run, &pending);
    assert_build_granted(&store, &run, &pending.decision_id);
    let epoch = store.current_epoch(&run).unwrap();
    store
        .seed_work_items(
            &run,
            &[
                json!({"id":"a","name":"Alpha","level":"L1","kind":kind}),
                json!({"id":"b","name":"Beta","level":"L1","kind":"detail"}),
            ],
            None,
        )
        .unwrap();
    store
        .change_work_item(&run, epoch, WorkAction::Next(Some("a")))
        .unwrap();
    store
        .record_model(&run, epoch, MODEL_A, "Alpha", true)
        .unwrap();
    store
        .record_model_review(&run, epoch, MODEL_A, 0, 0)
        .unwrap();
    (store, run, epoch)
}

#[test]
fn the_delivery_refusal_does_not_ask_the_agent_for_evidence_jaine_writes() {
    let (store, run, _) = build_items("own-evidence");
    let refused = store
        .decision_evidence(&run, "delivery_review")
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains("JAIne writes the build and review evidence itself"),
        "{refused}"
    );
    assert!(
        refused.contains("delivery (not recorded): save an artifact"),
        "{refused}"
    );
    assert!(!refused.contains("build (not recorded)"), "{refused}");
    // The final checks still missing are named too, in the same answer.
    let missing = store.delivery_missing(&run);
    assert!(
        missing
            .iter()
            .any(|m| m.contains("verify_process_coverage")),
        "{missing:?}"
    );
}

#[test]
fn a_work_item_keeps_the_model_created_for_it() {
    use store::WorkAction;
    let (store, run, epoch) = build_items("item-model");
    let make = |tool: &str, class: ToolClass, args: Value| store::OpIntent {
        tool: tool.into(),
        class,
        repository_id: REPO.into(),
        target: None,
        args_digest: "digest".into(),
        summary: tool.into(),
        args,
    };
    let created = "0b27715e-7e88-4dd0-befd-14afbcb8c20c";
    let op = store
        .begin_operation(
            &run,
            epoch,
            &make(
                "create_process_model",
                ToolClass::Create,
                json!({"title":"Alpha"}),
            ),
        )
        .unwrap();
    store
        .finish_operation(
            &run,
            &op,
            store::OpResult::Succeeded,
            json!({"createdModelId": created}),
        )
        .unwrap();
    assert_eq!(
        store
            .active_work_item(&run)
            .unwrap()
            .unwrap()
            .model_id
            .as_deref(),
        Some(created)
    );
    // A second model for the same item is refused, with the one to build in.
    let refused = store
        .begin_operation(
            &run,
            epoch,
            &make(
                "create_process_model",
                ToolClass::Create,
                json!({"title":"Alpha igen"}),
            ),
        )
        .unwrap_err();
    assert!(format!("{refused:?}").contains(created), "{refused:?}");
    // And the item cannot be finished with another model, leaving its own behind.
    let Err(finish) = store.change_work_item(
        &run,
        epoch,
        WorkAction::Finish {
            model: MODEL_A,
            explanation: None,
            advance: false,
        },
    ) else {
        panic!("finished with another model");
    };
    let finish = finish.to_string();
    assert!(finish.contains(created), "{finish}");
}

#[test]
fn build_transition_checks_review_and_survives_lost_reply() {
    use store::WorkAction;
    let (store, run, epoch) = build_items("atomic-finish");
    store
        .save_transcript(&run, epoch, "prefix", "old item")
        .unwrap();
    let finish = |model, explanation| {
        store.change_work_item(
            &run,
            epoch,
            WorkAction::Finish {
                model,
                explanation,
                advance: true,
            },
        )
    };
    assert!(finish("unknown", None).is_err());
    store
        .record_model_review(&run, epoch, MODEL_A, 1, 0)
        .unwrap();
    assert!(finish(MODEL_A, None).is_err());
    store
        .record_model_review(&run, epoch, MODEL_A, 0, 1)
        .unwrap();
    assert!(finish(MODEL_A, None).is_err());
    assert_eq!(
        store.transcript(&run, "prefix").unwrap().as_deref(),
        Some("old item")
    );
    let change = finish(MODEL_A, Some("The warning is a documented proper name.")).unwrap();
    assert!(change.restart && change.remaining);
    assert_eq!(change.active.unwrap().id, "b");
    assert!(store.transcript(&run, "prefix").unwrap().is_none());
    assert!(
        store
            .view(&run)
            .unwrap()
            .unwrap()
            .step
            .unwrap()
            .contains("Beta")
    );
    assert!(finish(MODEL_A, Some("The warning is a documented proper name.")).is_err());
    let resumed = store
        .change_work_item(&run, epoch, WorkAction::Next(None))
        .unwrap();
    assert!(!resumed.restart);
    assert_eq!(resumed.active.unwrap().id, "b");
    store
        .record_model(&run, epoch, MODEL_B, "Beta", true)
        .unwrap();
    store
        .record_model_review(&run, epoch, MODEL_B, 0, 0)
        .unwrap();
    let last = finish(MODEL_B, None).unwrap();
    assert!(!last.remaining && !last.restart && last.active.is_none());
    assert!(finish(MODEL_B, None).is_err());
}

#[test]
fn build_transition_stops_at_worker_and_write_boundaries() {
    use store::WorkAction;
    let (store, run, epoch) = build_items("stop-finish");
    let finish = |epoch| {
        store.change_work_item(
            &run,
            epoch,
            WorkAction::Finish {
                model: MODEL_A,
                explanation: None,
                advance: true,
            },
        )
    };
    assert!(finish(epoch - 1).is_err());
    let op = store
        .begin_operation(
            &run,
            epoch,
            &store::OpIntent {
                tool: "create_process_model".into(),
                class: ToolClass::Create,
                repository_id: REPO.into(),
                target: None,
                args_digest: "d".into(),
                summary: "create".into(),
                args: json!({"title":"model"}),
            },
        )
        .unwrap();
    assert!(finish(epoch).is_err());
    store
        .finish_operation(&run, &op, store::OpResult::Unknown, json!({}))
        .unwrap();
    assert!(finish(epoch).is_err());
    assert_eq!(store.active_work_item(&run).unwrap().unwrap().id, "a");

    let (store, run, epoch) = build_items("stopped-finish");
    store
        .command(&run, &cmd("stop", 0, CommandKind::Stop))
        .unwrap();
    assert!(
        store
            .change_work_item(
                &run,
                epoch,
                WorkAction::Finish {
                    model: MODEL_A,
                    explanation: None,
                    advance: true
                }
            )
            .is_err()
    );
    assert_eq!(store.active_work_item(&run).unwrap().unwrap().id, "a");

    let (store, run, _, _) = pilot_review_fixture("pending-finish");
    assert!(
        store
            .change_work_item(
                &run,
                store.current_epoch(&run).unwrap(),
                WorkAction::Next(None)
            )
            .is_err()
    );
}

#[test]
fn multiple_calls_leave_selection_to_the_explicit_next_call() {
    use store::WorkAction;
    let (store, run, epoch) = build_items("multiple-finish");
    let result = store
        .change_work_item(
            &run,
            epoch,
            WorkAction::Finish {
                model: MODEL_A,
                explanation: None,
                advance: false,
            },
        )
        .unwrap();
    assert!(result.remaining && !result.restart && result.active.is_none());
    assert!(store.active_work_item(&run).unwrap().is_none());
    let next = store
        .change_work_item(&run, epoch, WorkAction::Next(Some("b")))
        .unwrap();
    assert!(next.restart);
}

#[test]
fn build_brief_keeps_shared_sections_before_item_state() {
    let (store, run, _, pending) = pilot_review_fixture_in("brief-order", &["sv_SE", "en_US"]);
    let ctx = super::agent::AgentContext {
        mission_text: "Bygg flöden".into(),
        sources: vec![],
        manifest_summary: "Källor".into(),
        tools: vec![],
    };
    let render = |mode, repo: &str| {
        context::brief(
            &store,
            &store.view(&run).unwrap().unwrap(),
            &ctx,
            mode,
            repo,
        )
    };
    let pilot = render(engine::Mode::Fresh, "");
    assert_eq!(pilot[1].0, "sourceRegistry");
    assert!(
        !pilot
            .iter()
            .any(|(id, _)| matches!(*id, "repositoryContext" | "workRegister" | "modelRegistry"))
    );
    approve_review(&store, &run, &pending);
    assert_build_granted(&store, &run, &pending.decision_id);
    store
        .seed_work_items(
            &run,
            &[
                json!({"id":"map","name":"Root","level":"L0","kind":"flow"}),
                json!({"id":"sales","name":"Sälja","level":"L1","kind":"detail","parent":"map"}),
            ],
            None,
        )
        .unwrap();
    let before = render(engine::Mode::Continue, "Repo");
    store.start_work_item(&run, None).unwrap().unwrap();
    for (mode, tail) in [
        (engine::Mode::Fresh, "Start the work."),
        (engine::Mode::Continue, "Continue from the state above."),
        (engine::Mode::Reconcile, "# Reconcile first"),
    ] {
        let parts = render(mode, "Repo");
        assert_eq!(parts, render(mode, "Repo"));
        let ids: Vec<_> = parts.iter().map(|p| p.0).collect();
        let pos = |id| ids.iter().position(|v| *v == id).unwrap();
        assert_eq!(
            &parts[..pos("workRegister")],
            &before[..pos("workRegister")]
        );
        assert_ne!(parts[pos("workRegister")], before[pos("workRegister")]);
        assert_eq!(pos("decidedLanguages"), 1);
        assert!(parts[1].1.contains("sv_SE, en_US"));
        assert!(pos("artifactRegistry") < pos("workRegister"));
        assert!(pos("workRegister") < pos("sourceRegistry"));
        assert!(pos("sourceRegistry") < pos("modelRegistry"));
        assert_eq!(ids.last(), Some(&"phaseInstructions"));
        assert!(parts.last().unwrap().1.contains(tail));
        for id in &ids {
            assert_eq!(ids.iter().filter(|v| *v == id).count(), 1);
        }
        let text = context::joined(&parts);
        for marker in [
            "# Assignment",
            "# Sources",
            "# Run state",
            "# Target repository",
            "# Decisions and comments",
            "# Work plan",
            "Artifacts (read",
            "Models recorded:",
            "- Huvudprocesskarta (map,",
            "- Sälja (sales,",
            "Active: Sälja",
            "Work on this item only.",
        ] {
            assert_eq!(text.matches(marker).count(), 1, "{marker}");
        }
        assert!(text.find("- Huvudprocesskarta (map,") < text.find("- Sälja (sales,"));
    }
}

#[test]
fn unchanged_pilot_is_approved_once_and_lets_the_rest_be_built() {
    let (store, run, mut request, pending) = pilot_review_fixture("auto-review");
    approve_review(&store, &run, &pending);
    request.evidence.push(pending.decision_id.clone());
    let err = store
        .request_decision_with_identity(
            &run,
            store.current_epoch(&run).unwrap(),
            &request,
            None,
            Some("pilot_review"),
        )
        .unwrap_err();
    assert!(err.to_string().contains("already approved"), "{err}");
    assert_build_granted(&store, &run, &pending.decision_id);
}

#[test]
fn revised_pilot_needs_a_new_decision_and_a_matching_record() {
    // A comment leaves the approved pilot waiting for its documentation, and so without a build.
    let (store, run, mut request, first) = pilot_review_fixture("revision");
    store
        .post_message(&run, "comment", "Tydligare roller")
        .unwrap();
    let message = store.take_messages(&run).unwrap()[0].0;
    approve_review(&store, &run, &first);
    assert!(store.mandate(&run).unwrap().is_none());
    let epoch = store.current_epoch(&run).unwrap();
    let revised = store
        .save_artifact(
            &run,
            epoch,
            "pilot_build",
            "evidence",
            &json!({"pilotModelId":OTHER,"revision":2}).to_string(),
            &json!([]),
        )
        .unwrap();
    store
        .record_plan_evidence(&run, epoch, "pilot_build", &revised.artifact_id)
        .unwrap();
    assert!(
        context::next_decision(&store, &store.view(&run).unwrap().unwrap())
            .unwrap()
            .starts_with("Next decision: pilot_review")
    );
    request.evidence[1] = revised.artifact_id.clone();
    let second = store
        .request_decision_with_identity(&run, epoch, &request, None, Some("pilot_review"))
        .unwrap();
    let mut approve = cmd(
        "approve-revision",
        store.view(&run).unwrap().unwrap().revision,
        CommandKind::Approve,
    );
    approve.decision_id = Some(second.decision_id.clone());
    store.command(&run, &approve).unwrap();
    let hint = context::next_decision(&store, &store.view(&run).unwrap().unwrap()).unwrap();
    assert!(hint.contains("Do not ask for build_write"), "{hint}");
    // A record of the first review does not hold for the revised pilot.
    let epoch = store.current_epoch(&run).unwrap();
    let record = |review: &str, pilot: &str| {
        let artifact = store
            .save_artifact(&run, epoch, "pilot-approval", "decision", &json!({"pilotBuildArtifactId":pilot,"pilotReviewDecisionId":review,
                "feedbackDecisionIds":[],"feedbackMessageSeqs":[message],
                "decisions":[{"id":"roles","description":"Tydligare roller","appliesTo":"all","feedbackDecisionIds":[],"feedbackMessageSeqs":[message]}]}).to_string(), &json!([]))
            .unwrap();
        store
            .record_plan_evidence(&run, epoch, "pilot_approval", &artifact.artifact_id)
            .unwrap();
    };
    record(&first.decision_id, "stale-pilot");
    assert!(store.mandate(&run).unwrap().is_none());
    record(&second.decision_id, &revised.artifact_id);
    let mandate = store
        .mandate(&run)
        .unwrap()
        .expect("the documented pilot lets the rest be built");
    assert!(store.decision_history(&run).unwrap().iter().any(|d| {
        d["decision"]["decisionId"] == mandate.decision_id.as_str()
            && d["decision"]["purpose"] == "build_write"
    }));
}

#[test]
fn pilot_comments_need_documentation_even_if_the_user_approved() {
    let (store, run, _, pending) = pilot_review_fixture("comment-review");
    store
        .post_message(&run, "comment", "Gäller även övriga processer")
        .unwrap();
    approve_review(&store, &run, &pending);
    assert!(store.decision_evidence(&run, "build_write").is_err());
    let hint = context::next_decision(&store, &store.view(&run).unwrap().unwrap()).unwrap();
    assert!(hint.contains("documenting feedback"));
}

#[test]
fn legacy_duplicate_is_retired_at_start_or_resume_but_the_first_request_survives() {
    for stop in [false, true] {
        let (store, run, _, pending) = pilot_review_fixture("legacy-repeat");
        store.recover_on_start().unwrap();
        assert_eq!(
            store
                .view(&run)
                .unwrap()
                .unwrap()
                .pending_decision
                .unwrap()
                .decision_id,
            pending.decision_id
        );
        approve_review(&store, &run, &pending);
        store.simulate_pending_repeat(&run, "pilot_review");
        if stop {
            store
                .command(&run, &cmd("stop", 0, CommandKind::Stop))
                .unwrap();
        }
        store.recover_on_start().unwrap();
        let view = store.view(&run).unwrap().unwrap();
        assert_eq!(view.state, RunState::Stopped);
        store
            .command(&run, &cmd("resume", view.revision, CommandKind::Resume))
            .unwrap();
        store
            .finish_reconcile(&run, store.current_epoch(&run).unwrap())
            .unwrap();
        assert_build_granted(&store, &run, &pending.decision_id);
    }
}
#[test]
fn active_build_survives_repeated_requests_and_legacy_pilot_write() {
    let (store, run, _, first) = pilot_review_fixture("phase-order");
    approve_review(&store, &run, &first);
    assert_build_granted(&store, &run, &first.decision_id);
    let before = store.mandate(&run).unwrap().unwrap();
    for purpose in ["pilot_write", "build_write"] {
        let request = DecisionRequest {
            title: "Another item".into(),
            summary: "Create model".into(),
            repository_id: Some(REPO.into()),
            evidence: store.decision_evidence(&run, purpose).unwrap(),
            area: Some("Next item".into()),
            new_repository: None,
            classes: vec![ToolClass::Create],
            languages: vec![],
            options: vec![],
        };
        let err = store
            .request_decision_with_identity(
                &run,
                store.current_epoch(&run).unwrap(),
                &request,
                None,
                Some(purpose),
            )
            .unwrap_err();
        assert!(
            err.to_string().contains(if purpose == "pilot_write" {
                "Never request pilot_write"
            } else {
                "already covers"
            }),
            "{err}"
        );
        let view = store.view(&run).unwrap().unwrap();
        assert_eq!(view.state, RunState::Running);
        assert!(view.pending_decision.is_none());
        assert_eq!(view.mandate.as_ref(), Some(&before));
        store.simulate_pending_repeat(&run, purpose);
        let pending = store.view(&run).unwrap().unwrap();
        let mut stale = cmd(
            "cannot-approve-duplicate",
            pending.revision,
            CommandKind::Approve,
        );
        stale.decision_id = Some(pending.pending_decision.unwrap().decision_id);
        assert!(store.command(&run, &stale).is_err());
        if purpose == "build_write" {
            store
                .command(&run, &cmd("stop-build", 0, CommandKind::Stop))
                .unwrap();
        }
        store.recover_on_start().unwrap();
        let stopped = store.view(&run).unwrap().unwrap();
        assert_eq!(stopped.state, RunState::Stopped);
        store
            .command(&run, &cmd(purpose, stopped.revision, CommandKind::Resume))
            .unwrap();
        let resumed = store
            .finish_reconcile(&run, store.current_epoch(&run).unwrap())
            .unwrap();
        assert_eq!(resumed.mandate.as_ref(), Some(&before));
        assert!(resumed.pending_decision.is_none());
        assert!(
            context::next_decision(&store, &resumed)
                .unwrap()
                .contains("Continue the active work item")
        );
    }
}

/// Answers like modelM8 for the name check: a title with Manager is not Swedish.
struct NamingRules {
    checked: std::sync::Mutex<Vec<Value>>,
}

impl Backend for NamingRules {
    async fn call(&self, tool: &str, args: Value) -> Result<Value, BackendError> {
        match tool {
            "list_repositories" => Ok(json!({"data":[{"uuid":REPO,"name":"Serverrepo"}]})),
            "list_languages" => Ok(json!({"data":[
                {"uuid":"language-sv","locale":"sv_SE","defaultLanguage":true},
                {"uuid":"language-en","locale":"en_GB"}]})),
            "check_titles" => {
                self.checked.lock().unwrap().push(args.clone());
                let swedish = args["language"]
                    .as_str()
                    .is_some_and(|l| l.starts_with("sv"));
                let issues: Vec<Value> = args["titles"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|t| swedish && t["title"].as_str().is_some_and(|t| t.contains("Manager")))
                    .map(|t| json!({"title": t["title"], "objectType": t["objectType"], "rule": "title-language", "hint": "Looks en (manager), the model is sv."}))
                    .collect();
                Ok(json!({"ok": issues.is_empty(), "checked": 1, "issues": issues}))
            }
            _ => Ok(json!({"ok": true})),
        }
    }
}

#[tokio::test]
async fn a_name_that_breaks_the_rules_is_not_written() {
    let (store, run, epoch) = approved_pilot_in("names-checked", &["sv_SE", "en_GB"]);
    let backend = NamingRules {
        checked: std::sync::Mutex::new(Vec::new()),
    };
    let h = gate::RunHandle {
        store: &store,
        backend: &backend,
        run_id: &run,
        epoch,
        call_timeout: Duration::from_secs(5),
    };
    let refused = h
        .execute(
            "set_activity_performer",
            args(json!({"modelId": OTHER, "performerTitle": "Account Manager"})),
            true,
        )
        .await;
    let Outcome::Refused { reason } = &refused else {
        panic!("{refused:?}")
    };
    assert!(reason.contains("\"Account Manager\""), "{reason}");
    assert!(reason.contains("(in sv_SE)"), "{reason}");
    // A product keeps its name, and a name in the other language is checked in that one.
    let kept = h
        .execute(
            "set_activity_used_by",
            args(json!({"modelId": OTHER, "usedByTitle": "Manager Portal"})),
            true,
        )
        .await;
    assert!(
        !kept
            .for_model("set_activity_used_by")
            .contains("naming rules"),
        "{kept:?}"
    );
    let english = h
        .execute(
            "update_titles",
            args(json!({"modelId": OTHER, "title": "Manage sales", "languageId": "language-en"})),
            true,
        )
        .await;
    assert!(
        !english.for_model("update_titles").contains("naming rules"),
        "{english:?}"
    );
    let checked = backend.checked.lock().unwrap();
    assert_eq!(checked.len(), 3);
    assert_eq!(checked[2]["language"], "en_GB");
    assert_eq!(
        store
            .view(&run)
            .unwrap()
            .unwrap()
            .unresolved_operations
            .len(),
        0
    );
}

fn created_in_2c8(store: &Store, run: &str, epoch: i64, model: &str, title: &str) {
    let intent = store::OpIntent {
        tool: "create_process_model".into(),
        class: ToolClass::Create,
        repository_id: REPO.into(),
        target: None,
        args_digest: title.into(),
        summary: title.into(),
        args: json!({"title": title}),
    };
    let op = store.begin_operation(run, epoch, &intent).unwrap();
    store
        .finish_operation(
            run,
            &op,
            store::OpResult::Succeeded,
            json!({"createdModelId": model}),
        )
        .unwrap();
}

#[test]
fn running_the_build_again_keeps_the_pilot_and_removes_what_was_built_after_it() {
    let (store, run, epoch) = build_items("redo-build");
    created_in_2c8(&store, &run, epoch, MODEL_B, "Beta");
    assert!(
        store.redo(&run, "build", None).is_err(),
        "a working run is stopped first"
    );
    store.block(&run, epoch, "stopp", json!({})).unwrap();
    let record = store.phase_record(&run, "build").unwrap();
    assert!(record.blocked.is_none(), "{:?}", record.blocked);
    assert!(record.models.iter().any(|(id, _)| id == MODEL_B));
    store.redo(&run, "build", None).unwrap();
    let view = store.view(&run).unwrap().unwrap();
    assert_eq!(view.state, RunState::Queued);
    assert!(view.mandate.is_some());
    assert!(store.work_items(&run).unwrap().is_empty());
    assert!(
        store
            .pending_deletes(&run)
            .unwrap()
            .iter()
            .any(|(id, _)| id == MODEL_B)
    );
    let phases = view.phases.iter().map(|p| p.status.as_str());
    assert_eq!(
        phases.collect::<Vec<_>>(),
        ["done", "done", "current", "waiting"]
    );
    store.deleted(&run, MODEL_B).unwrap();
    assert!(store.pending_deletes(&run).unwrap().is_empty());
}

#[test]
fn running_the_pilot_again_keeps_the_preparation_and_grants_the_pilot_anew() {
    let (store, run, epoch) = approved_pilot("redo-pilot");
    store.block(&run, epoch, "stopp", json!({})).unwrap();
    let shown = store.phase_record(&run, "preparation").unwrap();
    assert!(!shown.decisions.is_empty() && shown.new_run);
    store.redo(&run, "pilot_review", None).unwrap();
    let view = store.view(&run).unwrap().unwrap();
    assert_eq!(view.state, RunState::Queued);
    assert!(pilot_mandate(&store, &run).is_some());
    assert!(store.pending_deletes(&run).unwrap().is_empty());
}

#[test]
fn the_pilot_step_can_be_run_again_in_a_new_repository() {
    let (store, run, epoch) = approved_pilot("redo-repository");
    // A real preparation decision names the languages; the helper's does not.
    store
        .tx(|tx| {
            tx.execute(
                "INSERT INTO run_languages (run_id, languages) VALUES (?1, '[\"sv_SE\",\"en_GB\"]')",
                [&run],
            )?;
            Ok(())
        })
        .unwrap();
    store.block(&run, epoch, "stopp", json!({})).unwrap();
    assert!(store.phase_record(&run, "pilot_review").unwrap().may_rename);
    store.redo(&run, "pilot_review", Some("Nytt repo")).unwrap();
    let view = store.view(&run).unwrap().unwrap();
    assert!(view.repository_id.is_none() && view.mandate.is_none());
    assert_eq!(view.new_repository_name.as_deref(), Some("Nytt repo"));
    assert!(store.pending_deletes(&run).unwrap().is_empty());
    let (request, sent) = store.pending_provision(&run).unwrap().unwrap();
    assert!(request.name == "Nytt repo" && !sent);
    // Once the repository is made, the pilot may be built in it without another question.
    let epoch = store.claim(&run).unwrap();
    store.finish_provision(&run, epoch, MODEL_B).unwrap();
    let view = store.view(&run).unwrap().unwrap();
    assert_eq!(view.repository_id.as_deref(), Some(MODEL_B));
    assert!(pilot_mandate(&store, &run).is_some());
}

#[test]
fn running_the_first_step_again_starts_a_new_run_and_leaves_the_old_one() {
    let (store, run, epoch) = approved_pilot("redo-start");
    store.block(&run, epoch, "stopp", json!({})).unwrap();
    let before = store.view(&run).unwrap().unwrap();
    let fresh = store
        .redo_from_start(&run, Some("Nytt försök"), false)
        .unwrap();
    assert_ne!(fresh, run);
    let view = store.view(&fresh).unwrap().unwrap();
    assert_eq!(view.state, RunState::Queued);
    assert_eq!(view.source_manifest_id, before.source_manifest_id);
    assert!(view.pending_decision.is_none() && view.repository_id.is_none());
    assert_eq!(store.view(&run).unwrap().unwrap().state, before.state);
    assert!(store.pending_deletes(&run).unwrap().is_empty());
}
