//! A, B and the HTTP surface together: a real source manifest, the real source adapter,
//! a scripted model and a mocked 2c8.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use uuid::Uuid;

use super::agent::{self, Drive, Sources};
use super::engine::{AgentFactory, BoxFuture, Job};
use super::sources_adapter::Adapter;
use super::tests::agent_loop::Provider;
use super::tests::{Mock, Mode};

struct Factory {
    provider: Arc<Provider>,
    backend: Arc<Mock>,
    sources: Arc<dyn Sources>,
    heard: Arc<Mutex<Vec<String>>>,
}

impl AgentFactory for Factory {
    fn start(&self, job: Job) -> BoxFuture {
        let (provider, backend, sources, heard) = (
            self.provider.clone(),
            self.backend.clone(),
            self.sources.clone(),
            self.heard.clone(),
        );
        Box::pin(async move {
            let catalogue = json!([{"type": "function", "function": {"name": "find_models", "parameters": {"properties": {"repositoryId": {}}}}}]);
            let data = job.data.clone();
            agent::drive(Drive {
                provider: &*provider,
                backend: &*backend,
                store: &job.store,
                sources: &sources,
                data: &data,
                job: &job,
                modelm8_tools: &catalogue,
                method: Default::default(),
                call_timeout: Duration::from_secs(2),
                inference_policy: Default::default(),
            })
            .await;
            *heard.lock().unwrap() = provider.seen.lock().unwrap().clone();
        })
    }
}

