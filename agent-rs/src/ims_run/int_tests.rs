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
        let (provider, backend, sources, heard) =
            (self.provider.clone(), self.backend.clone(), self.sources.clone(), self.heard.clone());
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
                modelm8_tools: &catalogue, method_rules: None,
                call_timeout: Duration::from_secs(2),
            })
            .await;
            *heard.lock().unwrap() = provider.seen.lock().unwrap().clone();
        })
    }
}

#[tokio::test]
async fn the_agent_reads_a_passage_after_the_old_extract_limit_and_goes_on_without_asking() {
    let root = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("ims-int-{}", Uuid::new_v4()));
    let data = root.join("Data");
    let folder = root.join("uppdrag");
    std::fs::create_dir_all(&folder).unwrap();
    let passage = "Slutlig pilot: Sälj. Språk: svenska och engelska. Handoff till Support.";
    std::fs::write(folder.join("uppdrag.txt"), format!("{}{}", "Bakgrund. ".repeat(8_000), passage)).unwrap();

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
        .send().await.unwrap().json().await.unwrap();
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
        vec![("ims_source_read", json!({"sourceId": source_id, "offset": 72_000}))],
        vec![("ims_source_read", json!({"sourceId": source_id, "offset": 80_000}))],
        vec![
            ("ims_save_artifact", json!({"name": "work-notes", "kind": "notes", "content": "Pilot Sälj, språk sv+en, handoff Support (källa uppdrag.txt)", "sourceRefs": [source_id]})),
            ("ims_request_decision", json!({"title": "Börja bygga piloten Sälj", "summary": "Pilot, språk och handoff står i uppdraget.", "repositoryId": "22222222-2222-4222-8222-222222222222", "classes": ["create", "modify"]})),
        ],
    ]));
    engine.set_factory(Arc::new(Factory { provider: provider.clone(), backend: backend.clone(), sources, heard: heard.clone() }));

    let created: Value = client
        .post(format!("{}/v1/ims/runs", agent_server.url))
        .bearer_auth("test-token")
        .json(&json!({"projectId": project_id, "idempotencyKey": "k1", "sourceManifestId": manifest.manifest_id.to_string(), "provider": "ollama", "model": "test"}))
        .send().await.unwrap().json().await.unwrap();
    let run = created["runId"].as_str().unwrap().to_owned();
    let mut view = Value::Null;
    for _ in 0..200 {
        view = client.get(format!("{}/v1/ims/runs/{run}", agent_server.url)).bearer_auth("test-token").send().await.unwrap().json().await.unwrap();
        if view["state"] == "waitingForDecision" || view["state"] == "blocked" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(view["state"], "waitingForDecision", "{view}");
    assert_eq!(backend.calls.lock().unwrap().len(), 0, "no write, no 2c8 call before approval");
    let heard = heard.lock().unwrap().join("\n");
    assert!(heard.contains(passage), "the agent did not read the passage beyond the old extract limit");
    assert!(!heard.contains("\"error\""), "a tool answered with an error");
    let notes = view["artifacts"].as_array().unwrap().iter().find(|a| a["name"] == "work-notes").unwrap();
    let saved: Value = client
        .get(format!("{}/v1/ims/runs/{run}/artifacts/{}", agent_server.url, notes["artifactId"].as_str().unwrap()))
        .bearer_auth("test-token").send().await.unwrap().json().await.unwrap();
    assert_eq!(saved["sourceRefs"][0], source_id, "the artifact keeps its source identity");
    let _ = std::fs::remove_dir_all(root);
}