#[tokio::test]
async fn the_agent_reads_a_passage_after_the_old_extract_limit_and_goes_on_without_asking() {
    let root = std::fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("ims-int-{}", Uuid::new_v4()));
    let data = root.join("Data");
    let folder = root.join("uppdrag");
    std::fs::create_dir_all(&folder).unwrap();
    let passage = "Slutlig pilot: Sälj. Språk: svenska och engelska. Handoff till Support.";
    std::fs::write(
        folder.join("uppdrag.txt"),
        format!("{}{}", "Bakgrund. ".repeat(8_000), passage),
    )
    .unwrap();

    let engine = crate::ims_run::engine::for_data(&data).unwrap();
    let backend = Arc::new(Mock::new(Mode::Ok));
    let heard = Arc::new(Mutex::new(vec![]));
    let sources: Arc<dyn Sources> = Arc::new(Adapter);
    let router = crate::router_with_project_data(
        crate::integration_tests::test_config("http://127.0.0.1:1", 5000, true, 1),
        Some(data.clone()),
    );
    let agent_server = crate::integration_tests::serve(router).await;
    let client = reqwest::Client::new();
    let project: Value = client
        .post(format!("{}/v1/projects", agent_server.url))
        .bearer_auth("test-token")
        .json(&json!({"name": "IMS"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let project_id = project["id"].as_str().unwrap().to_owned();
    let manifest = crate::simple_web::ims_sources::create_manifest(
        &data,
        Uuid::parse_str(&project_id).unwrap(),
        "Bygg ett IMS enligt bilagorna.".into(),
        folder.to_str().unwrap(),
    )
    .unwrap();
    let source_id = manifest.sources[0].source_id.to_string();
    assert_eq!(manifest.sources[0].status, "readable");

    let provider = Arc::new(Provider::new(vec![
        vec![("ims_source_list", json!({}))],
        vec![("ims_source_search", json!({"query": "Slutlig pilot"}))],
        vec![(
            "ims_source_read",
            json!({"sourceId": source_id, "offset": 72_000}),
        )],
        vec![(
            "ims_source_read",
            json!({"sourceId": source_id, "offset": 80_000}),
        )],
        vec![
            (
                "ims_save_artifact",
                json!({"name": "work-notes", "kind": "notes", "content": "Pilot Sälj, språk sv+en, handoff Support (källa uppdrag.txt)", "sourceRefs": [source_id]}),
            ),
            (
                "ims_request_decision",
                json!({"title": "Granska underlaget", "summary": "Pilot, språk och handoff står i uppdraget."}),
            ),
        ],
    ]));
    engine.set_factory(Arc::new(Factory {
        provider: provider.clone(),
        backend: backend.clone(),
        sources,
        heard: heard.clone(),
    }));

    let created: Value = client
        .post(format!("{}/v1/ims/runs", agent_server.url))
        .bearer_auth("test-token")
        .json(&json!({"projectId": project_id, "idempotencyKey": "k1", "sourceManifestId": manifest.manifest_id.to_string(), "provider": "ollama", "model": "test"}))
        .send().await.unwrap().json().await.unwrap();
    let run = created["runId"].as_str().unwrap().to_owned();
    let mut view = Value::Null;
    for _ in 0..200 {
        view = client
            .get(format!("{}/v1/ims/runs/{run}", agent_server.url))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if view["state"] == "waitingForDecision" || view["state"] == "blocked" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(view["state"], "waitingForDecision", "{view}");
    assert_eq!(
        backend.calls.lock().unwrap().len(),
        0,
        "no write, no 2c8 call before approval"
    );
    let heard = heard.lock().unwrap().join("\n");
    assert!(
        heard.contains(passage),
        "the agent did not read the passage beyond the old extract limit"
    );
    assert!(
        !heard.contains("\"error\""),
        "a tool answered with an error"
    );
    let notes = view["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == "work-notes")
        .unwrap();
    let saved: Value = client
        .get(format!(
            "{}/v1/ims/runs/{run}/artifacts/{}",
            agent_server.url,
            notes["artifactId"].as_str().unwrap()
        ))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        saved["sourceRefs"][0], source_id,
        "the artifact keeps its source identity"
    );
    let _ = std::fs::remove_dir_all(root);
}

/// One real worker with a local model and a real modelM8, without a 2c8 behind it:
/// shows what the requests actually cost. Run alone, with no other use of Ollama.
#[tokio::test]
#[ignore = "requires JAINE_TEST_OLLAMA_MODEL, JAINE_TEST_MODELM8_COMMAND and TWO_C8_* for modelM8"]
async fn live_prepare_phase_with_ollama_and_modelm8() {
    use super::agent::{AgentContext, ProviderAgent, Sources};
    use super::engine::{AgentFactory, Cancel, Job, Mode};
    use super::store::Store;

    // With JAINE_TEST_LONG set there are many long sources, so that the history is reduced.
    fn long() -> bool {
        std::env::var_os("JAINE_TEST_LONG").is_some()
    }
    fn source_id(number: usize) -> String {
        format!("11111111-1111-4111-8111-{number:012}")
    }

    struct Mission;
    impl Sources for Mission {
        fn context(&self, _: &std::path::Path, _: &str, _: &str) -> Result<AgentContext, String> {
            let (mission, listed) = if long() {
                (
                    "Läs först rutin-1 till rutin-4 och spara en utförlig anteckning (minst 2000 tecken) i underlaget sources-inventory. Läs sedan rutin-5 till rutin-14, en i taget. Spara sist underlaget preparation med en rad per källa, rutin-1 till rutin-14.",
                    (1..=14)
                        .map(|n| {
                            format!(
                                "- rutin-{n}.txt (sourceId {}; readable; 16000 tecken)\n",
                                source_id(n)
                            )
                        })
                        .collect::<String>(),
                )
            } else {
                (
                    "Bygg ett litet ledningssystem för ett konsultbolag. Börja med att inventera källorna.",
                    format!(
                        "- uppdrag.txt (sourceId {}; readable; 200 tecken)\n",
                        source_id(1)
                    ),
                )
            };
            Ok(AgentContext {
                mission_text: mission.into(),
                sources: vec![],
                manifest_summary: listed,
                tools: vec![
                    serde_json::json!({"type": "function", "function": {"name": "ims_source_read", "description": "Read a source", "parameters": {"type": "object", "properties": {"sourceId": {"type": "string"}}}}}),
                ],
            })
        }
        fn call(
            &self,
            _: &std::path::Path,
            _: &str,
            _: &str,
            _: &str,
            args: serde_json::Map<String, serde_json::Value>,
        ) -> Result<String, String> {
            if long() {
                let id = args
                    .get("sourceId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let number: usize = id
                    .rsplit('-')
                    .next()
                    .and_then(|n| n.parse().ok())
                    .ok_or("unknown source")?;
                let text = format!("Rutin {number}. Ansvarig: roll {number}. ")
                    + &"Arbetet planeras, utförs, följs upp och dokumenteras enligt rutinen. "
                        .repeat(220);
                return Ok(json!({"sourceId": id, "name": format!("rutin-{number}.txt"), "offset": 0, "text": text, "hasMore": false}).to_string());
            }
            Ok("Processer: sälja uppdrag, leverera uppdrag, fakturera. Säljaren äger säljprocessen.".into())
        }
        fn verify(&self, _: &std::path::Path, _: &str, _: &str) -> Result<(), String> {
            Ok(())
        }
    }

    let model = std::env::var("JAINE_TEST_OLLAMA_MODEL").unwrap();
    let command = std::path::PathBuf::from(std::env::var_os("JAINE_TEST_MODELM8_COMMAND").unwrap());
    let process = Arc::new(
        crate::mcp::StdioManager::start(&command, 60_000)
            .await
            .unwrap(),
    );
    let config = crate::config::Config {
        port: 0,
        agent_token: "synthetic".into(),
        cors_origin: None,
        modelm8_url: String::new(),
        modelm8_command: Some(command),
        modelm8_process: Some(process.clone()),
        mcp_timeout_ms: 60_000,
        ollama_base_url: "http://127.0.0.1:11434".into(),
        ollama_model: model.clone(),
        ollama_timeout_ms: 600_000,
        use_llm: true,
        max_tool_rounds: 1,
        source_grounded: false,
        copilot: None,
        logins: Default::default(),
    };
    let store = Arc::new(Store::open_memory());
    let choice = super::AgentChoice {
        provider: "ollama".into(),
        model,
        reasoning_effort: None,
        reasoning_by_phase: Default::default(),
    };
    let (view, _) = store
        .create_run(
            "22222222-2222-4222-8222-222222222222",
            "live",
            "33333333-3333-4333-8333-333333333333",
            "ims-plan-v3",
            &choice,
        )
        .unwrap();
    let mut epoch = store.claim(&view.run_id).unwrap();
    // With JAINE_TEST_PILOT set, the run starts with an approved pilot mandate.
    let mut mode = Mode::Fresh;
    if std::env::var_os("JAINE_TEST_PILOT").is_some() {
        let run = view.run_id.as_str();
        let evidence = |epoch: i64, item: &str, content: &str| {
            let saved = store
                .save_artifact(run, epoch, item, "analysis", content, &json!([]))
                .unwrap();
            store
                .record_plan_evidence(run, epoch, item, &saved.artifact_id)
                .unwrap();
            saved.artifact_id
        };
        let approve = |decision: super::DecisionRequest, purpose: &str| {
            let epoch = store.current_epoch(run).unwrap();
            store
                .request_decision_with_identity(run, epoch, &decision, None, Some(purpose))
                .unwrap();
            let waiting = store.view(run).unwrap().unwrap();
            store
                .command(
                    run,
                    &super::Command {
                        idempotency_key: purpose.into(),
                        expected_revision: waiting.revision,
                        command: super::CommandKind::Approve,
                        decision_id: waiting.pending_decision.map(|d| d.decision_id),
                        repository_id: None,
                        checkpoint_id: None,
                        note: None,
                    },
                )
                .unwrap();
        };
        let prepared: Vec<String> = ["sources", "register", "preparation"]
            .iter()
            .map(|item| evidence(epoch, item, "klart"))
            .collect();
        approve(
            super::DecisionRequest {
                title: "Underlag".into(),
                summary: "Granska".into(),
                evidence: prepared,
                repository_id: None,
                classes: vec![],
                area: None,
                new_repository: None,
                languages: vec![],
                options: Vec::new(),
            },
            "preparation_review",
        );
        epoch = store.current_epoch(run).unwrap();
        let design = vec![
            evidence(epoch, "design", "Säljprocess"),
            evidence(epoch, "pilot_scope", r#"{"pilotTitle":"Sälja uppdrag"}"#),
        ];
        approve(
            super::DecisionRequest {
                title: "Pilot".into(),
                summary: "Bygg piloten Sälja uppdrag".into(),
                evidence: design,
                repository_id: Some("44444444-4444-4444-8444-444444444444".into()),
                classes: vec![super::ToolClass::Create, super::ToolClass::Modify],
                area: None,
                new_repository: None,
                languages: vec![],
                options: Vec::new(),
            },
            "pilot_write",
        );
        epoch = store.current_epoch(run).unwrap();
        mode = Mode::Continue;
    }
    let cancel = Arc::new(Cancel::default());
    let job = Job {
        store: store.clone(),
        data: std::env::temp_dir(),
        run_id: view.run_id.clone(),
        epoch,
        mode,
        cancel: cancel.clone(),
    };
    let agent = ProviderAgent {
        config,
        sources: Arc::new(Mission),
    };
    let worker = tokio::spawn(agent.start(job));
    let run = view.run_id.clone();
    let calls = if long() { 24 } else { 4 };
    for _ in 0..600 {
        let events = store.events_after(&run, 0, 1000).unwrap().events;
        if worker.is_finished()
            || events
                .iter()
                .filter(|e| e.kind == "provider.finished")
                .count()
                >= calls
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
    cancel.cancel();
    let _ = worker.await;
    println!("sources read: {}", store.sources_read(&run).unwrap().len());
    for name in ["preparation", "work-notes"] {
        if let Some((_, content)) = store.artifact_by_name(&run, name).unwrap() {
            println!(
                "artifact {name}: {} bytes: {}",
                content.len(),
                content.chars().take(900).collect::<String>()
            );
        }
    }
    for event in store.events_after(&run, 0, 1000).unwrap().events {
        let data = &event.data;
        if !data["context"]["reduction"].is_null() && event.kind == "provider.finished" {
            println!("reduction: {}", data["context"]["reduction"]);
        }
        match event.kind.as_str() {
            "provider.finished" => println!(
                "call: outcome={} tools={} toolBytes={} systemBytes={} briefBytes={} input={} cached={} output={} truncated={} estimateError={} budget={}",
                data["outcome"],
                data["context"]["toolCount"],
                data["context"]["toolSchemaBytes"],
                data["context"]["systemPromptBytes"],
                data["context"]["userBriefBytes"],
                data["providerReported"]["inputTokens"],
                data["providerReported"]["cachedInputTokens"],
                data["providerReported"]["outputTokens"],
                data["outputTruncated"],
                data["estimateErrorPercent"],
                data["context"]["budget"],
            ),
            "tool.completed" => println!(
                "tool: {} ok={} {}",
                data["toolName"],
                data["ok"],
                data["error"].as_str().unwrap_or("")
            ),
            _ => println!("{}: {}", event.kind, event.message),
        }
        if let Some(parts) = data["context"]["systemParts"].as_array() {
            println!(
                "system parts: {}",
                parts
                    .iter()
                    .map(|p| format!("{}={}", p["id"], p["bytes"]))
                    .collect::<Vec<_>>()
                    .join(" ")
            );
        }
    }
    process.close().await.unwrap();
}

#[tokio::test]
async fn structured_proposal_checks_the_frozen_source_text() {
    let root = std::fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("ims-proposal-{}", Uuid::new_v4()));
    let data = root.join("Data");
    let folder = root.join("documents");
    std::fs::create_dir_all(&folder).unwrap();
    let mut p = super::proposal::cases()["valid"].clone();
    let quote = p["sources"][0]["quote"].as_str().unwrap().to_owned();
    std::fs::write(folder.join("policy.txt"), format!("Hej! {quote}")).unwrap();
    let router = crate::router_with_project_data(
        crate::integration_tests::test_config("http://127.0.0.1:1", 5000, true, 1),
        Some(data.clone()),
    );
    let server = crate::integration_tests::serve(router).await;
    let project: Value = reqwest::Client::new()
        .post(format!("{}/v1/projects", server.url))
        .bearer_auth("test-token")
        .json(&json!({"name":"IMS"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = project["id"].as_str().unwrap();
    let manifest = crate::simple_web::ims_sources::create_manifest(
        &data,
        Uuid::parse_str(id).unwrap(),
        "Test".into(),
        folder.to_str().unwrap(),
    )
    .unwrap();
    let source = &manifest.sources[0];
    let db = super::store::Store::open_memory();
    let agent = super::AgentChoice {
        provider: "ollama".into(),
        model: "test".into(),
        reasoning_effort: None,
        reasoning_by_phase: Default::default(),
    };
    let (view, _) = db
        .create_run(id, "test", &manifest.manifest_id.to_string(), "i1", &agent)
        .unwrap();
    let run = &view.run_id;
    let epoch = db.claim(run).unwrap();
    p["sources"][0]["sourceId"] = source.source_id.to_string().into();
    p["sources"][0]["textVersion"] = source.sha256.clone().unwrap().into();
    // A real matching hash alone does not establish that the quoted range is correct.
    assert!(db.save_proposal(&data, run, epoch, &p).is_err());
    p["sources"][0]["startChar"] = 5.into();
    p["sources"][0]["endChar"] = (5 + quote.chars().count()).into();
    db.save_proposal(&data, run, epoch, &p).unwrap();
    assert_eq!(db.active_proposal(run, "p1").unwrap().unwrap().1, p);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn structured_details_are_opt_in_and_regenerate_only_the_requested_process() {
    use super::{
        detail,
        engine::{Cancel, Mode as JobMode},
        inventory,
        store::Store,
    };
    use axum::{Json, Router, routing::post};
    let root = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("ims-replay-{}", Uuid::new_v4()));
    let data = root.join("Data");
    let folder = root.join("source");
    std::fs::create_dir_all(&folder).unwrap();
    let sentence =
        "Handläggaren registrerar anmälan i Ärendeportalen inom två arbetsdagar efter mottagandet.";
    std::fs::write(folder.join("policy.txt"),format!("{sentence}\nFölj registreringsföreskriften. Vid behov finns en lathund för registrering.")).unwrap();
    let router = crate::router_with_project_data(
        crate::integration_tests::test_config("http://127.0.0.1:1", 5000, true, 1),
        Some(data.clone()),
    );
    let server = crate::integration_tests::serve(router).await;
    let project: Value = reqwest::Client::new()
        .post(format!("{}/v1/projects", server.url))
        .bearer_auth("test-token")
        .json(&json!({"name":"IMS"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = project["id"].as_str().unwrap();
    let manifest = crate::simple_web::ims_sources::create_manifest(
        &data,
        Uuid::parse_str(id).unwrap(),
        "Test".into(),
        folder.to_str().unwrap(),
    )
    .unwrap();
    let source = &manifest.sources[0];
    let sid = source.source_id.to_string();
    let store = Arc::new(Store::open_memory());
    let agent = super::AgentChoice {
        provider: "ollama".into(),
        model: "test-model".into(),
        reasoning_effort: Some("low".into()),
        reasoning_by_phase: Default::default(),
    };
    let create = |key, enabled| {
        store.create_configured(
            id,
            key,
            &manifest.manifest_id.to_string(),
            "ims-plan-v3",
            &agent,
            None,
            enabled,
        )
    };
    let (legacy, _) = create("v3", false).unwrap();
    assert!(!store.detail_enabled(&legacy.run_id).unwrap());
    assert!(create("v3", true).is_err());
    let (view, _) = create("trial", true).unwrap();
    let run = view.run_id;
    let epoch = store.claim(&run).unwrap();
    store
        .remember_manifest(
            &run,
            epoch,
            &[inventory::SourceEntry {
                source_id: sid.clone(),
                name: source.name.clone(),
                status: "readable".into(),
                chars: source.chars,
            }],
        )
        .unwrap();
    let job = Job {
        data,
        store: store.clone(),
        epoch,
        run_id: run.clone(),
        mode: JobMode::Fresh,
        cancel: Arc::new(Cancel::default()),
    };
    // Answers each small question by its schema. The first look at the roles breaks off.
    let calls = Arc::new(Mutex::new(Vec::<Value>::new()));
    let log = calls.clone();
    let broken = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let down = broken.clone();
    let misquotes = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let miscopied = misquotes.clone();
    let periodic = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let recurring = periodic.clone();
    let route = post(move |Json(body): Json<Value>| {
        let (log, down, careless) = (log.clone(), down.clone(), miscopied.clone());
        let yearly = recurring.clone();
        async move {
            let said = |i: usize| body["messages"][i]["content"].as_str().unwrap().to_owned();
            // The source stands alone before the question, so that it is read only once.
            let (rule, asked): (String, Value) = if body["messages"].as_array().unwrap().len() == 3
            {
                assert!(said(1).starts_with(r#"{"passages":[{"#), "{}", said(1));
                let whole = said(2);
                let (rule, data) = whole.rsplit_once("\n\n").unwrap();
                assert!(!data.contains(r#""text":"#));
                (rule.into(), serde_json::from_str(data).unwrap())
            } else {
                (said(0), serde_json::from_str(&said(1)).unwrap())
            };
            let cut = rule.starts_with("Translate from")
                && !log.lock().unwrap().iter().any(|b| {
                    b["messages"][0]["content"]
                        .as_str()
                        .is_some_and(|s| s.starts_with("Translate from"))
                });
            log.lock().unwrap().push(body);
            if cut {
                return Json(
                    json!({"done":true,"done_reason":"length","message":{"role":"assistant","content":"{"}}),
                );
            }
            let reply = if rule.starts_with("Translate from") {
                json!({"lines":asked["lines"].as_array().unwrap().iter().map(|l| {
                    let line = l["line"].as_str().unwrap();
                    // Left as it is however many times it is asked for.
                    match line {
                        "Sell managed services" => "Sälja hanterade tjänster".into(),
                        "Prepare proposal" if asked["corrections"].as_array().is_some_and(|c| !c.is_empty()) => "Förbereda förslag".into(),
                        "Prepare proposal" => "Förbered förslag".into(),
                        _ if line.starts_with("Trög") => line.to_owned(),
                        _ => format!("Translated {line}"),
                    }
                }).collect::<Vec<_>>()})
            } else if rule.starts_with("List what is done") {
                json!({"steps":[{"what":"registrera anmälan","who":"Handläggaren","passages":["s0"]}]})
            } else if rule.starts_with("Classify each") {
                let scope = if yearly.load(std::sync::atomic::Ordering::SeqCst) {
                    "background"
                } else {
                    "case"
                };
                json!({"steps":[{"step":1,"scope":scope,"condition":"","reason":"Ett ärende.","passages":["s0"]}]})
            } else if rule.starts_with("Divide the steps") {
                json!({"tasks":[{"task":"Registrera anmälan","who":"Handläggaren","because":"first","steps":[1]}]})
            } else if rule.starts_with("Each activity") {
                // Too long a name every time, for the second process: it is kept, not a reason
                // to drop the draft.
                let result = if yearly.load(std::sync::atomic::Ordering::SeqCst) {
                    "Ärende som är klart att tas vidare"
                } else {
                    "Ärende"
                };
                json!({"start":"Anmälan","activities":[{"after":"Ärendet finns.","result":result,
                    "named":false,"title":"Registrera anmälan","part_of":0}]})
            } else if rule.starts_with("Each item is a requirement") {
                // Only the requirement comes back, not the documents and the systems.
                assert_eq!(asked["items"].as_array().unwrap().len(), 1);
                json!({"items":[{"name":"Tidskrav för registrering","says":if careless.load(std::sync::atomic::Ordering::SeqCst) { "Registreras ändå fel." } else { sentence },
                    "passages":["s0"]}]})
            } else if rule.starts_with("Each thing in things") {
                // One is translated, the other is not in the source at all.
                assert_eq!(asked["things"][0]["called"], "The case portal");
                assert_eq!(asked["things"][1]["called"], "Påhittat system");
                json!({"things":[{"mentioned":true,"quote":"Ärendeportalen"},{"mentioned":false,"quote":""}]})
            } else if rule.starts_with("These activity names") {
                assert_eq!(asked, json!({"names":["Registrera anmälan"]}));
                json!({"names":[{"title":"Anteckna anmälan"}]})
            } else if rule.starts_with("Namnge vad varje aktivitet") {
                let named: Vec<_> = asked["objects"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|o| {
                        let name = if o["object"] == 0 {
                            "Anmälan"
                        } else {
                            "Ärende"
                        };
                        json!({"object":o["object"],"passages":["s0"],"result":name})
                    })
                    .collect();
                json!({"objects":named})
            } else if rule.starts_with("Say for each of the given activities") {
                if down.load(std::sync::atomic::Ordering::SeqCst) {
                    return Json(json!({"done":true,"done_reason":"length",
                        "message":{"role":"assistant","content":""}}));
                }
                // One activity asked alone is the one answered, whatever its number.
                let number = if yearly.load(std::sync::atomic::Ordering::SeqCst) {
                    7
                } else {
                    1
                };
                json!({"activities":[{"activity":number,"owners":["Handläggare"],"basis":"stated",
                    "others":[],"passages":["s0"],"reason":"Står i källan."}]})
            } else if rule.starts_with("The names below") {
                json!({"names":[{"name":"Handläggare","role":"Handläggare"}]})
            } else if rule.starts_with("Say what crosses") {
                json!({"activities":[{"activity":1,"takes":[],"gives":[]}]})
            } else if rule.starts_with("Find what governs") {
                let item = |kind: &str, name: &str, p: &str| {
                    json!({"activity":1,"kind":kind,
                    "name":name,"condition":"","says":if kind == "requirement" { "Registreras snart." } else { "" },"passages":[p]})
                };
                json!({"items":[item("application","The case portal","s0"),
                    item("application","Påhittat system","s0"),
                    item("requirement","Tidskrav för registrering","s0"),
                    item("governing_document","registreringsföreskriften","s1"),
                    item("supporting_document","lathund","s1")]})
            } else {
                let items: Vec<_> = asked["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|i| json!({"candidate":i["candidate"],"activities":[1],"adds":true}))
                    .collect();
                json!({"items":items})
            };
            Json(json!({"done":true,"message":{"role":"assistant","content":reply.to_string()}}))
        }
    });
    let ollama = crate::integration_tests::serve(Router::new().route("/api/chat", route).route(
        "/api/show",
        post(|| async { Json(json!({"thinking":{"values":["low","medium"]}})) }),
    ))
    .await;
    let client = crate::ollama::OllamaClient::new(&crate::integration_tests::test_config(
        &ollama.url,
        5000,
        true,
        1,
    ))
    .unwrap();
    assert!(
        detail::generate(&job, &client, "p1", &[], &|_, _| Box::pin(async { vec![] }))
            .await
            .is_err()
    );
    assert!(calls.lock().unwrap().is_empty());
    store
        .set_source_progress(&run, &sid, inventory::Progress::default().after(0, None))
        .unwrap();
    let flows = serde_json::from_value(json!([
    {"id":"f1","name":"Ärenden","start":"A","end":"B","steps":["Registrera","Granska"]},
    {"id":"f2","name":"Övrigt","start":"C","end":"D","steps":["Anmäl","Registrera"]}
    ]))
    .unwrap();
    store
        .save_inventory(
            &run,
            &inventory::Inventoried {
                source_id: sid.clone(),
                name: source.name.clone(),
                flows,
                no_flows: String::new(),
            },
        )
        .unwrap();
    let register = json!({"language":"sv_SE","processes":[
 {"id":"p1","name":"Hantera ärende","kind":"detail","sourceIds":[sid],"flowId":"f1"},
 {"id":"p2","name":"Hantera anmälan","kind":"detail","sourceIds":[sid],"flowId":"f2"}]});
    let a = store
        .save_artifact(
            &run,
            epoch,
            "reg",
            "register",
            &register.to_string(),
            &json!([sid]),
        )
        .unwrap();
    store
        .record_plan_evidence(&run, epoch, "register", &a.artifact_id)
        .unwrap();
    // Broken off at the fifth question: nothing is saved as a draft.
    assert!(
        detail::generate(&job, &client, "p1", &[], &|_, _| Box::pin(async { vec![] }))
            .await
            .is_err()
    );
    assert!(store.active_proposal(&run, "p1").unwrap().is_none());
    let before = calls.lock().unwrap().len();
    assert_eq!(before, 4 + 3);
    broken.store(false, std::sync::atomic::Ordering::SeqCst);
    let first = detail::generate(&job, &client, "p1", &[], &|_, _| Box::pin(async { vec![] }))
        .await
        .unwrap();
    assert_eq!(first["revision"], 1);
    // The start again asks nothing twice: roles, their names, border, support, the requirement
    // copied exactly, the names as the source writes them, placing and the business objects are left.
    assert_eq!(calls.lock().unwrap().len(), before + 8);
    // Stopped here, the run goes on with the draft that is missing when it starts again.
    let missing = || super::agent::draft_missing(&store, &store.view(&run).unwrap().unwrap());
    // Nothing is drafted for the register alone: the pilot comes first, and only the pilot.
    assert!(!missing());
    let choose = |id: &str| {
        let scope = json!({"pilotTitle":"Piloten","processId":id}).to_string();
        let a = store
            .save_artifact(&run, epoch, id, "pilot-scope", &scope, &json!([sid]))
            .unwrap();
        store
            .record_plan_evidence(&run, epoch, "pilot_scope", &a.artifact_id)
            .unwrap();
    };
    choose("p1");
    assert!(!missing());
    choose("p2");
    assert!(missing());
    // Work that is only done at set times still gets a flow.
    periodic.store(true, std::sync::atomic::Ordering::SeqCst);
    misquotes.store(true, std::sync::atomic::Ordering::SeqCst);
    let other = detail::generate(&job, &client, "p2", &[], &|titles, _| {
        // An activity name that modelM8 would refuse is put right before anything builds on it.
        if titles[0]["objectType"] == "activity" {
            return Box::pin(async {
                vec![("Registrera anmälan".into(), "title-verb-form".into())]
            });
        }
        let last = titles.last().unwrap();
        assert_eq!(last["previousActivityTitle"], "Anteckna anmälan");
        Box::pin(async { vec![("Ärende".into(), "status-echo".into())] })
    })
    .await
    .unwrap();
    misquotes.store(false, std::sync::atomic::Ordering::SeqCst);
    periodic.store(false, std::sync::atomic::Ordering::SeqCst);
    assert!(!missing());
    // A requirement that is never copied right is asked for three times. Then the best answer is
    // kept as settled, so that a start again gives the same draft.
    let answers = store.detail_answers(&run, "p2").unwrap();
    let tries: Vec<_> = answers
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["stage"] == "cited")
        .collect();
    assert_eq!(tries.len(), 4);
    let question = tries[0]["question"].as_str().unwrap();
    let kept = store.detail_answer(&run, "p2", 1, question).unwrap();
    assert_eq!(kept.unwrap().1.len(), 1);
    // A name that breaks a rule is chosen again, but not when the answer stays the same. Then it
    // is used all the same: a name never stops the draft. The one that will do is not asked again.
    let again = |c: &&Value| {
        let asked = c["messages"][2]["content"].as_str().unwrap_or("");
        asked.contains("Ärende: använder verbet från aktiviteten")
            && asked.contains(r#""settled":[{"after":"(start)","name":"Anmälan"}]"#)
    };
    assert_eq!(calls.lock().unwrap().iter().filter(again).count(), 1);
    detail::generate(&job, &client, "p1", &[], &|_, _| Box::pin(async { vec![] }))
        .await
        .unwrap();
    let (state, p) = store.active_proposal(&run, "p1").unwrap().unwrap();
    assert_eq!(state.version, 2);
    assert_eq!(
        store
            .active_proposal(&run, "p2")
            .unwrap()
            .unwrap()
            .0
            .fingerprint,
        other["fingerprint"]
    );
    let kinds: std::collections::BTreeSet<(&str, &str)> = p["relations"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["type"] != "FLOW")
        .map(|r| {
            assert_eq!(r["to"], "a1");
            let from = p["objects"]
                .as_array()
                .unwrap()
                .iter()
                .find(|o| o["id"] == r["from"])
                .unwrap();
            (from["title"].as_str().unwrap(), r["type"].as_str().unwrap())
        })
        .collect();
    // The system the passage never names is not there.
    assert_eq!(
        kinds,
        [
            ("Handläggare", "RACI_RESPONSIBLE"),
            ("lathund", "IS_USED_BY"),
            ("registreringsföreskriften", "CONTROLS"),
            ("Ärendeportalen", "IS_USED_BY"),
        ]
        .into()
    );
    // A single requirement is told whole in the description instead of being drawn.
    let told = p["activities"][0]["description"].as_str().unwrap();
    assert!(told.contains(sentence), "{told}");
    assert_eq!(p["sources"][0]["quote"], sentence);
    store
        .tx(|tx| {
            tx.execute(
                "INSERT OR REPLACE INTO run_languages(run_id,languages) VALUES (?1,?2)",
                rusqlite::params![run, r#"["sv_SE","en_GB"]"#],
            )?;
            Ok(())
        })
        .unwrap();
    let before = calls.lock().unwrap().len();
    super::descriptions::prepare(&job, &client, "p1")
        .await
        .unwrap();
    let after = calls.lock().unwrap().len();
    {
        let log = calls.lock().unwrap();
        let sizes: Vec<_> = log[before..after]
            .iter()
            .map(|b| {
                assert_eq!(b["options"]["num_predict"], super::budget::REPLY_TOKENS);
                serde_json::from_str::<Value>(b["messages"][1]["content"].as_str().unwrap())
                    .unwrap()["lines"]
                    .as_array()
                    .unwrap()
                    .len()
            })
            .collect();
        assert!((3..=4).contains(&sizes.len()), "{sizes:?}");
        assert_eq!(sizes[0], sizes[1] + sizes[2]);
    }
    let (_, mut localized) = store.active_proposal(&run, "p1").unwrap().unwrap();
    assert!(localized["titles"]["en_GB"].is_string());
    assert!(localized["activities"][0]["descriptions"]["en_GB"].is_string());
    super::descriptions::prepare(&job, &client, "p1")
        .await
        .unwrap();
    assert_eq!(calls.lock().unwrap().len(), after);
    localized["revision"] = json!(localized["revision"].as_i64().unwrap() + 1);
    localized["activities"][0]["description"] = json!("Ny text");
    store
        .save_proposal(&job.data, &run, epoch, &localized)
        .unwrap();
    super::descriptions::prepare(&job, &client, "p1")
        .await
        .unwrap();
    assert_eq!(calls.lock().unwrap().len(), after + 1);
    let last = calls.lock().unwrap().last().unwrap().clone();
    assert_eq!(serde_json::from_str::<Value>(last["messages"][1]["content"].as_str().unwrap()).unwrap()["lines"].as_array().unwrap().len(),1);
    // The names of documents and systems are the same in every language and never asked about.
    let (_, mut p) = store.active_proposal(&run, "p1").unwrap().unwrap();
    let named: Vec<_> = p["objects"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|o| o["type"] == "core_document" || o["type"] == "application")
        .collect();
    assert_eq!(named.len(), 3);
    assert!(named.iter().all(|o| o["titles"]["en_GB"] == o["title"]));
    // One line that cannot be translated is kept, the rest of the text is translated and the
    // work goes on. It is told once and not asked about again.
    let asked = calls.lock().unwrap().len();
    p["revision"] = json!(p["revision"].as_i64().unwrap() + 1);
    p["activities"][0]["description"] =
        json!("Så går det till:\n- Rätta felet\n- Trög rad som står");
    // Translated by mistake in an earlier build.
    let doc = p["objects"]
        .as_array()
        .unwrap()
        .iter()
        .position(|o| o["type"] == "core_document")
        .unwrap();
    p["objects"][doc]["titles"]["en_GB"] = json!("Translated by mistake");
    store.save_proposal(&job.data, &run, epoch, &p).unwrap();
    assert!(super::descriptions::incomplete(&store, &run, "p1"));
    for _ in 0..2 {
        super::descriptions::prepare(&job, &client, "p1")
            .await
            .unwrap();
        assert_eq!(calls.lock().unwrap().len(), asked + 3);
    }
    assert!(!super::descriptions::incomplete(&store, &run, "p1"));
    let (state, p) = store.active_proposal(&run, "p1").unwrap().unwrap();
    assert_eq!(
        p["objects"][doc]["titles"]["en_GB"],
        p["objects"][doc]["title"]
    );
    assert_eq!(
        p["activities"][0]["descriptions"]["en_GB"],
        "How it is done:\n- Translated Rätta felet\n- Trög rad som står"
    );
    let told: Vec<_> = store
        .events_after(&run, 0, 500)
        .unwrap()
        .events
        .into_iter()
        .filter(|e| e.kind == "translation.kept")
        .collect();
    assert_eq!(told.len(), 1);
    assert!(told[0].message.contains("engelska"), "{}", told[0].message);
    // JAIne itself says to the review of the drawn model what is the same on purpose.
    store
        .save_result(
            &run,
            epoch,
            super::store::proposals::Derived {
                node: "model/p1",
                base: 0,
                payload: &json!({"modelId":"m1"}),
                inputs: &[("ims-v1/p1".to_owned(), state.fingerprint)].into(),
            },
        )
        .unwrap();
    let title = p["objects"][doc]["title"].as_str().unwrap().to_owned();
    assert!(store.proper_names(&run, "m1").contains(&title));
    assert!(store.proper_names(&run, "m2").is_empty());
    // The same name in another flow is worded as it was the first time.
    let role = p["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["type"] == "role")
        .unwrap()
        .clone();
    let (_, mut other) = store.active_proposal(&run, "p2").unwrap().unwrap();
    other["revision"] = json!(other["revision"].as_i64().unwrap() + 1);
    let mut again = role.clone();
    again.as_object_mut().unwrap().remove("titles");
    let at = other["objects"]
        .as_array()
        .unwrap()
        .iter()
        .position(|o| o["id"] == role["id"]);
    assert!(at.is_some(), "both flows have the role: {other}");
    other["objects"][at.unwrap()] = again;
    store.save_proposal(&job.data, &run, epoch, &other).unwrap();
    let asked = calls.lock().unwrap().len();
    super::descriptions::prepare(&job, &client, "p2")
        .await
        .unwrap();
    {
        let calls = calls.lock().unwrap();
        let handler = role["title"].as_str().unwrap();
        assert!(calls[asked..].iter().all(|b| {
            let asked: Value =
                serde_json::from_str(b["messages"][1]["content"].as_str().unwrap()).unwrap();
            asked["lines"]
                .as_array()
                .unwrap()
                .iter()
                .all(|l| l["line"] != handler)
        }));
        assert!(
            calls.iter().all(|b| b["tools"] == json!([])
                && b["model"] == "test-model"
                && b["think"] == "low")
        );
        assert!(
            !store
                .events_after(&run, 0, 500)
                .unwrap()
                .events
                .iter()
                .any(|e| e.kind.starts_with("write."))
        );
    }
    let (state, mut proposal) = store.active_proposal(&run, "p1").unwrap().unwrap();
    proposal["revision"] = json!(state.version + 1);
    proposal["language"] = json!("en_GB");
    proposal["title"] = json!("Sell managed services");
    proposal["titles"]["sv_SE"] = json!("Sälj hanterade tjänster");
    proposal["activities"][0]["title"] = json!("Prepare proposal");
    let backend = Mock::new(Mode::Answer(|tool, args| {
        assert_eq!(tool, "check_titles");
        let issues:Vec<_> = args["titles"].as_array().unwrap().iter().filter(|t|
            matches!(t["title"].as_str(), Some("Sälj hanterade tjänster"|"Förbered förslag")))
            .map(|t|json!({"title":t["title"],"objectType":t["objectType"],"rule":"title-verb-form","hint":"Infinitive"})).collect();
        json!({"issues":issues})
    }));
    store
        .save_proposal(&job.data, &run, epoch, &proposal)
        .unwrap();
    super::descriptions::prepare_checked(&job, &client, &backend, Duration::from_secs(2), "p1")
        .await
        .unwrap();
    let (_, proposal) = store.active_proposal(&run, "p1").unwrap().unwrap();
    assert_eq!(proposal["titles"]["sv_SE"], "Sälja hanterade tjänster");
    assert_eq!(
        proposal["activities"][0]["titles"]["sv_SE"],
        "Förbereda förslag"
    );
    assert_eq!(
        proposal["objects"][doc]["titles"]["sv_SE"],
        proposal["objects"][doc]["title"]
    );
    std::fs::remove_dir_all(root).unwrap();
}
