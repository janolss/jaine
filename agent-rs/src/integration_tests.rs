use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use axum::{
    Json, Router,
    extract::State,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde_json::{Value, json};
use tokio::task::JoinHandle;

use crate::config::Config;
use crate::provider::{self, LlmProvider, Message};

const REPO_ID: &str = "12345678-1234-1234-1234-123456789abc";

#[cfg(unix)]
#[tokio::test]
async fn source_pages_are_bounded_isolated_and_fail_closed() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::{fs, path::PathBuf};
    use uuid::Uuid;

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("source-pages-{}", Uuid::new_v4()));
    fs::create_dir_all(&root).unwrap();
    let data = root.join("Data");
    let make_router = || {
        crate::router_with_project_data(
            test_config("http://127.0.0.1:1", 5000, false, 1),
            Some(data.clone()),
        )
    };
    let agent = serve(make_router()).await;
    let client = reqwest::Client::new();
    let projects = format!("{}/v1/projects", agent.url);
    let mut ids = Vec::new();
    for name in ["one", "two"] {
        let project: Value = client
            .post(&projects)
            .bearer_auth("test-token")
            .json(&json!({"name": name}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        ids.push(project["id"].as_str().unwrap().to_owned());
    }
    let pages = format!("{projects}/{}/sources", ids[0]);
    for token in [None, Some("wrong")] {
        let mut req = client.get(&pages);
        if let Some(token) = token {
            req = req.bearer_auth(token);
        }
        let resp = req.send().await.unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(resp.headers()[header::CACHE_CONTROL], "no-store");
    }
    for query in [
        "?limit=0",
        "?limit=101",
        "?limit=x",
        "?after=bad",
        "?after=",
        "?other=x",
        "?limit=1&limit=2",
    ] {
        assert_eq!(
            client
                .get(format!("{pages}{query}"))
                .bearer_auth("test-token")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        client
            .get(format!("{projects}/invalid/sources"))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        client
            .get(format!("{projects}/{}/sources", Uuid::new_v4()))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        client
            .get(&pages)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        json!({"sources":[],"next_cursor":null})
    );
    assert!(!data.join("workspace-sources").exists());
    let source = |n: u128| Uuid::from_u128(n).to_string();
    for n in [1, 3, 5, 7] {
        let response = client
            .put(format!("{pages}/{}", source(n)))
            .bearer_auth("test-token")
            .body(format!("private synthetic content {n}"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }
    let other_pages = format!("{projects}/{}/sources", ids[1]);
    assert_eq!(
        client
            .get(&other_pages)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        json!({"sources":[],"next_cursor":null})
    );
    assert_eq!(
        client
            .put(format!("{other_pages}/{}", source(3)))
            .bearer_auth("test-token")
            .body("other project")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .get(&other_pages)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        json!({"sources":[source(3)],"next_cursor":null})
    );
    let response = client
        .get(format!("{pages}?limit=2"))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let first = response.text().await.unwrap();
    assert!(!first.contains("private synthetic"));
    assert_eq!(
        serde_json::from_str::<Value>(&first).unwrap(),
        json!({"sources":[source(1),source(3)],"next_cursor":source(3)})
    );
    for n in [2, 4] {
        assert_eq!(
            client
                .put(format!("{pages}/{}", source(n)))
                .bearer_auth("test-token")
                .body("new")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
    }
    assert_eq!(
        client
            .get(format!("{pages}?limit=2&after={}", source(3)))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        json!({"sources":[source(4),source(5)],"next_cursor":source(5)})
    );
    assert_eq!(
        client
            .get(format!("{pages}?limit=2&after={}", source(5)))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        json!({"sources":[source(7)],"next_cursor":null})
    );
    assert_eq!(
        client
            .get(format!("{pages}?after={}", source(100)))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        json!({"sources":[],"next_cursor":null})
    );

    let dir = data.join("workspace-sources").join(&ids[0]);
    let path = dir.join(format!("{}.json", source(7)));
    let original = fs::read(&path).unwrap();
    fs::write(&path, b"private synthetic corrupt").unwrap();
    let response = client
        .get(format!("{pages}?limit=1&after={}", source(100)))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = response.text().await.unwrap();
    assert!(!body.contains("private synthetic"));
    assert!(!body.contains("sources"));
    assert_eq!(
        client
            .get(&other_pages)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        json!({"sources":[source(3)],"next_cursor":null})
    );
    let mut invalid: Value = serde_json::from_slice(&original).unwrap();
    invalid["text"] = json!("checksum mismatch");
    fs::write(&path, serde_json::to_vec(&invalid).unwrap()).unwrap();
    assert_eq!(
        client
            .get(format!("{pages}?limit=1"))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    invalid = serde_json::from_slice(&original).unwrap();
    invalid["project_id"] = json!(ids[1]);
    fs::write(&path, serde_json::to_vec(&invalid).unwrap()).unwrap();
    assert_eq!(
        client
            .get(&pages)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    fs::write(&path, &original).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(
        client
            .get(&pages)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    fs::remove_file(&path).unwrap();
    let outside = root.join("outside");
    fs::write(&outside, b"sentinel").unwrap();
    symlink(&outside, &path).unwrap();
    assert_eq!(
        client
            .get(&pages)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(fs::read(&outside).unwrap(), b"sentinel");
    fs::remove_file(&path).unwrap();
    fs::write(&path, &original).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let stale = dir.join(format!(".{}.new", Uuid::new_v4()));
    fs::write(&stale, b"partial").unwrap();
    fs::set_permissions(&stale, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(
        client
            .get(&pages)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert!(stale.exists());
    fs::remove_file(&stale).unwrap();
    symlink(&outside, &stale).unwrap();
    assert_eq!(
        client
            .get(&pages)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert!(
        fs::symlink_metadata(&stale)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    fs::remove_file(&stale).unwrap();
    fs::write(dir.join("unexpected"), b"x").unwrap();
    assert_eq!(
        client
            .get(&pages)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    fs::remove_file(dir.join("unexpected")).unwrap();
    let source_root = data.join("workspace-sources");
    let moved_root = data.join("saved-sources");
    fs::rename(&source_root, &moved_root).unwrap();
    symlink(&moved_root, &source_root).unwrap();
    assert_eq!(
        client
            .get(&pages)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    fs::remove_file(&source_root).unwrap();
    symlink(data.join("nonexistent"), &source_root).unwrap();
    assert_eq!(
        client
            .get(&pages)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    fs::remove_file(&source_root).unwrap();
    fs::rename(&moved_root, &source_root).unwrap();
    drop(agent);
    let restarted = serve(make_router()).await;
    let restarted_pages = format!("{}/v1/projects/{}/sources", restarted.url, ids[0]);
    assert_eq!(
        client
            .get(&restarted_pages)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        json!({"sources":[source(1),source(2),source(3),source(4),source(5),source(7)],"next_cursor":null})
    );
    let template: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for n in 100..205 {
        let mut item = template.clone();
        item["source_id"] = json!(source(n));
        let file = dir.join(format!("{}.json", source(n)));
        fs::write(&file, serde_json::to_vec(&item).unwrap()).unwrap();
        fs::set_permissions(file, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let default_page: Value = client
        .get(&restarted_pages)
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(default_page["sources"].as_array().unwrap().len(), 50);
    let page: Value = client
        .get(format!("{restarted_pages}?limit=100"))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(page["sources"].as_array().unwrap().len(), 100);
    let last: Value = client
        .get(format!(
            "{restarted_pages}?limit=100&after={}",
            page["next_cursor"].as_str().unwrap()
        ))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(last["sources"].as_array().unwrap().len(), 11);
    assert_eq!(last["next_cursor"], Value::Null);
    drop(restarted);
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn ims_run_identity_is_snapshot_bound_and_survives_restart() {
    use std::{fs, path::PathBuf};
    use uuid::Uuid;

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("ims-run-{}", Uuid::new_v4()));
    fs::create_dir_all(&root).unwrap();
    let data = root.join("Data");
    let make_router = || {
        crate::router_with_project_data(
            test_config("http://127.0.0.1:1", 5000, false, 1),
            Some(data.clone()),
        )
    };
    let agent = serve(make_router()).await;
    let client = reqwest::Client::new();
    let project: Value = client
        .post(format!("{}/v1/projects", agent.url))
        .bearer_auth("test-token")
        .json(&json!({"name":"IMS test"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let project_id = project["id"].as_str().unwrap();
    let plan_id = Uuid::new_v4();
    let source_id = Uuid::new_v4();
    for (id, text) in [(plan_id, "confirmed plan"), (source_id, "source snapshot")] {
        let response = client
            .put(format!(
                "{}/v1/projects/{project_id}/sources/{id}",
                agent.url
            ))
            .bearer_auth("test-token")
            .body(text.to_owned())
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }

    let run_id = Uuid::new_v4();
    let request = json!({
        "runId": run_id.to_string(),
        "planSourceId": plan_id.to_string(),
        "sourceIds": [source_id.to_string()],
    });
    let url = format!("{}/v1/projects/{project_id}/ims/runs", agent.url);
    let response = client
        .post(&url)
        .bearer_auth("test-token")
        .json(&request)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let run = response.json::<Value>().await.unwrap();
    assert_eq!(run["id"], run_id.to_string());
    assert_eq!(run["projectId"], project_id);
    assert_eq!(run["phase"], "g0");
    assert_eq!(run["status"], "in_progress");
    assert_eq!(run["plan"]["sourceId"], plan_id.to_string());
    assert_eq!(run["sourceBaseline"][0]["sourceId"], source_id.to_string());
    assert_eq!(run["gateEvidence"], json!([]));
    assert_eq!(run["decisions"], json!([]));
    assert_eq!(run["generatedModels"], json!([]));
    assert_eq!(run["baselineSha256"].as_str().unwrap().len(), 64);
    for (id, reference) in [
        (plan_id, &run["plan"]),
        (source_id, &run["sourceBaseline"][0]),
    ] {
        let stored: Value = client
            .get(format!(
                "{}/v1/projects/{project_id}/sources/{id}",
                agent.url
            ))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(reference["sha256"], stored["sha256"]);
    }

    let replay = client
        .post(&url)
        .bearer_auth("test-token")
        .json(&request)
        .send()
        .await
        .unwrap();
    assert_eq!(replay.status(), StatusCode::OK);
    assert_eq!(replay.json::<Value>().await.unwrap(), run);
    let mut conflicting = request.clone();
    conflicting["targetRepositoryId"] = json!(Uuid::new_v4().to_string());
    assert_eq!(
        client
            .post(&url)
            .bearer_auth("test-token")
            .json(&conflicting)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    let missing_source_request = json!({
        "runId": Uuid::new_v4().to_string(),
        "planSourceId": Uuid::new_v4().to_string(),
    });
    assert_eq!(
        client
            .post(&url)
            .bearer_auth("test-token")
            .json(&missing_source_request)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );

    let artifact: Value = client
        .put(format!(
            "{}/v1/projects/{project_id}/artifacts/STATE.md",
            agent.url
        ))
        .bearer_auth("test-token")
        .json(&json!({"revision":"new","text":"G0 assessment"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let checkpoint_url = format!("{}/v1/projects/{project_id}/ims/runs/{run_id}", agent.url);
    let decision_id = Uuid::new_v4();
    let checkpoint = json!({
        "expectedRevision": 1,
        "phase": "g1",
        "status": "in_progress",
        "targetRepositoryId": null,
        "gateEvidence": [{
            "gate": "g0",
            "artifactName": "STATE.md",
            "artifactRevision": artifact["revision"],
        }],
        "decisions": [{
            "id": decision_id.to_string(),
            "gate": "g0",
            "actor": "consultant",
            "outcome": "accepted",
            "decidedAtMs": 1,
        }],
    });
    let missing_decision = json!({
        "expectedRevision": 1,
        "phase": "g1",
        "status": "in_progress",
        "targetRepositoryId": null,
        "gateEvidence": checkpoint["gateEvidence"],
        "decisions": [],
    });
    assert_eq!(
        client
            .patch(&checkpoint_url)
            .bearer_auth("test-token")
            .json(&missing_decision)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        client
            .patch(&checkpoint_url)
            .bearer_auth("test-token")
            .json(&checkpoint)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let updated_run: Value = client
        .get(&checkpoint_url)
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(updated_run["revision"], 2);
    assert_eq!(updated_run["phase"], "g1");
    assert_eq!(updated_run["gateEvidence"], checkpoint["gateEvidence"]);
    assert_eq!(updated_run["decisions"], checkpoint["decisions"]);
    let g1_artifact: Value = client
        .put(format!(
            "{}/v1/projects/{project_id}/artifacts/G1-DESIGN.md",
            agent.url
        ))
        .bearer_auth("test-token")
        .json(&json!({"revision":"new","text":"G1 process design"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let g1_decision_id = Uuid::new_v4();
    let handoff = json!({
        "expectedRevision": 2,
        "phase": "handoff",
        "status": "in_progress",
        "targetRepositoryId": null,
        "gateEvidence": [
            checkpoint["gateEvidence"][0],
            {
                "gate": "g1",
                "artifactName": "G1-DESIGN.md",
                "artifactRevision": g1_artifact["revision"],
            }
        ],
        "decisions": [
            checkpoint["decisions"][0],
            {
                "id": g1_decision_id.to_string(),
                "gate": "g1",
                "actor": "business_specialist",
                "outcome": "accepted",
                "decidedAtMs": 2,
            }
        ],
    });
    let missing_g1_decision = json!({
        "expectedRevision": 2,
        "phase": "handoff",
        "status": "in_progress",
        "targetRepositoryId": null,
        "gateEvidence": handoff["gateEvidence"],
        "decisions": checkpoint["decisions"],
    });
    assert_eq!(
        client
            .patch(&checkpoint_url)
            .bearer_auth("test-token")
            .json(&missing_g1_decision)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        client
            .patch(&checkpoint_url)
            .bearer_auth("test-token")
            .json(&handoff)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let handoff_run: Value = client
        .get(&checkpoint_url)
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(handoff_run["revision"], 3);
    assert_eq!(handoff_run["phase"], "handoff");
    assert_eq!(handoff_run["gateEvidence"], handoff["gateEvidence"]);
    assert_eq!(handoff_run["decisions"], handoff["decisions"]);
    let stale_checkpoint = json!({
        "expectedRevision": 1,
        "phase": "handoff",
        "status": "in_progress",
        "targetRepositoryId": null,
        "gateEvidence": handoff["gateEvidence"],
        "decisions": handoff["decisions"],
    });
    assert_eq!(
        client
            .patch(&checkpoint_url)
            .bearer_auth("test-token")
            .json(&stale_checkpoint)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );

    let target_repository_id = Uuid::new_v4().to_string();
    let language_id = Uuid::new_v4().to_string();
    let smoke_symbol_id = Uuid::new_v4().to_string();
    let g2_setup = json!({
        "repositoryConfirmed": true,
        "emptyRepositoryConfirmed": true,
        "languageIds": [language_id],
        "documentRootKey": "jaine-g2",
        "documentRootValue": "https://example.test/docs/",
        "smokeSymbolId": smoke_symbol_id,
        "smokeLinkVerified": true,
        "allLanguagesVerified": true,
        "fixtureRemoved": true,
        "writeScopeLocked": true,
        "writeScopeRepositoryId": target_repository_id,
    });
    let start_g2 = json!({
        "expectedRevision": 3,
        "phase": "g2",
        "status": "in_progress",
        "targetRepositoryId": target_repository_id,
        "gateEvidence": handoff["gateEvidence"],
        "decisions": handoff["decisions"],
        "g2Setup": {
            "repositoryConfirmed": true,
            "emptyRepositoryConfirmed": true,
            "languageIds": [language_id],
            "documentRootKey": "jaine-g2",
            "documentRootValue": "https://example.test/docs/",
            "smokeSymbolId": null,
            "smokeLinkVerified": false,
            "allLanguagesVerified": false,
            "fixtureRemoved": false,
            "writeScopeLocked": false,
            "writeScopeRepositoryId": target_repository_id,
        },
    });
    assert_eq!(
        client
            .patch(&checkpoint_url)
            .bearer_auth("test-token")
            .json(&start_g2)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let fake_g2_text = serde_json::to_string(&json!({
        "version": 1,
        "projectId": project_id,
        "runId": run_id.to_string(),
        "targetRepositoryId": target_repository_id,
        "setup": {
            "repositoryConfirmed": true,
            "emptyRepositoryConfirmed": true,
            "languageIds": [language_id],
            "documentRootKey": "jaine-g2",
            "documentRootValue": "https://example.test/docs/",
            "smokeSymbolId": smoke_symbol_id,
            "smokeLinkVerified": true,
            "allLanguagesVerified": true,
            "fixtureRemoved": true,
            "writeScopeLocked": false,
            "writeScopeRepositoryId": target_repository_id,
        },
    }))
    .unwrap();
    let fake_g2_artifact: Value = client
        .put(format!(
            "{}/v1/projects/{project_id}/artifacts/G2-REPOSITORY.json",
            agent.url
        ))
        .bearer_auth("test-token")
        .json(&json!({"revision":"new","text":fake_g2_text}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let fake_g2_evidence = json!({
        "gate": "g2",
        "artifactName": "G2-REPOSITORY.json",
        "artifactRevision": fake_g2_artifact["revision"],
    });
    let mismatched_g2 = json!({
        "expectedRevision": 4,
        "phase": "g2",
        "status": "in_progress",
        "targetRepositoryId": target_repository_id,
        "gateEvidence": [
            handoff["gateEvidence"][0],
            handoff["gateEvidence"][1],
            fake_g2_evidence,
        ],
        "decisions": handoff["decisions"],
        "g2Setup": g2_setup,
    });
    assert_eq!(
        client
            .patch(&checkpoint_url)
            .bearer_auth("test-token")
            .json(&mismatched_g2)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT,
        "the stored G2 artifact must match the checkpoint"
    );

    let correct_g2_text = serde_json::to_string(&json!({
        "version": 1,
        "projectId": project_id,
        "runId": run_id.to_string(),
        "targetRepositoryId": target_repository_id,
        "setup": g2_setup,
    }))
    .unwrap();
    let g2_artifact: Value = client
        .put(format!(
            "{}/v1/projects/{project_id}/artifacts/G2-REPOSITORY.json",
            agent.url
        ))
        .bearer_auth("test-token")
        .json(&json!({"revision":fake_g2_artifact["revision"],"text":correct_g2_text}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let g2_evidence = json!({
        "gate": "g2",
        "artifactName": "G2-REPOSITORY.json",
        "artifactRevision": g2_artifact["revision"],
    });
    let g2_checkpoint = json!({
        "expectedRevision": 4,
        "phase": "g2",
        "status": "in_progress",
        "targetRepositoryId": target_repository_id,
        "gateEvidence": [
            handoff["gateEvidence"][0],
            handoff["gateEvidence"][1],
            g2_evidence,
        ],
        "decisions": handoff["decisions"],
        "g2Setup": g2_setup,
    });
    assert_eq!(
        client
            .patch(&checkpoint_url)
            .bearer_auth("test-token")
            .json(&g2_checkpoint)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let missing_g2_decision = json!({
        "expectedRevision": 5,
        "phase": "pilot",
        "status": "in_progress",
        "targetRepositoryId": target_repository_id,
        "gateEvidence": g2_checkpoint["gateEvidence"],
        "decisions": handoff["decisions"],
        "g2Setup": g2_setup,
    });
    assert_eq!(
        client
            .patch(&checkpoint_url)
            .bearer_auth("test-token")
            .json(&missing_g2_decision)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    let pilot = json!({
        "expectedRevision": 5,
        "phase": "pilot",
        "status": "in_progress",
        "targetRepositoryId": target_repository_id,
        "gateEvidence": g2_checkpoint["gateEvidence"],
        "decisions": [
            handoff["decisions"][0],
            handoff["decisions"][1],
            {
                "id": Uuid::new_v4().to_string(),
                "gate": "g2",
                "actor": "consultant",
                "outcome": "accepted",
                "decidedAtMs": 3,
            }
        ],
        "g2Setup": g2_setup,
    });
    assert_eq!(
        client
            .patch(&checkpoint_url)
            .bearer_auth("test-token")
            .json(&pilot)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let pilot_run: Value = client
        .get(&checkpoint_url)
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(pilot_run["phase"], "pilot");
    assert_eq!(pilot_run["g2Setup"], g2_setup);
    assert!(
        crate::ims_workflow::model_tool_allowed(
            &data,
            project_id,
            &target_repository_id,
            "create_process_model",
            &serde_json::Map::new(),
        )
        .unwrap()
    );
    let pilot_evidence = json!({
        "pilotArea": "Core operations",
        "detailModelIds": [Uuid::new_v4().to_string()],
        "overviewModelId": null,
        "modelsReviewed": true,
        "findingsResolved": true,
        "breakdownsLinked": true,
        "translationsVerified": true,
        "documentsVerified": true,
        "handoffsVerified": true,
        "clientReviewed": true,
        "sourceFidelityReviewed": true,
        "reviewNotes": "",
    });
    let pilot_artifact_text = |project_id: &str, evidence: &Value| {
        serde_json::to_string(&json!({
            "version": 1,
            "projectId": project_id,
            "runId": run_id.to_string(),
            "targetRepositoryId": target_repository_id,
            "evidence": evidence,
        }))
        .unwrap()
    };
    let broken_pilot_artifact: Value = client
        .put(format!(
            "{}/v1/projects/{project_id}/artifacts/PILOT-DELIVERY.json",
            agent.url
        ))
        .bearer_auth("test-token")
        .json(&json!({
            "revision": "new",
            "text": pilot_artifact_text("00000000-0000-4000-8000-000000000000", &pilot_evidence)
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let broken_pilot_ref = json!({
        "gate": "g3",
        "artifactName": "PILOT-DELIVERY.json",
        "artifactRevision": broken_pilot_artifact["revision"],
    });
    let mut broken_pilot_refs = pilot_run["gateEvidence"].as_array().unwrap().clone();
    broken_pilot_refs.push(broken_pilot_ref);
    let mismatched_g3 = json!({
        "expectedRevision": pilot_run["revision"],
        "phase": "pilot",
        "status": "waiting_for_user",
        "targetRepositoryId": target_repository_id,
        "gateEvidence": broken_pilot_refs,
        "decisions": pilot_run["decisions"],
        "g2Setup": g2_setup,
        "pilotEvidence": pilot_evidence,
    });
    assert_eq!(
        client
            .patch(&checkpoint_url)
            .bearer_auth("test-token")
            .json(&mismatched_g3)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT,
        "the pilot artifact must match the checkpoint identity"
    );

    let waiting_artifact: Value = client
        .put(format!(
            "{}/v1/projects/{project_id}/artifacts/PILOT-DELIVERY.json",
            agent.url
        ))
        .bearer_auth("test-token")
        .json(&json!({
            "revision": broken_pilot_artifact["revision"],
            "text": pilot_artifact_text(project_id, &pilot_evidence)
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let waiting_ref = json!({
        "gate": "g3",
        "artifactName": "PILOT-DELIVERY.json",
        "artifactRevision": waiting_artifact["revision"],
    });
    let mut waiting_refs = pilot_run["gateEvidence"].as_array().unwrap().clone();
    waiting_refs.push(waiting_ref);
    let submit_pilot = json!({
        "expectedRevision": pilot_run["revision"],
        "phase": "pilot",
        "status": "waiting_for_user",
        "targetRepositoryId": target_repository_id,
        "gateEvidence": waiting_refs,
        "decisions": pilot_run["decisions"],
        "g2Setup": g2_setup,
        "pilotEvidence": pilot_evidence,
    });
    let waiting_response = client
        .patch(&checkpoint_url)
        .bearer_auth("test-token")
        .json(&submit_pilot)
        .send()
        .await
        .unwrap();
    assert_eq!(waiting_response.status(), StatusCode::OK);
    let waiting_run: Value = waiting_response.json().await.unwrap();
    assert_eq!(waiting_run["status"], "waiting_for_user");
    assert!(
        !crate::ims_workflow::model_tool_allowed(
            &data,
            project_id,
            &target_repository_id,
            "create_process_model",
            &serde_json::Map::new(),
        )
        .unwrap()
    );

    let rejected_evidence = json!({
        "pilotArea": "Core operations",
        "detailModelIds": pilot_evidence["detailModelIds"],
        "overviewModelId": null,
        "modelsReviewed": true,
        "findingsResolved": true,
        "breakdownsLinked": true,
        "translationsVerified": true,
        "documentsVerified": true,
        "handoffsVerified": true,
        "clientReviewed": true,
        "sourceFidelityReviewed": false,
        "reviewNotes": "Correct the handoff to the support process.",
    });
    let rejected_artifact: Value = client
        .put(format!(
            "{}/v1/projects/{project_id}/artifacts/PILOT-DELIVERY.json",
            agent.url
        ))
        .bearer_auth("test-token")
        .json(&json!({
            "revision": waiting_artifact["revision"],
            "text": pilot_artifact_text(project_id, &rejected_evidence)
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let rejected_ref = json!({
        "gate": "g3",
        "artifactName": "PILOT-DELIVERY.json",
        "artifactRevision": rejected_artifact["revision"],
    });
    let mut rejected_refs = waiting_run["gateEvidence"].as_array().unwrap().clone();
    rejected_refs.push(rejected_ref);
    let rejected_decision = json!({
        "id": Uuid::new_v4().to_string(),
        "gate": "g3",
        "actor": "business_specialist",
        "outcome": "rejected",
        "decidedAtMs": 4,
    });
    let reject_pilot = json!({
        "expectedRevision": waiting_run["revision"],
        "phase": "pilot",
        "status": "needs_correction",
        "targetRepositoryId": target_repository_id,
        "gateEvidence": rejected_refs,
        "decisions": [
            waiting_run["decisions"][0],
            waiting_run["decisions"][1],
            waiting_run["decisions"][2],
            rejected_decision,
        ],
        "g2Setup": g2_setup,
        "pilotEvidence": rejected_evidence,
    });
    let rejected_response = client
        .patch(&checkpoint_url)
        .bearer_auth("test-token")
        .json(&reject_pilot)
        .send()
        .await
        .unwrap();
    assert_eq!(rejected_response.status(), StatusCode::OK);
    let rejected_run: Value = rejected_response.json().await.unwrap();
    assert_eq!(rejected_run["status"], "needs_correction");
    assert_eq!(
        rejected_run["decisions"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["outcome"],
        "rejected"
    );
    assert!(
        !crate::ims_workflow::model_tool_allowed(
            &data,
            project_id,
            &target_repository_id,
            "create_process_model",
            &serde_json::Map::new(),
        )
        .unwrap()
    );

    drop(agent);
    let agent = serve(make_router()).await;
    let url = format!("{}/v1/projects/{project_id}/ims/runs", agent.url);
    let checkpoint_url = format!("{}/v1/projects/{project_id}/ims/runs/{run_id}", agent.url);
    let restored_correction: Value = client
        .get(&checkpoint_url)
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(restored_correction["status"], "needs_correction");
    assert_eq!(restored_correction["pilotEvidence"], rejected_evidence);

    let corrected_evidence = json!({
        "pilotArea": "Core operations",
        "detailModelIds": pilot_evidence["detailModelIds"],
        "overviewModelId": null,
        "modelsReviewed": true,
        "findingsResolved": true,
        "breakdownsLinked": true,
        "translationsVerified": true,
        "documentsVerified": true,
        "handoffsVerified": true,
        "clientReviewed": false,
        "sourceFidelityReviewed": false,
        "reviewNotes": "",
    });
    let corrected_artifact: Value = client
        .put(format!(
            "{}/v1/projects/{project_id}/artifacts/PILOT-DELIVERY.json",
            agent.url
        ))
        .bearer_auth("test-token")
        .json(&json!({
            "revision": rejected_artifact["revision"],
            "text": pilot_artifact_text(project_id, &corrected_evidence)
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let corrected_ref = json!({
        "gate": "g3",
        "artifactName": "PILOT-DELIVERY.json",
        "artifactRevision": corrected_artifact["revision"],
    });
    let mut corrected_refs = restored_correction["gateEvidence"]
        .as_array()
        .unwrap()
        .clone();
    corrected_refs.push(corrected_ref);
    let resume_pilot = json!({
        "expectedRevision": restored_correction["revision"],
        "phase": "pilot",
        "status": "in_progress",
        "targetRepositoryId": target_repository_id,
        "gateEvidence": corrected_refs,
        "decisions": restored_correction["decisions"],
        "g2Setup": g2_setup,
        "pilotEvidence": corrected_evidence,
    });
    let resumed: Value = client
        .patch(&checkpoint_url)
        .bearer_auth("test-token")
        .json(&resume_pilot)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(resumed["status"], "in_progress");
    assert!(
        crate::ims_workflow::model_tool_allowed(
            &data,
            project_id,
            &target_repository_id,
            "create_process_model",
            &serde_json::Map::new(),
        )
        .unwrap()
    );

    let reviewed_evidence = json!({
        "pilotArea": "Core operations",
        "detailModelIds": pilot_evidence["detailModelIds"],
        "overviewModelId": null,
        "modelsReviewed": true,
        "findingsResolved": true,
        "breakdownsLinked": true,
        "translationsVerified": true,
        "documentsVerified": true,
        "handoffsVerified": true,
        "clientReviewed": true,
        "sourceFidelityReviewed": true,
        "reviewNotes": "Reviewed in Modeling Tool.",
    });
    let final_pilot_artifact: Value = client
        .put(format!(
            "{}/v1/projects/{project_id}/artifacts/PILOT-DELIVERY.json",
            agent.url
        ))
        .bearer_auth("test-token")
        .json(&json!({
            "revision": corrected_artifact["revision"],
            "text": pilot_artifact_text(project_id, &reviewed_evidence)
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let final_pilot_ref = json!({
        "gate": "g3",
        "artifactName": "PILOT-DELIVERY.json",
        "artifactRevision": final_pilot_artifact["revision"],
    });
    let mut final_pilot_refs = resumed["gateEvidence"].as_array().unwrap().clone();
    final_pilot_refs.push(final_pilot_ref);
    let submit_review = json!({
        "expectedRevision": resumed["revision"],
        "phase": "pilot",
        "status": "waiting_for_user",
        "targetRepositoryId": target_repository_id,
        "gateEvidence": final_pilot_refs,
        "decisions": resumed["decisions"],
        "g2Setup": g2_setup,
        "pilotEvidence": reviewed_evidence,
    });
    let review_waiting: Value = client
        .patch(&checkpoint_url)
        .bearer_auth("test-token")
        .json(&submit_review)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(review_waiting["status"], "waiting_for_user");
    let accepted_decision = json!({
        "id": Uuid::new_v4().to_string(),
        "gate": "g3",
        "actor": "business_specialist",
        "outcome": "accepted",
        "decidedAtMs": 5,
    });
    let approve_pilot = json!({
        "expectedRevision": review_waiting["revision"],
        "phase": "expansion",
        "status": "in_progress",
        "targetRepositoryId": target_repository_id,
        "gateEvidence": review_waiting["gateEvidence"],
        "decisions": [
            review_waiting["decisions"][0],
            review_waiting["decisions"][1],
            review_waiting["decisions"][2],
            review_waiting["decisions"][3],
            accepted_decision,
        ],
        "g2Setup": g2_setup,
        "pilotEvidence": reviewed_evidence,
    });
    let without_g3_approval = json!({
        "expectedRevision": review_waiting["revision"],
        "phase": "expansion",
        "status": "in_progress",
        "targetRepositoryId": target_repository_id,
        "gateEvidence": approve_pilot["gateEvidence"],
        "decisions": review_waiting["decisions"],
        "g2Setup": g2_setup,
        "pilotEvidence": reviewed_evidence,
    });
    assert_eq!(
        client
            .patch(&checkpoint_url)
            .bearer_auth("test-token")
            .json(&without_g3_approval)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT,
        "expansion requires the business specialist's accepted G3 decision"
    );
    let expanded: Value = client
        .patch(&checkpoint_url)
        .bearer_auth("test-token")
        .json(&approve_pilot)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(expanded["phase"], "expansion");
    assert_eq!(expanded["pilotEvidence"], reviewed_evidence);
    assert!(
        crate::ims_workflow::model_tool_allowed(
            &data,
            project_id,
            &target_repository_id,
            "create_process_model",
            &serde_json::Map::new(),
        )
        .unwrap()
    );

    async fn put_ims_artifact(
        client: &reqwest::Client,
        base_url: &str,
        project_id: &str,
        name: &str,
        revision: &str,
        text: String,
    ) -> Value {
        let response = client
            .put(format!(
                "{base_url}/v1/projects/{project_id}/artifacts/{name}"
            ))
            .bearer_auth("test-token")
            .json(&json!({"revision": revision, "text": text}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "saving {name}");
        response.json().await.unwrap()
    }

    let expansion_model_id = Uuid::new_v4().to_string();
    let expansion_checks = [
        ("review_process_model", "Review passed"),
        ("verify_handoffs", "Handoffs verified"),
        ("verify_document_links", "Document links verified"),
        ("list_untranslated_symbols", "No untranslated symbols"),
    ]
    .into_iter()
    .map(
        |(tool, result)| json!({"tool": tool, "passed": true, "result": result, "exception": null}),
    )
    .collect::<Vec<_>>();
    let expansion_artifact = json!({
        "version": 1,
        "projectId": project_id,
        "runId": run_id.to_string(),
        "targetRepositoryId": target_repository_id,
        "plannedAreas": ["Support"],
        "areas": [{
            "name": "Support",
            "disposition": "completed",
            "detailModelIds": [expansion_model_id],
            "overviewModelId": null,
            "checks": expansion_checks,
            "reason": "",
        }],
    });
    let expansion_saved = put_ims_artifact(
        &client,
        &agent.url,
        project_id,
        "IMS-EXPANSION.json",
        "new",
        expansion_artifact.to_string(),
    )
    .await;
    let mut expanded_refs = expanded["gateEvidence"].as_array().unwrap().clone();
    expanded_refs.push(json!({
        "gate": "expansion",
        "artifactName": "IMS-EXPANSION.json",
        "artifactRevision": expansion_saved["revision"],
    }));
    let expansion_decision = json!({
        "id": Uuid::new_v4().to_string(),
        "gate": "expansion",
        "actor": "consultant",
        "outcome": "accepted",
        "decidedAtMs": 6,
    });
    let mut expansion_decisions = expanded["decisions"].as_array().unwrap().clone();
    expansion_decisions.push(expansion_decision);
    let enter_l0: Value = client
        .patch(&checkpoint_url)
        .bearer_auth("test-token")
        .json(&json!({
            "expectedRevision": expanded["revision"],
            "phase": "l0",
            "status": "in_progress",
            "targetRepositoryId": target_repository_id,
            "gateEvidence": expanded_refs,
            "decisions": expansion_decisions,
            "g2Setup": g2_setup,
            "pilotEvidence": reviewed_evidence,
            "generatedModels": [{
                "repositoryId": target_repository_id,
                "modelId": expansion_model_id,
            }],
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(enter_l0["phase"], "l0");
    let l0_model_id = Uuid::new_v4().to_string();
    let l0_artifact = json!({
        "version": 1,
        "projectId": project_id,
        "runId": run_id.to_string(),
        "targetRepositoryId": target_repository_id,
        "modelId": l0_model_id,
        "breakdowns": {
            "tool": "get_breakdowns",
            "passed": true,
            "result": "All approved details are covered",
            "exception": null,
        },
        "navigation": {
            "tool": "get_navigation_tree",
            "passed": true,
            "result": "Navigation is coherent",
            "exception": null,
        },
    });
    let l0_saved = put_ims_artifact(
        &client,
        &agent.url,
        project_id,
        "L0-DELIVERY.json",
        "new",
        l0_artifact.to_string(),
    )
    .await;
    let mut l0_refs = enter_l0["gateEvidence"].as_array().unwrap().clone();
    l0_refs.push(json!({
        "gate": "l0",
        "artifactName": "L0-DELIVERY.json",
        "artifactRevision": l0_saved["revision"],
    }));
    let l0_decision = json!({
        "id": Uuid::new_v4().to_string(),
        "gate": "l0",
        "actor": "consultant",
        "outcome": "accepted",
        "decidedAtMs": 7,
    });
    let mut l0_decisions = enter_l0["decisions"].as_array().unwrap().clone();
    l0_decisions.push(l0_decision);
    let l0_generated_models = json!([
        {"repositoryId": target_repository_id, "modelId": expansion_model_id},
        {"repositoryId": target_repository_id, "modelId": l0_model_id},
    ]);
    let enter_q4: Value = client
        .patch(&checkpoint_url)
        .bearer_auth("test-token")
        .json(&json!({
            "expectedRevision": enter_l0["revision"],
            "phase": "q4_q5",
            "status": "in_progress",
            "targetRepositoryId": target_repository_id,
            "gateEvidence": l0_refs,
            "decisions": l0_decisions,
            "g2Setup": g2_setup,
            "pilotEvidence": reviewed_evidence,
            "generatedModels": l0_generated_models,
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(enter_q4["phase"], "q4_q5");
    assert_eq!(enter_q4["generatedModels"].as_array().unwrap().len(), 2);

    let q4_checks = [
        ("get_navigation_tree", "Navigation checked"),
        ("verify_process_coverage", "Process coverage complete"),
        ("verify_handoffs", "Handoffs verified"),
        ("verify_document_links", "Document links verified"),
        ("list_orphan_symbols", "No orphan symbols"),
        ("list_untranslated_symbols", "No untranslated symbols"),
    ]
    .into_iter()
    .map(
        |(tool, result)| json!({"tool": tool, "passed": true, "result": result, "exception": null}),
    )
    .collect::<Vec<_>>();
    let invalid_q4 = json!({
        "version": 1,
        "projectId": project_id,
        "runId": run_id.to_string(),
        "targetRepositoryId": target_repository_id,
        "checks": &q4_checks[..5],
    });
    let invalid_q4_saved = put_ims_artifact(
        &client,
        &agent.url,
        project_id,
        "Q4-VALIDATION.json",
        "new",
        invalid_q4.to_string(),
    )
    .await;
    let mut invalid_q4_refs = enter_q4["gateEvidence"].as_array().unwrap().clone();
    invalid_q4_refs.push(json!({
        "gate": "q4",
        "artifactName": "Q4-VALIDATION.json",
        "artifactRevision": invalid_q4_saved["revision"],
    }));
    let invalid_q4_update = client
        .patch(&checkpoint_url)
        .bearer_auth("test-token")
        .json(&json!({
            "expectedRevision": enter_q4["revision"],
            "phase": "q4_q5",
            "status": "in_progress",
            "targetRepositoryId": target_repository_id,
            "gateEvidence": invalid_q4_refs,
            "decisions": enter_q4["decisions"],
            "g2Setup": g2_setup,
            "pilotEvidence": reviewed_evidence,
            "generatedModels": l0_generated_models,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        invalid_q4_update.status(),
        StatusCode::CONFLICT,
        "Q4 evidence must include every required observed check"
    );
    let q4_saved = put_ims_artifact(
        &client,
        &agent.url,
        project_id,
        "Q4-VALIDATION.json",
        invalid_q4_saved["revision"].as_str().unwrap(),
        json!({
            "version": 1,
            "projectId": project_id,
            "runId": run_id.to_string(),
            "targetRepositoryId": target_repository_id,
            "checks": q4_checks,
        })
        .to_string(),
    )
    .await;
    let source_map = format!(
        "{} is the confirmed plan snapshot; {} is the confirmed supporting source snapshot.",
        plan_id, source_id
    );
    let q5_saved = put_ims_artifact(
        &client,
        &agent.url,
        project_id,
        "Q5-SOURCE-MAP.json",
        "new",
        json!({
            "version": 1,
            "projectId": project_id,
            "runId": run_id.to_string(),
            "targetRepositoryId": target_repository_id,
            "mappedSourceIds": [plan_id.to_string(), source_id.to_string()],
            "sourceMap": source_map,
        })
        .to_string(),
    )
    .await;
    let mut q4q5_refs = enter_q4["gateEvidence"].as_array().unwrap().clone();
    q4q5_refs.push(json!({
        "gate": "q4",
        "artifactName": "Q4-VALIDATION.json",
        "artifactRevision": q4_saved["revision"],
    }));
    q4q5_refs.push(json!({
        "gate": "q5",
        "artifactName": "Q5-SOURCE-MAP.json",
        "artifactRevision": q5_saved["revision"],
    }));
    let q4_decision = json!({
        "id": Uuid::new_v4().to_string(),
        "gate": "q4",
        "actor": "consultant",
        "outcome": "accepted",
        "decidedAtMs": 8,
    });
    let q5_decision = json!({
        "id": Uuid::new_v4().to_string(),
        "gate": "q5",
        "actor": "consultant",
        "outcome": "accepted",
        "decidedAtMs": 9,
    });
    let mut q4q5_decisions = enter_q4["decisions"].as_array().unwrap().clone();
    q4q5_decisions.push(q4_decision);
    q4q5_decisions.push(q5_decision);
    let enter_acceptance: Value = client
        .patch(&checkpoint_url)
        .bearer_auth("test-token")
        .json(&json!({
            "expectedRevision": enter_q4["revision"],
            "phase": "acceptance",
            "status": "in_progress",
            "targetRepositoryId": target_repository_id,
            "gateEvidence": q4q5_refs,
            "decisions": q4q5_decisions,
            "g2Setup": g2_setup,
            "pilotEvidence": reviewed_evidence,
            "generatedModels": l0_generated_models,
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(enter_acceptance["phase"], "acceptance");
    assert!(
        !crate::ims_workflow::model_tool_allowed(
            &data,
            project_id,
            &target_repository_id,
            "create_process_model",
            &serde_json::Map::new(),
        )
        .unwrap()
    );
    let delivery_artifact = json!({
        "version": 1,
        "projectId": project_id,
        "runId": run_id.to_string(),
        "targetRepositoryId": target_repository_id,
        "summary": "Delivery reviewed against the agreed workflow.",
        "humanTasks": "The business specialist confirms remaining operational ownership.",
        "reviewNotes": "",
    });
    let delivery_saved = put_ims_artifact(
        &client,
        &agent.url,
        project_id,
        "IMS-DELIVERY.json",
        "new",
        delivery_artifact.to_string(),
    )
    .await;
    let mut delivery_refs = enter_acceptance["gateEvidence"].as_array().unwrap().clone();
    delivery_refs.push(json!({
        "gate": "delivery",
        "artifactName": "IMS-DELIVERY.json",
        "artifactRevision": delivery_saved["revision"],
    }));
    let waiting_delivery: Value = client
        .patch(&checkpoint_url)
        .bearer_auth("test-token")
        .json(&json!({
            "expectedRevision": enter_acceptance["revision"],
            "phase": "acceptance",
            "status": "waiting_for_user",
            "targetRepositoryId": target_repository_id,
            "gateEvidence": delivery_refs,
            "decisions": enter_acceptance["decisions"],
            "g2Setup": g2_setup,
            "pilotEvidence": reviewed_evidence,
            "generatedModels": l0_generated_models,
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let delivery_decision = json!({
        "id": Uuid::new_v4().to_string(),
        "gate": "delivery",
        "actor": "business_specialist",
        "outcome": "accepted",
        "decidedAtMs": 10,
    });
    let mut delivery_decisions = waiting_delivery["decisions"].as_array().unwrap().clone();
    delivery_decisions.push(delivery_decision);
    let completed: Value = client
        .patch(&checkpoint_url)
        .bearer_auth("test-token")
        .json(&json!({
            "expectedRevision": waiting_delivery["revision"],
            "phase": "acceptance",
            "status": "complete",
            "targetRepositoryId": target_repository_id,
            "gateEvidence": waiting_delivery["gateEvidence"],
            "decisions": delivery_decisions,
            "g2Setup": g2_setup,
            "pilotEvidence": reviewed_evidence,
            "generatedModels": l0_generated_models,
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(completed["status"], "complete");
    assert!(
        !crate::ims_workflow::model_tool_allowed(
            &data,
            project_id,
            &target_repository_id,
            "create_process_model",
            &serde_json::Map::new(),
        )
        .unwrap()
    );

    let listed: Value = client
        .get(&url)
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listed["runs"][0]["id"], run_id.to_string());
    assert_eq!(
        listed["runs"][0]["baselineSha256"],
        expanded["baselineSha256"]
    );
    assert_eq!(listed["runs"][0]["revision"], completed["revision"]);
    assert_eq!(
        client.get(&url).send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        client
            .get(format!(
                "{}/v1/projects/{}/ims/runs/{run_id}",
                agent.url,
                Uuid::new_v4()
            ))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );

    drop(agent);
    let restarted = serve(make_router()).await;
    let restored: Value = client
        .get(format!(
            "{}/v1/projects/{project_id}/ims/runs/{run_id}",
            restarted.url
        ))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(restored, completed);
    let rerun_url = format!("{}/v1/projects/{project_id}/ims/runs", restarted.url);
    let rerun_id = Uuid::new_v4();
    let rerun_review = json!({
        "sourceChanges": "No plan or source snapshot changed.",
        "expectedChanges": "Recheck the approved support models and their handoffs.",
        "observedCurrentState": "Read-only 2c8 review completed; the current model IDs and navigation were recorded.",
    });
    let forked: Value = client
        .post(&rerun_url)
        .bearer_auth("test-token")
        .json(&json!({
            "runId": rerun_id.to_string(),
            "planSourceId": plan_id.to_string(),
            "sourceIds": [source_id.to_string()],
            "targetRepositoryId": target_repository_id,
            "sourceRunId": run_id.to_string(),
            "startPhase": "expansion",
            "rerunReview": rerun_review,
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(forked["phase"], "expansion");
    assert_eq!(forked["forkedFromRunId"], run_id.to_string());
    assert_eq!(forked["inheritedRunIds"], json!([run_id.to_string()]));
    assert_eq!(forked["rerunReview"], rerun_review);
    let inherited_gates = forked["gateEvidence"]
        .as_array()
        .unwrap()
        .iter()
        .map(|evidence| evidence["gate"].as_str().unwrap())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        inherited_gates,
        ["g0", "g1", "g2", "g3"].into_iter().collect(),
        "only prior gates required by the selected start phase are carried forward"
    );
    assert!(
        crate::ims_workflow::model_tool_allowed(
            &data,
            project_id,
            &target_repository_id,
            "create_process_model",
            &serde_json::Map::new(),
        )
        .unwrap(),
        "forked evidence remains pinned to immutable revisions from the source run"
    );

    let changed_baseline = client
        .post(&rerun_url)
        .bearer_auth("test-token")
        .json(&json!({
            "runId": Uuid::new_v4().to_string(),
            "planSourceId": source_id.to_string(),
            "sourceIds": [],
            "targetRepositoryId": target_repository_id,
            "sourceRunId": run_id.to_string(),
            "startPhase": "expansion",
            "rerunReview": rerun_review,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        changed_baseline.status(),
        StatusCode::CONFLICT,
        "an intermediate-phase fork must use the exact approved source baseline"
    );
    let restarted_at_g0: Value = client
        .post(&rerun_url)
        .bearer_auth("test-token")
        .json(&json!({
            "runId": Uuid::new_v4().to_string(),
            "planSourceId": source_id.to_string(),
            "sourceIds": [],
            "targetRepositoryId": target_repository_id,
            "sourceRunId": run_id.to_string(),
            "startPhase": "g0",
            "rerunReview": rerun_review,
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(restarted_at_g0["phase"], "g0");
    assert_eq!(restarted_at_g0["forkedFromRunId"], run_id.to_string());
    assert_eq!(restarted_at_g0["inheritedRunIds"], json!([]));
    assert_eq!(restarted_at_g0["gateEvidence"], json!([]));
    assert_eq!(restarted_at_g0["decisions"], json!([]));
    drop(restarted);
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn source_snapshots_are_private_bounded_immutable_and_persistent() {
    use std::os::unix::fs::symlink;
    use std::{fs, path::PathBuf};
    use uuid::Uuid;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("source-api-{}", Uuid::new_v4()));
    fs::create_dir_all(&root).unwrap();
    let data = root.join("Data");
    let make_router = || {
        crate::router_with_project_data(
            test_config("http://127.0.0.1:1", 5000, false, 1),
            Some(data.clone()),
        )
    };
    let agent = serve(make_router()).await;
    let other = serve(make_router()).await;
    let client = reqwest::Client::new();
    let projects = format!("{}/v1/projects", agent.url);
    let project: Value = client
        .post(&projects)
        .bearer_auth("test-token")
        .json(&json!({"name":"Synthetic"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = project["id"].as_str().unwrap();
    let another: Value = client
        .post(&projects)
        .bearer_auth("test-token")
        .json(&json!({"name":"Other"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let source_id = Uuid::new_v4();
    let url = format!("{projects}/{id}/sources/{source_id}");
    let other_url = format!("{}/v1/projects/{id}/sources/{source_id}", other.url);
    for request in [client.get(&url), client.put(&url).body("secret")] {
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    }
    assert_eq!(
        client
            .get(format!("{projects}/{id}/sources/not-a-uuid"))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        client
            .get(format!("{projects}/{id}/sources/%2e%2e%2fother"))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        client
            .get(format!("{projects}/{}/sources/{source_id}", Uuid::new_v4()))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        client
            .get(&url)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        client
            .put(&url)
            .bearer_auth("test-token")
            .body(vec![255])
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    let oversized = client
        .put(&url)
        .bearer_auth("test-token")
        .body(vec![b'x'; 4 * 1024 * 1024 + 1])
        .send()
        .await
        .unwrap();
    assert_eq!(oversized.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(oversized.headers()[header::CACHE_CONTROL], "no-store");
    let text = "\0".repeat(4 * 1024 * 1024);
    let known_url = format!("{projects}/{id}/sources/{}", Uuid::new_v4());
    let known: Value = client
        .put(&known_url)
        .bearer_auth("test-token")
        .body("abc")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        known["sha256"],
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let max_url = format!("{projects}/{id}/sources/{}", Uuid::new_v4());
    let max_result: Value = client
        .put(&max_url)
        .bearer_auth("test-token")
        .body(text.clone())
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(max_result["text"], text);
    assert_eq!(
        client
            .get(&max_url)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        max_result
    );
    let (a, b) = tokio::join!(
        client
            .put(&url)
            .bearer_auth("test-token")
            .body(text.clone())
            .send(),
        client
            .put(&other_url)
            .bearer_auth("test-token")
            .body("different")
            .send()
    );
    let mut statuses = [a.unwrap().status(), b.unwrap().status()];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::OK, StatusCode::CONFLICT]);
    let first: Value = client
        .get(&url)
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let stored = first["text"].as_str().unwrap();
    assert!(stored == text || stored == "different");
    assert_eq!(
        client
            .get(format!(
                "{projects}/{}/sources/{source_id}",
                another["id"].as_str().unwrap()
            ))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    let retry: Value = client
        .put(&url)
        .bearer_auth("test-token")
        .body(stored.to_owned())
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(first, retry);
    assert_eq!(first["sha256"].as_str().unwrap().len(), 64);
    drop(agent);
    drop(other);
    let restarted = serve(make_router()).await;
    let restarted_url = format!("{}/v1/projects/{id}/sources/{source_id}", restarted.url);
    assert_eq!(
        client
            .get(&restarted_url)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        first
    );
    let path = data
        .join("workspace-sources")
        .join(id)
        .join(format!("{source_id}.json"));
    let mut corrupt = first.clone();
    corrupt["text"] = json!("tampered");
    fs::write(&path, serde_json::to_vec(&corrupt).unwrap()).unwrap();
    assert_eq!(
        client
            .get(&restarted_url)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        client
            .put(&restarted_url)
            .bearer_auth("test-token")
            .body("replacement")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    fs::remove_file(&path).unwrap();
    let outside = root.join("outside");
    fs::write(&outside, "sentinel").unwrap();
    symlink(&outside, &path).unwrap();
    assert_eq!(
        client
            .put(&restarted_url)
            .bearer_auth("test-token")
            .body("replacement")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(fs::read_to_string(&outside).unwrap(), "sentinel");
    fs::remove_file(&path).unwrap();
    let temp_path = path
        .parent()
        .unwrap()
        .join(format!(".{}.new", Uuid::new_v4()));
    symlink(&outside, &temp_path).unwrap();
    assert_eq!(
        client
            .get(&restarted_url)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert!(
        fs::symlink_metadata(&temp_path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read_to_string(&outside).unwrap(), "sentinel");
    drop(restarted);
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn capabilities_are_authenticated_and_not_cached() {
    let agent = serve(crate::router_with_project_data(
        test_config("http://127.0.0.1:1", 5000, false, 1),
        None,
    ))
    .await;
    let client = reqwest::Client::new();
    let url = format!("{}/v1/capabilities", agent.url);
    for token in [None, Some("wrong")] {
        let mut request = client.get(&url);
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    }
    let response = client
        .get(url)
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"version": 1, "projectCreation": {"idempotencyKey": cfg!(unix)}, "selectedProjectSourceChat": true, "modelm8": {"webKeyStart": false},
            "providers": {"copilotChatOnly": {"experimental": true, "enabled": false, "serverTokenConfigured": null, "verification": "not_checked"}}})
    );
}

#[tokio::test]
async fn stop_modelm8_rejects_http_and_default_token() {
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let config = test_config("http://127.0.0.1:1", 5000, false, 1);
    let agent = serve(crate::router(config.clone())).await;
    let url = format!("{}/v1/modelm8/stop", agent.url);
    let response = client
        .post(&url)
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let mut default = config;
    default.agent_token = "dev-change-me".into();
    let agent = serve(crate::router(default)).await;
    let response = client
        .post(format!("{}/v1/modelm8/stop", agent.url))
        .bearer_auth("dev-change-me")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
}

#[derive(Default)]
struct MockState {
    replies: VecDeque<Value>,
    chats: Vec<Value>,
    tools: Vec<Value>,
    write_blocked: bool,
    missing_model: bool,
    extra_model: bool,
    tag_requests: usize,
    tags_response: Option<(StatusCode, Value)>,
    sse_tools: bool,
    malformed_tool: bool,
    tool_delay_ms: u64,
    mcp_methods: Vec<String>,
    source_results: HashMap<String, Value>,
    rpc_error: Option<String>,
    show_response: Option<Value>,
}

async fn show(State(state): State<Shared>) -> (StatusCode, Json<Value>) {
    match &state.lock().unwrap().show_response {
        Some(body) => (StatusCode::OK, Json(body.clone())),
        None => (StatusCode::NOT_FOUND, Json(json!({"error": "no details"}))),
    }
}

type Shared = Arc<Mutex<MockState>>;

async fn tags(State(state): State<Shared>) -> (StatusCode, Json<Value>) {
    let mut state = state.lock().unwrap();
    state.tag_requests += 1;
    if let Some((status, body)) = &state.tags_response {
        return (*status, Json(body.clone()));
    }
    (
        StatusCode::OK,
        Json(if state.missing_model {
            json!({"models": []})
        } else if state.extra_model {
            json!({"models": [{"name": "test-model"}, {"name": "other-model"}]})
        } else {
            json!({"models": [{"name": "test-model"}]})
        }),
    )
}

async fn chat(State(state): State<Shared>, Json(body): Json<Value>) -> (StatusCode, Json<Value>) {
    let mut state = state.lock().unwrap();
    state.chats.push(body);
    match state.replies.pop_front() {
        // One line that is also the last one serves a streamed request too.
        Some(message) => (
            StatusCode::OK,
            Json(json!({"message": message, "done": true})),
        ),
        None => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": "No mock reply"})),
        ),
    }
}

async fn mcp(State(state): State<Shared>, Json(body): Json<Value>) -> Response {
    let method = body["method"].as_str().unwrap();
    state.lock().unwrap().mcp_methods.push(method.to_string());
    if body["method"] == "notifications/initialized" {
        return StatusCode::ACCEPTED.into_response();
    }
    if method == "tools/call" {
        let delay = state.lock().unwrap().tool_delay_ms;
        if delay > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
        }
        if state.lock().unwrap().malformed_tool {
            return ([(header::CONTENT_TYPE, "application/json")], "{invalid").into_response();
        }
    }
    let result = if body["method"] == "initialize" {
        json!({
            "protocolVersion": "2025-11-25",
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "mock-modelm8", "version": "1.0"}
        })
    } else if body["method"] == "tools/call" {
        let mut state = state.lock().unwrap();
        let params = body["params"].clone();
        state.tools.push(params.clone());
        if let Some(message) = &state.rpc_error {
            return Json(json!({"jsonrpc": "2.0", "id": body["id"],
                "error": {"code": -32603, "message": message, "data": {"secret": message}}}))
            .into_response();
        }
        if let Some(result) = state.source_results.get(params["name"].as_str().unwrap()) {
            let response = json!({"jsonrpc": "2.0", "id": body["id"], "result": result});
            return Json(response).into_response();
        }
        match params["name"].as_str().unwrap() {
            "list_repositories" => json!({
                "content": [{"type": "text", "text": "repos"}],
                "structuredContent": [{"name": "Test Repo", "uuid": REPO_ID}]
            }),
            "search_documents" if state.write_blocked => json!({
                "isError": true,
                "content": [{"type": "text", "text": "Write blocked"}]
            }),
            "search_documents" => json!({"content": [{"type": "text", "text": "Dokument A"}]}),
            "review_process_model" => json!({"content": [{"type": "text", "text": "Metodfel"}]}),
            name => panic!("Unexpected tool {name}"),
        }
    } else {
        json!({})
    };
    let response = json!({"jsonrpc": "2.0", "id": body["id"], "result": result});
    if method == "tools/call" && state.lock().unwrap().sse_tools {
        let json = serde_json::to_string_pretty(&response).unwrap();
        let data = json
            .lines()
            .map(|line| format!("data: {line}\n"))
            .collect::<String>();
        return (
            [(header::CONTENT_TYPE, "text/event-stream")],
            format!(": keep-alive\n{data}\n"),
        )
            .into_response();
    }
    Json(response).into_response()
}

struct TestServer {
    url: String,
    task: JoinHandle<()>,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn serve(router: Router) -> TestServer {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    TestServer { url, task }
}

async fn setup(state: Shared, max_tool_rounds: usize) -> (TestServer, TestServer) {
    setup_with_llm(state, max_tool_rounds, true).await
}

async fn setup_with_llm(
    state: Shared,
    max_tool_rounds: usize,
    use_llm: bool,
) -> (TestServer, TestServer) {
    let mock = Router::new()
        .route("/api/tags", get(tags))
        .route("/api/chat", post(chat))
        .route("/api/show", post(show))
        .route("/mcp", post(mcp))
        .with_state(state);
    let mock = serve(mock).await;
    let config = test_config(&mock.url, 5000, use_llm, max_tool_rounds);
    let agent = serve(crate::router(config)).await;
    (mock, agent)
}

async fn setup_source(state: Shared) -> (TestServer, TestServer) {
    let mock = Router::new()
        .route("/api/tags", get(tags))
        .route("/api/chat", post(chat))
        .route("/mcp", post(mcp))
        .with_state(state);
    let mock = serve(mock).await;
    let mut config = test_config(&mock.url, 5000, true, 6);
    config.source_grounded = true;
    let agent = serve(crate::router(config)).await;
    (mock, agent)
}

fn test_config(url: &str, mcp_timeout_ms: u64, use_llm: bool, max_tool_rounds: usize) -> Config {
    Config {
        logins: Default::default(),
        port: 0,
        agent_token: "test-token".into(),
        cors_origin: None,
        modelm8_url: format!("{url}/mcp"),
        modelm8_command: None,
        modelm8_process: None,
        mcp_timeout_ms,
        ollama_base_url: url.to_string(),
        ollama_model: "test-model".into(),
        ollama_timeout_ms: 5000,
        use_llm,
        max_tool_rounds,
        source_grounded: false,
        copilot: None,
    }
}

#[tokio::test]
async fn changes_need_a_token_and_start_from_now_without_since() {
    let agent = serve(crate::router(test_config(
        "http://127.0.0.1:1",
        100,
        false,
        1,
    )))
    .await;
    let client = reqwest::Client::new();
    let url = format!("{}/v1/changes", agent.url);
    assert_eq!(
        client.get(&url).send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        client
            .get(format!("{url}?since=x"))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    let now: serde_json::Value = client
        .get(&url)
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let latest = now["latest"].as_u64().unwrap();
    assert_eq!(now["changes"], json!([]));
    let waiting = {
        let client = client.clone();
        let url = url.clone();
        tokio::spawn(async move {
            // Other tests record changes too, so the answers are followed until ours comes.
            let mut since = latest;
            loop {
                let answer: serde_json::Value = client
                    .get(format!("{url}?since={since}&wait=5"))
                    .bearer_auth("test-token")
                    .send()
                    .await
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                if let Some(found) = answer["changes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|c| c["repositoryId"] == "repo-http")
                {
                    return found.clone();
                }
                since = answer["latest"].as_u64().unwrap();
            }
        })
    };
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    crate::changes::record(
        "repo-http",
        "update_titles",
        &json!({"modelId": "6f1d7b0e-2c8a-4a53-9a39-0d3a1f5e7c12"}),
    );
    let found = waiting.await.unwrap();
    assert_eq!(found["tool"], "update_titles");
    assert_eq!(
        found["targets"]["modelId"],
        json!(["6f1d7b0e-2c8a-4a53-9a39-0d3a1f5e7c12"])
    );
}

#[tokio::test]
async fn approval_requests_require_a_token_an_open_question_and_a_session() {
    let agent = serve(crate::router(test_config(
        "http://127.0.0.1:1",
        100,
        false,
        1,
    )))
    .await;
    let client = reqwest::Client::new();
    let approval = format!("{}/v1/approvals/{}", agent.url, uuid::Uuid::new_v4());
    let answer = json!({"sessionId": "session", "approve": true});
    let unauthorized = client.post(&approval).json(&answer).send().await.unwrap();
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    let unknown = client
        .post(&approval)
        .bearer_auth("test-token")
        .json(&answer)
        .send()
        .await
        .unwrap();
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
    for body in [
        json!({"sessionId": "session"}),
        json!({"sessionId": "session", "approve": "yes"}),
        json!({"sessionId": "session", "approve": true, "arguments": {}}),
        json!({"sessionId": "session", "approve": false, "forSession": true}),
    ] {
        let invalid = client
            .post(&approval)
            .bearer_auth("test-token")
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(invalid.status(), StatusCode::BAD_REQUEST, "{body}");
    }
    let state = format!("{}/v1/session/approval?sessionId=session", agent.url);
    let revoke = format!("{}/v1/session/approval/revoke", agent.url);
    let body = json!({"sessionId": "session"});
    let unauthorized = client.get(&state).send().await.unwrap();
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    let unauthorized = client.post(&revoke).json(&body).send().await.unwrap();
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    let read = client.get(&state).bearer_auth("test-token").send().await;
    let read: serde_json::Value = read.unwrap().json().await.unwrap();
    assert_eq!(read, json!({"sessionId": "session", "active": false}));
    let revoked = client
        .post(&revoke)
        .bearer_auth("test-token")
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(revoked.status(), StatusCode::OK);
    let revoked: serde_json::Value = revoked.json().await.unwrap();
    assert_eq!(revoked, json!({"revoked": false}));
    let progress = format!("{}/v1/chat/progress", agent.url);
    let query = format!("{progress}?sessionId=session");
    let unauthorized = client.get(&query).send().await.unwrap();
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    for invalid in [progress.clone(), format!("{query}&other=1")] {
        let invalid = client.get(invalid).bearer_auth("test-token").send().await;
        assert_eq!(invalid.unwrap().status(), StatusCode::BAD_REQUEST);
    }
    let idle = client.get(&query).bearer_auth("test-token").send().await;
    let idle: serde_json::Value = idle.unwrap().json().await.unwrap();
    assert_eq!(idle, json!({"sessionId": "session", "running": false}));
    let stop = format!("{}/v1/chat/stop", agent.url);
    let unauthorized = client.post(&stop).json(&body).send().await.unwrap();
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    let idle = client
        .post(&stop)
        .bearer_auth("test-token")
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(idle.status(), StatusCode::NOT_FOUND);
    let without_session = client
        .post(format!("{}/v1/chat", agent.url))
        .bearer_auth("test-token")
        .json(&json!({
            "message": "Hej", "interactiveApproval": true,
            "context": {"repositoryId": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"}
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(without_session.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_running_chat_can_be_stopped_while_the_model_works() {
    stop_a_waiting_chat(false).await;
}

#[tokio::test]
async fn a_stopped_source_grounded_chat_keeps_the_question_in_history() {
    stop_a_waiting_chat(true).await;
}

async fn stop_a_waiting_chat(source_grounded: bool) {
    let asked = Arc::new(tokio::sync::Notify::new());
    let slow = asked.clone();
    let mock = serve(
        axum::Router::new()
            .route(
                "/api/tags",
                axum::routing::get(|| async {
                    axum::Json(json!({"models": [{"name": "test-model"}]}))
                }),
            )
            .route(
                "/api/chat",
                axum::routing::post(move || {
                    let slow = slow.clone();
                    async move {
                        slow.notify_one();
                        std::future::pending::<axum::Json<serde_json::Value>>().await
                    }
                }),
            ),
    )
    .await;
    let mut config = test_config(&mock.url, 5000, true, 3);
    config.ollama_timeout_ms = 60_000;
    config.source_grounded = source_grounded;
    let agent = serve(crate::router(config)).await;
    let client = reqwest::Client::new();
    let session = uuid::Uuid::new_v4().to_string();
    let chat = tokio::spawn(
        client
            .post(format!("{}/v1/chat", agent.url))
            .bearer_auth("test-token")
            .json(&json!({
                "sessionId": session, "message": "Hej", "interactiveApproval": true,
                "context": {"repositoryId": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"}
            }))
            .send(),
    );
    asked.notified().await;
    let progress: serde_json::Value = client
        .get(format!(
            "{}/v1/chat/progress?sessionId={session}",
            agent.url
        ))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(progress["running"], true, "{progress}");
    assert_eq!(progress["steps"], json!([]), "{progress}");
    assert_eq!(progress["phase"], "model", "{progress}");
    let stopping = client
        .post(format!("{}/v1/chat/stop", agent.url))
        .bearer_auth("test-token")
        .json(&json!({"sessionId": session}))
        .send()
        .await
        .unwrap();
    assert_eq!(stopping.status(), StatusCode::ACCEPTED);
    let reply: serde_json::Value = tokio::time::timeout(std::time::Duration::from_secs(10), chat)
        .await
        .expect("the stopped chat must answer at once")
        .unwrap()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reply["reply"], "Svaret avbröts.", "{reply}");
    let history = crate::sessions::get_session_turns(&session).unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].content, "Hej");
    assert_eq!(history[1].content, "Svaret avbröts.");
}

#[tokio::test]
async fn rejected_provider_chat_creates_no_session_record() {
    let config = test_config("http://127.0.0.1:1", 100, true, 1);
    let session = uuid::Uuid::new_v4().to_string();
    let request: crate::chat::ChatRequest = serde_json::from_value(json!({
        "sessionId": session, "message": "Hej", "expectedProvider": "ollama",
        "context": {"repositoryId": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"}
    }))
    .unwrap();
    let response = crate::chat::handle_chat(&config, &request, None, None).await;
    assert!(response.error.unwrap().starts_with("__SESSION_CONFLICT__:"));
    assert!(
        crate::sessions::read_model_selection(&session)
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn web_assets_require_numeric_loopback_and_a_nondefault_token() {
    let client = reqwest::Client::new();
    let mut config = test_config("http://127.0.0.1:1", 5000, false, 1);
    config.agent_token = "dev-change-me".into();
    let disabled = serve(crate::router(config)).await;
    assert_eq!(
        client
            .get(format!("{}/ui/", disabled.url))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );

    let agent = serve(crate::router(test_config(
        "http://127.0.0.1:1",
        5000,
        false,
        1,
    )))
    .await;
    for (path, content_type) in [
        ("/ui/", "text/html"),
        ("/ui/app.js", "text/javascript"),
        ("/ui/style.css", "text/css"),
    ] {
        let url = format!("{}{path}", agent.url);
        let response = client.get(&url).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(
            response.headers()[header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .starts_with(content_type)
        );
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(
            response.headers()[header::X_CONTENT_TYPE_OPTIONS],
            "nosniff"
        );
        assert!(
            response.headers()[header::CONTENT_SECURITY_POLICY]
                .to_str()
                .unwrap()
                .contains("frame-ancestors 'none'")
        );
        let response = client
            .get(&url)
            .header(header::HOST, "attacker.example:8787")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
}

#[tokio::test]
async fn browser_origins_require_explicit_cors_configuration() {
    let client = reqwest::Client::new();
    for configured in [None, Some("https://trusted.example")] {
        let mut config = test_config("http://127.0.0.1:1", 5000, false, 1);
        config.cors_origin = configured.map(|origin| origin.parse().unwrap());
        let agent = serve(crate::router(config)).await;
        let url = format!("{}/v1/capabilities", agent.url);
        let native = client
            .get(&url)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap();
        assert_eq!(native.status(), StatusCode::OK);
        for origin in ["https://trusted.example", "https://untrusted.example"] {
            let preflight = client
                .request(reqwest::Method::OPTIONS, &url)
                .header(header::ORIGIN, origin)
                .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
                .header(
                    header::ACCESS_CONTROL_REQUEST_HEADERS,
                    "authorization,content-type,idempotency-key",
                )
                .send()
                .await
                .unwrap();
            let allowed = configured == Some(origin);
            assert_eq!(
                preflight
                    .headers()
                    .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                    .and_then(|value| value.to_str().ok()),
                configured
            );
            if allowed {
                assert_eq!(
                    preflight.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
                    origin
                );
                assert!(
                    preflight.headers()[header::ACCESS_CONTROL_ALLOW_METHODS]
                        .to_str()
                        .unwrap()
                        .contains("POST")
                );
                let headers = preflight.headers()[header::ACCESS_CONTROL_ALLOW_HEADERS]
                    .to_str()
                    .unwrap();
                for name in ["authorization", "content-type", "idempotency-key"] {
                    assert!(headers.contains(name));
                }
            }
            let response = client
                .get(&url)
                .header(header::ORIGIN, origin)
                .bearer_auth("test-token")
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(
                response
                    .headers()
                    .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                    .and_then(|value| value.to_str().ok()),
                configured
            );
        }
        assert_eq!(
            client.get(&url).send().await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn project_api_child() {
    let Some(data) = std::env::var_os("JAINE_PROJECT_API_CHILD_DATA") else {
        return;
    };
    use std::io::Write;
    if std::env::var_os("JAINE_PROJECT_API_PERSIST").is_some() {
        crate::sessions::enable_persistence(std::path::Path::new(&data), false).unwrap();
        if crate::sessions::read_project("synthetic-restart")
            .unwrap()
            .is_none()
        {
            crate::sessions::append_session_turn(
                "synthetic-restart",
                crate::sessions::TurnRole::User,
                "synthetic",
            )
            .unwrap();
        }
    }
    let config = test_config("http://127.0.0.1:1", 5000, false, 1);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    println!("PROJECT_URL=http://{}", listener.local_addr().unwrap());
    std::io::stdout().flush().unwrap();
    axum::serve(
        listener,
        crate::router_with_project_data(config, Some(data.into())),
    )
    .await
    .unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn project_api_survives_process_restart() {
    use std::io::{BufRead, BufReader};
    use std::path::PathBuf;
    use std::process::{Child, Command, Stdio};

    struct Server(Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("project-api-restart-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let start = |persist: bool| {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "integration_tests::project_api_child",
                "--nocapture",
            ])
            .env("JAINE_PROJECT_API_CHILD_DATA", root.join("Data"))
            .stdout(Stdio::piped());
        if persist {
            command.env("JAINE_PROJECT_API_PERSIST", "1");
        } else {
            command.env_remove("JAINE_PROJECT_API_PERSIST");
        }
        let mut child = command.spawn().unwrap();
        let output = child.stdout.take().unwrap();
        let mut reader = BufReader::new(output);
        let mut line = String::new();
        let url = loop {
            line.clear();
            assert_ne!(
                reader.read_line(&mut line).unwrap(),
                0,
                "server did not start"
            );
            if let Some((_, url)) = line.split_once("PROJECT_URL=") {
                break url.trim().to_owned();
            }
        };
        (Server(child), url)
    };
    let client = reqwest::Client::new();
    let (server, url) = start(true);
    let created = client
        .post(format!("{url}/v1/projects"))
        .bearer_auth("test-token")
        .header("Idempotency-Key", "synthetic-restart-key")
        .json(&json!({"name":"Synthetic restart", "description":"isolated"}))
        .send()
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::CREATED);
    let project: Value = created.json().await.unwrap();
    let response = client
        .post(format!("{url}/v1/session/project"))
        .bearer_auth("test-token")
        .json(&json!({"sessionId":"synthetic-restart","projectId":project["id"]}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let id = project["id"].as_str().unwrap();
    let source_id = uuid::Uuid::new_v4().to_string();
    assert_eq!(
        client
            .put(format!("{url}/v1/projects/{id}/sources/{source_id}"))
            .bearer_auth("test-token")
            .body("synthetic process restart")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let artifact_url = format!("{url}/v1/projects/{id}/artifacts/state");
    let artifact: Value = client
        .put(&artifact_url)
        .bearer_auth("test-token")
        .json(&json!({"revision":"new","text":"synthetic"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let (other_server, other_url) = start(false);
    let other_artifact_url = format!("{other_url}/v1/projects/{id}/artifacts/state");
    let first_new = format!("{url}/v1/projects/{id}/artifacts/race");
    let second_new = format!("{other_url}/v1/projects/{id}/artifacts/race");
    let create = json!({"revision":"new","text":"synthetic"});
    let (a, b) = tokio::join!(
        client
            .put(&first_new)
            .bearer_auth("test-token")
            .json(&create)
            .send(),
        client
            .put(&second_new)
            .bearer_auth("test-token")
            .json(&create)
            .send()
    );
    let statuses = [a.unwrap().status(), b.unwrap().status()];
    assert_eq!(statuses.iter().filter(|s| **s == StatusCode::OK).count(), 1);
    assert_eq!(
        statuses
            .iter()
            .filter(|s| **s == StatusCode::CONFLICT)
            .count(),
        1
    );
    let update = json!({"revision":artifact["revision"],"text":"updated"});
    let (a, b) = tokio::join!(
        client
            .put(&artifact_url)
            .bearer_auth("test-token")
            .json(&update)
            .send(),
        client
            .put(&other_artifact_url)
            .bearer_auth("test-token")
            .json(&update)
            .send()
    );
    let statuses = [a.unwrap().status(), b.unwrap().status()];
    assert_eq!(statuses.iter().filter(|s| **s == StatusCode::OK).count(), 1);
    assert_eq!(
        statuses
            .iter()
            .filter(|s| **s == StatusCode::CONFLICT)
            .count(),
        1
    );
    drop(other_server);
    drop(server);
    let (server, url) = start(true);
    assert_eq!(
        client
            .get(format!("{url}/v1/projects/{id}/sources"))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        json!({"sources":[source_id],"next_cursor":null})
    );
    let response = client
        .get(format!(
            "{url}/v1/session/history?sessionId=synthetic-restart"
        ))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"sessionId":"synthetic-restart","turns":[{"role":"user","content":"synthetic"}]})
    );
    let response = client
        .get(format!(
            "{url}/v1/session/project?sessionId=synthetic-restart"
        ))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.json::<Value>().await.unwrap()["projectId"],
        project["id"]
    );
    let artifact = client
        .get(format!("{url}/v1/projects/{id}/artifacts/state"))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(artifact.status(), StatusCode::OK);
    let updated = artifact.json::<Value>().await.unwrap();
    assert_eq!(updated["text"], "updated");
    let history: Value = client
        .get(format!("{url}/v1/projects/{id}/artifacts/state/revisions"))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        history["revisions"],
        json!([updated["revision"], update["revision"]])
    );
    let revision_url = format!(
        "{url}/v1/projects/{id}/artifacts/state/revisions/{}",
        update["revision"].as_str().unwrap()
    );
    assert_eq!(
        client.get(&revision_url).send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    let old = client
        .get(&revision_url)
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(old.status(), StatusCode::OK);
    assert_eq!(old.headers()[header::CACHE_CONTROL], "no-store");
    let old: Value = old.json().await.unwrap();
    assert_eq!(old["text"], "synthetic");
    let restored = client
        .put(format!("{url}/v1/projects/{id}/artifacts/state"))
        .bearer_auth("test-token")
        .json(&json!({"revision":updated["revision"],"text":old["text"]}))
        .send()
        .await
        .unwrap();
    assert_eq!(restored.status(), StatusCode::OK);
    let restored: Value = restored.json().await.unwrap();
    assert_eq!(restored["text"], old["text"]);
    assert_eq!(restored["sha256"], old["sha256"]);
    assert_ne!(restored["revision"], updated["revision"]);
    let history: Value = client
        .get(format!("{url}/v1/projects/{id}/artifacts/state/revisions"))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        history["revisions"],
        json!([
            restored["revision"],
            updated["revision"],
            update["revision"]
        ])
    );
    let retry = client
        .post(format!("{url}/v1/projects"))
        .bearer_auth("test-token")
        .header("Idempotency-Key", "synthetic-restart-key")
        .json(&json!({"name":"Synthetic restart", "description":"isolated"}))
        .send()
        .await
        .unwrap();
    assert_eq!(retry.status(), StatusCode::CREATED);
    assert_eq!(retry.json::<Value>().await.unwrap(), project);
    let response = client
        .get(format!(
            "{url}/v1/projects/{}",
            project["id"].as_str().unwrap()
        ))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.json::<Value>().await.unwrap(), project);
    let response = client
        .get(format!("{url}/v1/projects"))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"projects":[project]})
    );
    drop(server);
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn session_project_api_validates_and_binds_without_network() {
    use std::fs;
    use std::path::PathBuf;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("session-project-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&root).unwrap();
    let data = root.join("Data");
    let mock_state = Arc::new(Mutex::new(MockState::default()));
    let mock = serve(
        Router::new()
            .route("/api/tags", get(tags))
            .route("/mcp", post(mcp))
            .with_state(mock_state.clone()),
    )
    .await;
    let agent = serve(crate::router_with_project_data(
        test_config(&mock.url, 1000, true, 1),
        Some(data.clone()),
    ))
    .await;
    let client = reqwest::Client::new();
    let endpoint = format!("{}/v1/session/project", agent.url);
    let id = format!("synthetic-{}", uuid::Uuid::new_v4());
    crate::sessions::append_session_turn(&id, crate::sessions::TurnRole::User, "synthetic")
        .unwrap();

    let unauthorized = client.post(&endpoint).body("secret").send().await.unwrap();
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(unauthorized.headers()[header::CACHE_CONTROL], "no-store");
    let unauthorized_get = client.get(&endpoint).send().await.unwrap();
    assert_eq!(unauthorized_get.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        unauthorized_get.headers()[header::CACHE_CONTROL],
        "no-store"
    );
    let unsupported = client.put(&endpoint).send().await.unwrap();
    assert_eq!(unsupported.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(unsupported.headers()[header::CACHE_CONTROL], "no-store");
    let preflight = client
        .request(reqwest::Method::OPTIONS, &endpoint)
        .header(header::ORIGIN, "http://synthetic.invalid")
        .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
        .send()
        .await
        .unwrap();
    assert_eq!(preflight.headers()[header::CACHE_CONTROL], "no-store");
    let invalid_query = client
        .get(format!("{endpoint}?sessionId=x&sessionId=y"))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(invalid_query.status(), StatusCode::BAD_REQUEST);
    assert_eq!(invalid_query.headers()[header::CACHE_CONTROL], "no-store");
    let oversized = client
        .post(&endpoint)
        .bearer_auth("test-token")
        .body("x".repeat(33_000))
        .send()
        .await
        .unwrap();
    assert_eq!(oversized.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(oversized.headers()[header::CACHE_CONTROL], "no-store");

    let read = || {
        client
            .get(format!("{endpoint}?sessionId={id}"))
            .bearer_auth("test-token")
    };
    let initial = read().send().await.unwrap();
    assert_eq!(initial.status(), StatusCode::OK);
    assert_eq!(initial.headers()[header::CACHE_CONTROL], "no-store");
    assert!(initial.json::<Value>().await.unwrap()["projectId"].is_null());
    let unknown = client
        .get(format!("{endpoint}?sessionId=unknown"))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);

    let post = |session: &str, project: &str| {
        client
            .post(&endpoint)
            .bearer_auth("test-token")
            .json(&json!({"sessionId":session,"projectId":project}))
    };
    let nonexistent = uuid::Uuid::new_v4().to_string();
    assert_eq!(
        post("unknown", &nonexistent).send().await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    assert!(!data.exists());
    assert_eq!(
        post(&id, "NOT-A-UUID").send().await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        post(&id, &nonexistent).send().await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    assert!(read().send().await.unwrap().json::<Value>().await.unwrap()["projectId"].is_null());
    let projects = format!("{}/v1/projects", agent.url);
    let mut ids = Vec::new();
    for name in ["synthetic one", "synthetic two"] {
        let response = client
            .post(&projects)
            .bearer_auth("test-token")
            .json(&json!({"name":name}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CREATED);
        ids.push(
            response.json::<Value>().await.unwrap()["id"]
                .as_str()
                .unwrap()
                .to_owned(),
        );
    }
    assert_eq!(
        post(&id, &ids[0].to_uppercase())
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    let (a, b) = tokio::join!(post(&id, &ids[0]).send(), post(&id, &ids[1]).send());
    let statuses = [a.unwrap().status(), b.unwrap().status()];
    assert_eq!(statuses.iter().filter(|s| **s == StatusCode::OK).count(), 1);
    assert_eq!(
        statuses
            .iter()
            .filter(|s| **s == StatusCode::CONFLICT)
            .count(),
        1
    );
    let chosen = read().send().await.unwrap().json::<Value>().await.unwrap()["projectId"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        post(&id, &chosen).send().await.unwrap().status(),
        StatusCode::OK
    );
    let other = ids.iter().find(|p| **p != chosen).unwrap();
    assert_eq!(
        post(&id, other).send().await.unwrap().status(),
        StatusCode::CONFLICT
    );

    fs::write(
        data.join("projects").join(format!("{chosen}.json")),
        b"{synthetic-corrupt",
    )
    .unwrap();
    let corrupted = post(&id, &chosen).send().await.unwrap();
    assert_eq!(corrupted.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(corrupted.headers()[header::CACHE_CONTROL], "no-store");
    assert!(
        !corrupted
            .text()
            .await
            .unwrap()
            .contains("synthetic-corrupt")
    );
    assert_eq!(
        read().send().await.unwrap().json::<Value>().await.unwrap()["projectId"],
        chosen
    );
    fs::remove_file(data.join("projects").join(format!("{chosen}.json"))).unwrap();
    assert_eq!(
        post(&id, &chosen).send().await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        read().send().await.unwrap().json::<Value>().await.unwrap()["projectId"],
        chosen
    );
    let unavailable = serve(crate::router_with_project_data(
        test_config("http://secret.invalid", 1000, true, 1),
        None,
    ))
    .await;
    let failed = client
        .post(format!("{}/v1/session/project", unavailable.url))
        .bearer_auth("test-token")
        .json(&json!({"sessionId": id, "projectId": chosen}))
        .send()
        .await
        .unwrap();
    assert_eq!(failed.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(failed.headers()[header::CACHE_CONTROL], "no-store");
    assert!(!failed.text().await.unwrap().contains("secret"));
    assert_eq!(mock_state.lock().unwrap().tag_requests, 0);
    assert!(mock_state.lock().unwrap().mcp_methods.is_empty());
    crate::sessions::clear_session(&id).unwrap();
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn artifact_api_is_isolated_bounded_and_fail_closed() {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::PathBuf;
    use uuid::Uuid;

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("artifact-api-{}", Uuid::new_v4()));
    fs::create_dir_all(&root).unwrap();
    let data = root.join("Data");
    let agent = serve(crate::router_with_project_data(
        test_config("http://127.0.0.1:1", 5000, false, 1),
        Some(data.clone()),
    ))
    .await;
    let client = reqwest::Client::new();
    let projects = format!("{}/v1/projects", agent.url);
    let mut ids = Vec::new();
    for name in ["one", "two"] {
        let project: Value = client
            .post(&projects)
            .bearer_auth("test-token")
            .json(&json!({"name":name}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        ids.push(project["id"].as_str().unwrap().to_owned());
    }
    let url = format!("{projects}/{}/artifacts/state", ids[0]);
    let history_url = format!("{url}/revisions");
    assert_eq!(
        client.get(&history_url).send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        client
            .get(&history_url)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        client
            .get(format!("{history_url}/bad"))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        client
            .get(format!(
                "{projects}/{}/artifacts/state/revisions",
                Uuid::new_v4()
            ))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        client.get(&url).send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        client
            .put(&url)
            .json(&json!({"revision":"new","text":"private"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        client
            .get(&url)
            .bearer_auth("wrong-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        client
            .get(&url)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    for name in ["CATALOG.md", "SOURCE-MAP.md", "STATE.md", "GAPS.md"] {
        let artifact_url = format!("{projects}/{}/artifacts/{name}", ids[0]);
        let created = client
            .put(&artifact_url)
            .bearer_auth("test-token")
            .json(&json!({"revision":"new","text":format!("synthetic {name}")}))
            .send()
            .await
            .unwrap();
        assert_eq!(created.status(), StatusCode::OK, "{name}");
        let created: Value = created.json().await.unwrap();
        assert_eq!(created["name"], name);
        assert_eq!(created["text"], format!("synthetic {name}"));
        use sha2::{Digest, Sha256};
        let expected_digest: String = Sha256::digest(format!("synthetic {name}").as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(created["sha256"], expected_digest);
        let fetched = client
            .get(&artifact_url)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap();
        assert_eq!(fetched.status(), StatusCode::OK, "{name}");
        assert_eq!(fetched.json::<Value>().await.unwrap(), created);
    }
    let upper_url = format!("{projects}/{}/artifacts/STATE.md", ids[0]);
    let lower_url = format!("{projects}/{}/artifacts/state.md", ids[0]);
    let upper = client
        .get(&upper_url)
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(upper.status(), StatusCode::OK);
    let upper: Value = upper.json().await.unwrap();
    let lower = client
        .put(&lower_url)
        .bearer_auth("test-token")
        .json(&json!({"revision":"new","text":"lower"}))
        .send()
        .await
        .unwrap();
    assert_eq!(lower.status(), StatusCode::OK);
    let lower: Value = lower.json().await.unwrap();
    assert_eq!(lower["text"], "lower");
    assert_eq!(
        client
            .get(&upper_url)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        upper
    );
    assert_eq!(
        client
            .get(&lower_url)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        lower
    );
    let dir = data.join("workspace").join(&ids[0]);
    let upper_path = dir.join("53544154452e6d64.json");
    let lower_path = dir.join("73746174652e6d64.json");
    assert_ne!(
        upper_path.file_name().unwrap().to_ascii_lowercase(),
        lower_path.file_name().unwrap().to_ascii_lowercase()
    );
    for (path, filename, artifact) in [
        (&upper_path, "53544154452e6d64.json", &upper),
        (&lower_path, "73746174652e6d64.json", &lower),
    ] {
        let head: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let record = data
            .join("workspace-history")
            .join(&ids[0])
            .join(filename)
            .join(format!("{}.json", head["record_id"].as_str().unwrap()));
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(record).unwrap()).unwrap()["artifact"],
            *artifact
        );
    }
    let updated = client
        .put(&lower_url)
        .bearer_auth("test-token")
        .json(&json!({"revision":lower["revision"],"text":"updated lower"}))
        .send()
        .await
        .unwrap();
    assert_eq!(updated.status(), StatusCode::OK);
    assert_eq!(
        updated.json::<Value>().await.unwrap()["text"],
        "updated lower"
    );
    assert_eq!(
        client
            .get(&upper_url)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        upper
    );
    let longest = "Z".repeat(64);
    let longest_url = format!("{projects}/{}/artifacts/{longest}", ids[0]);
    assert_eq!(
        client
            .put(&longest_url)
            .bearer_auth("test-token")
            .json(&json!({"revision":"new","text":"long name"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert!(dir.join(format!("{}.json", "5a".repeat(64))).is_file());
    for suffix in [
        "%2e%2e",
        ".hidden",
        "_hidden",
        "-hidden",
        "%2e%2e%2Foutside",
        "nested%2Ffile",
        "%2Fetc%2Fpasswd",
        "a%5cb",
        "A%3Ab",
        "a%00b",
        "%C3%A5",
        &"a".repeat(65),
    ] {
        let result = client
            .put(format!("{projects}/{}/artifacts/{suffix}", ids[0]))
            .bearer_auth("test-token")
            .json(&json!({"revision":"new","text":"x"}))
            .send()
            .await
            .unwrap();
        assert_eq!(
            result.status(),
            if suffix == "%2e%2e" {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::BAD_REQUEST
            },
            "{suffix}"
        );
    }
    let missing = format!("{projects}/{}/artifacts/state", Uuid::new_v4());
    assert_eq!(
        client
            .put(&missing)
            .bearer_auth("test-token")
            .json(&json!({"revision":"new","text":"x"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    for body in [
        json!({"text":"x"}),
        json!({"revision":"bad","text":"x"}),
        json!({"revision":"new","text":"x".repeat(512 * 1024 + 1)}),
        json!({"revision":"new","text":"å".repeat(262145)}),
        json!({"revision":"new","text":"x","path":"/etc/passwd"}),
    ] {
        assert_eq!(
            client
                .put(&url)
                .bearer_auth("test-token")
                .json(&body)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        client
            .put(&url)
            .bearer_auth("test-token")
            .body(vec![b'x'; 512 * 1024 * 6 + 1025])
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
    let created = client
        .put(&url)
        .bearer_auth("test-token")
        .json(&json!({"revision":"new","text":"x".repeat(512 * 1024)}))
        .send()
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::OK);
    assert_eq!(created.headers()[header::CACHE_CONTROL], "no-store");
    let created: Value = created.json().await.unwrap();
    assert_eq!(created["text"].as_str().unwrap().len(), 512 * 1024);
    let bounded = format!("{projects}/{}/artifacts/bounded", ids[0]);
    let mut revision = "new".to_owned();
    let mut written = Vec::new();
    for _ in 0..130 {
        let response = client
            .put(&bounded)
            .bearer_auth("test-token")
            .json(&json!({"revision":revision,"text":"x"}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        revision = response.json::<Value>().await.unwrap()["revision"]
            .as_str()
            .unwrap()
            .to_owned();
        written.push(revision.clone());
    }
    written.reverse();
    let mut seen = Vec::new();
    let mut cursor = None::<String>;
    loop {
        let query = cursor
            .as_ref()
            .map(|value| format!("&before={value}"))
            .unwrap_or_default();
        let response = client
            .get(format!("{bounded}/revisions?limit=17{query}"))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let page: Value = response.json().await.unwrap();
        seen.extend(
            page["revisions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r.as_str().unwrap().to_owned()),
        );
        cursor = page["next_cursor"].as_str().map(str::to_owned);
        if cursor.is_none() {
            break;
        }
        if seen.len() == 17 {
            let response = client
                .put(&bounded)
                .bearer_auth("test-token")
                .json(&json!({"revision":revision,"text":"concurrent append"}))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
        }
    }
    assert_eq!(seen, written);
    let response = client
        .put(&bounded)
        .bearer_auth("test-token")
        .json(&json!({"revision":revision,"text":"stale"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    for query in [
        "limit=0",
        "limit=101",
        "before=bad",
        "extra=1",
        "limit=1&limit=2",
    ] {
        assert_eq!(
            client
                .get(format!("{bounded}/revisions?{query}"))
                .bearer_auth("test-token")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        client
            .get(format!("{bounded}/revisions?before={}", Uuid::new_v4()))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        client
            .get(format!(
                "{projects}/{}/artifacts/state/revisions/{}",
                ids[1],
                created["revision"].as_str().unwrap()
            ))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        client
            .get(format!("{history_url}/{}", Uuid::new_v4()))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        client
            .put(&url)
            .bearer_auth("test-token")
            .json(&json!({"revision":"new","text":"overwrite"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    let second = format!("{projects}/{}/artifacts/state", ids[1]);
    assert_eq!(
        client
            .get(&second)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        client
            .put(&second)
            .bearer_auth("test-token")
            .json(&json!({"revision":created["revision"],"text":"x"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        client
            .put(&second)
            .bearer_auth("test-token")
            .json(&json!({"revision":"new","text":"other"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        client
            .get(&url)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        created
    );

    let path = data.join("workspace").join(&ids[0]).join("7374617465.json");
    let original = fs::read(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(
        client
            .get(&url)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        client
            .put(&url)
            .bearer_auth("test-token")
            .json(&json!({"revision":created["revision"],"text":"x"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(&path, b"corrupt").unwrap();
    assert_eq!(
        client
            .put(&url)
            .bearer_auth("test-token")
            .json(&json!({"revision":"new","text":"x"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(fs::read(&path).unwrap(), b"corrupt");
    fs::write(&path, &original).unwrap();
    let outside = root.join("outside");
    fs::write(&outside, b"sentinel").unwrap();
    fs::remove_file(&path).unwrap();
    symlink(&outside, &path).unwrap();
    assert_eq!(
        client
            .put(&url)
            .bearer_auth("test-token")
            .json(&json!({"revision":"new","text":"x"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(fs::read(&outside).unwrap(), b"sentinel");
    fs::remove_file(&path).unwrap();
    fs::set_permissions(&outside, fs::Permissions::from_mode(0o600)).unwrap();
    fs::hard_link(&outside, &path).unwrap();
    assert_eq!(
        client
            .get(&url)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    fs::remove_file(&path).unwrap();
    let stale = path
        .parent()
        .unwrap()
        .join(format!(".{}.new", Uuid::new_v4()));
    symlink(&outside, &stale).unwrap();
    assert_eq!(
        client
            .get(&url)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert!(
        fs::symlink_metadata(&stale)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read(&outside).unwrap(), b"sentinel");
    fs::remove_file(&stale).unwrap();
    fs::write(&stale, b"partial").unwrap();
    fs::set_permissions(&stale, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(
        client
            .get(&url)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    assert!(!stale.exists());
    fs::write(
        data.join("projects").join(format!("{}.json", ids[0])),
        b"bad",
    )
    .unwrap();
    assert_eq!(
        client
            .get(&url)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    drop(agent);
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn artifact_pages_cross_old_client_limit() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use uuid::Uuid;

    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("artifact-pages-{}", Uuid::new_v4()));
    fs::create_dir_all(&root).unwrap();
    let data = root.join("Data");
    let agent = serve(crate::router_with_project_data(
        test_config("http://127.0.0.1:1", 5000, false, 1),
        Some(data.clone()),
    ))
    .await;
    let client = reqwest::Client::new();
    let projects = format!("{}/v1/projects", agent.url);
    let project: Value = client
        .post(&projects)
        .bearer_auth("test-token")
        .json(&json!({"name":"Synthetic"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = project["id"].as_str().unwrap();
    let pages = format!("{projects}/{id}/artifact-pages");
    assert_eq!(
        client
            .get(&pages)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let dir = data.join("workspace").join(id);
    for i in 0..551 {
        let name = format!("item{i:04}");
        let filename = name
            .as_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let path = dir.join(format!("{filename}.json"));
        fs::write(&path, serde_json::to_vec(&json!({
            "version":1,"project_id":id,"name":name,"revision":Uuid::new_v4().to_string(),"text":""
        })).unwrap()).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let mut after = None;
    let mut count = 0;
    loop {
        let url = match after.as_deref() {
            Some(cursor) => format!("{pages}?limit=50&after={cursor}"),
            None => format!("{pages}?limit=50"),
        };
        let request = client.get(url).bearer_auth("test-token");
        let page: Value = request.send().await.unwrap().json().await.unwrap();
        let items = page["artifacts"].as_array().unwrap();
        assert!(items.len() <= 50);
        for item in items {
            assert!(count < 551);
            assert_eq!(item["name"], format!("item{count:04}"));
            count += 1;
        }
        let next = page["next_cursor"].as_str().map(str::to_owned);
        if let Some(cursor) = &next {
            assert!(after.as_ref().is_none_or(|old| cursor > old));
        }
        after = next;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(count, 551);
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn artifact_list_is_private_consistent_and_fail_closed() {
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::PathBuf;
    use uuid::Uuid;

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("artifact-list-{}", Uuid::new_v4()));
    fs::create_dir_all(&root).unwrap();
    let data = root.join("Data");
    let agent = serve(crate::router_with_project_data(
        test_config("http://127.0.0.1:1", 5000, false, 1),
        Some(data.clone()),
    ))
    .await;
    let client = reqwest::Client::new();
    let projects = format!("{}/v1/projects", agent.url);
    let mut ids = Vec::new();
    for name in ["first", "second"] {
        let project: Value = client
            .post(&projects)
            .bearer_auth("test-token")
            .json(&json!({"name": name}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        ids.push(project["id"].as_str().unwrap().to_owned());
    }
    let list = format!("{projects}/{}/artifacts", ids[0]);
    assert_eq!(
        client.get(&list).send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        client
            .get(&list)
            .bearer_auth("wrong")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        client
            .get(format!("{projects}/invalid/artifacts"))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        client
            .get(format!("{projects}/{}/artifacts", Uuid::new_v4()))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    let empty = client
        .get(&list)
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(empty.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        empty.json::<Value>().await.unwrap(),
        json!({"artifacts": []})
    );

    let mut expected = Vec::new();
    for name in ["state.md", "STATE.md", "A", &"Z".repeat(64)] {
        let artifact: Value = client
            .put(format!("{list}/{name}"))
            .bearer_auth("test-token")
            .json(&json!({"revision": "new", "text": "PRIVATE-SYNTHETIC-CONTENT"}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        expected.push(json!({"name": name, "revision": artifact["revision"]}));
    }
    expected.sort_unstable_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    let pages = format!("{projects}/{}/artifact-pages", ids[0]);
    assert_eq!(
        client.get(&pages).send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        client
            .get(format!("{projects}/{}/artifact-pages", Uuid::new_v4()))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    for query in [
        "limit=0",
        "limit=101",
        "limit=abc",
        "after=",
        "after=../bad",
        "after=a%2Fb",
        "after=a&after=b",
        "unknown=1",
    ] {
        assert_eq!(
            client
                .get(format!("{pages}?{query}"))
                .bearer_auth("test-token")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST,
            "{query}"
        );
    }
    let first = client
        .get(format!("{pages}?limit=2"))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(first.headers()[header::CACHE_CONTROL], "no-store");
    let first: Value = first.json().await.unwrap();
    assert_eq!(first["artifacts"], json!(&expected[..2]));
    assert_eq!(first["next_cursor"], expected[1]["name"]);
    let last: Value = client
        .get(format!(
            "{pages}?limit=2&after={}",
            first["next_cursor"].as_str().unwrap()
        ))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(last["artifacts"], json!(&expected[2..]));
    assert_eq!(last["next_cursor"], Value::Null);
    let empty: Value = client
        .get(format!("{pages}?after=zzzz"))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(empty, json!({"artifacts": [], "next_cursor": null}));

    // Keyset pages are live: insertions behind the cursor are missed, later ones appear.
    for name in ["AB", "ZZ"] {
        assert_eq!(
            client
                .put(format!("{list}/{name}"))
                .bearer_auth("test-token")
                .json(&json!({"revision":"new","text":"synthetic"}))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
    }
    let changed: Value = client
        .get(format!("{pages}?limit=100&after=STATE.md"))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let names: Vec<_> = changed["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["name"].as_str().unwrap())
        .collect();
    assert!(!names.contains(&"AB"));
    assert!(names.contains(&"ZZ"));
    for name in ["AB", "ZZ"] {
        let filename = name
            .as_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        fs::remove_file(
            data.join("workspace")
                .join(&ids[0])
                .join(format!("{filename}.json")),
        )
        .unwrap();
    }
    let response = client
        .get(&list)
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.text().await.unwrap();
    assert!(!body.contains("PRIVATE-SYNTHETIC-CONTENT"));
    assert!(!body.contains(root.to_str().unwrap()));
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap(),
        json!({"artifacts": expected})
    );
    let second = format!("{projects}/{}/artifacts", ids[1]);
    assert_eq!(
        client
            .get(&second)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        json!({"artifacts": []})
    );

    let old = expected.iter().find(|e| e["name"] == "state.md").unwrap()["revision"].clone();
    let updated: Value = client
        .put(format!("{list}/state.md"))
        .bearer_auth("test-token")
        .json(&json!({"revision": old, "text": "changed"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let listing: Value = client
        .get(&list)
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_ne!(updated["revision"], old);
    let updated_page: Value = client
        .get(format!("{pages}?after=STATE.md"))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        updated_page["artifacts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["name"] == "state.md")
            .unwrap()["revision"],
        updated["revision"]
    );
    assert_eq!(
        listing["artifacts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["name"] == "state.md")
            .unwrap()["revision"],
        updated["revision"]
    );

    let dir = data.join("workspace").join(&ids[0]);
    let path = dir.join("73746174652e6d64.json");
    let original = fs::read(&path).unwrap();
    let head: Value = serde_json::from_slice(&original).unwrap();
    let record_path = data
        .join("workspace-history")
        .join(&ids[0])
        .join("73746174652e6d64.json")
        .join(format!("{}.json", head["record_id"].as_str().unwrap()));
    let original_record = fs::read(&record_path).unwrap();
    for field in [
        "name",
        "project_id",
        "revision",
        "version",
        "text",
        "sha256",
    ] {
        let mut bad: Value = serde_json::from_slice(&original_record).unwrap();
        bad["artifact"][field] = match field {
            "version" => json!(3),
            "text" => json!("x".repeat(512 * 1024 + 1)),
            "sha256" => json!("0".repeat(64)),
            _ => json!("invalid"),
        };
        fs::write(&record_path, serde_json::to_vec(&bad).unwrap()).unwrap();
        let response = client
            .get(&list)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            StatusCode::SERVICE_UNAVAILABLE,
            "{field}"
        );
        let body = response.text().await.unwrap();
        assert!(!body.contains("artifacts"));
        assert!(!body.contains(root.to_str().unwrap()));
    }
    fs::write(&record_path, original_record).unwrap();
    fs::write(&path, vec![b'x'; 3 * 1024 * 1024 + 4097]).unwrap();
    assert_eq!(
        client
            .get(&list)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    fs::write(&path, &original).unwrap();
    for filename in [
        "4A.json",
        "7.json",
        "ff.json",
        "2e.json",
        "other",
        "6162.JSON",
    ] {
        let bad = dir.join(filename);
        fs::write(&bad, b"private").unwrap();
        fs::set_permissions(&bad, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(
            client
                .get(&list)
                .bearer_auth("test-token")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::SERVICE_UNAVAILABLE,
            "{filename}"
        );
        fs::remove_file(bad).unwrap();
    }
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(
        client
            .get(&list)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    fs::remove_file(&path).unwrap();
    let outside = root.join("outside");
    fs::write(&outside, b"sentinel").unwrap();
    symlink(&outside, &path).unwrap();
    assert_eq!(
        client
            .get(&list)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(fs::read(&outside).unwrap(), b"sentinel");
    fs::remove_file(&path).unwrap();
    fs::set_permissions(&outside, fs::Permissions::from_mode(0o600)).unwrap();
    fs::hard_link(&outside, &path).unwrap();
    assert_eq!(
        client
            .get(&list)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    fs::remove_file(&path).unwrap();
    fs::write(&path, &original).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let stale = dir.join(format!(".{}.new", Uuid::new_v4()));
    fs::write(&stale, b"partial").unwrap();
    fs::set_permissions(&stale, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(
        client
            .get(&list)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert!(!stale.exists());
    symlink(&outside, &stale).unwrap();
    assert_eq!(
        client
            .get(&list)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert!(
        fs::symlink_metadata(&stale)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    fs::remove_file(&stale).unwrap();
    fs::write(
        data.join("projects").join(format!("{}.json", ids[0])),
        b"bad",
    )
    .unwrap();
    assert_eq!(
        client
            .get(&list)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    drop(agent);
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn project_idempotency_api_is_concurrent_private_and_fail_closed() {
    use std::{path::PathBuf, time::Duration};
    use tokio::sync::Barrier;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("project-idempotent-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let data = root.join("Data");
    let agent = serve(crate::router_with_project_data(
        test_config("http://127.0.0.1:1", 5000, false, 1),
        Some(data.clone()),
    ))
    .await;
    let url = format!("{}/v1/projects", agent.url);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let barrier = Arc::new(Barrier::new(24));
    let mut tasks = Vec::new();
    for _ in 0..24 {
        let client = client.clone();
        let url = url.clone();
        let barrier = barrier.clone();
        tasks.push(tokio::spawn(async move {
            barrier.wait().await;
            client
                .post(url)
                .bearer_auth("test-token")
                .header("Idempotency-Key", "synthetic-secret-key")
                .json(&json!({"name":"Synthetic"}))
                .send()
                .await
                .unwrap()
        }));
    }
    let mut expected = None;
    for task in tasks {
        let res = task.await.unwrap();
        assert_eq!(res.status(), StatusCode::CREATED);
        assert_eq!(res.headers()[header::CACHE_CONTROL], "no-store");
        let text = res.text().await.unwrap();
        assert!(!text.contains("synthetic-secret-key"));
        let project: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(project["definition"]["description"], "");
        if let Some(expected) = &expected {
            assert_eq!(&project, expected);
        } else {
            expected = Some(project);
        }
    }
    let res = client
        .post(&url)
        .bearer_auth("test-token")
        .header("Idempotency-Key", "synthetic-secret-key")
        .json(&json!({"name":"Different"}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert!(!res.text().await.unwrap().contains("synthetic-secret-key"));
    for invalid in ["", "has space", "a,b", &"x".repeat(129)] {
        let res = client
            .post(&url)
            .bearer_auth("test-token")
            .header("Idempotency-Key", invalid)
            .json(&json!({"name":"Synthetic"}))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert!(!res.text().await.unwrap().contains(invalid) || invalid.is_empty());
    }
    let res = client
        .post(&url)
        .bearer_auth("test-token")
        .header("Idempotency-Key", "one")
        .header("Idempotency-Key", "two")
        .json(&json!({"name":"Synthetic"}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    let listed = client
        .get(&url)
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    let text = listed.text().await.unwrap();
    assert!(!text.contains("synthetic-secret-key"));
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap()["projects"],
        json!([expected.clone().unwrap()])
    );
    let normalized = client
        .post(&url)
        .bearer_auth("test-token")
        .header("Idempotency-Key", "synthetic-secret-key")
        .json(&json!({"description": "", "name": "Synthetic"}))
        .send()
        .await
        .unwrap();
    assert_eq!(normalized.status(), StatusCode::CREATED);
    assert_eq!(normalized.json::<Value>().await.unwrap(), expected.unwrap());
    let distinct = client
        .post(&url)
        .bearer_auth("test-token")
        .header("Idempotency-Key", "another-synthetic-key")
        .json(&json!({"name":"Synthetic"}))
        .send()
        .await
        .unwrap();
    assert_eq!(distinct.status(), StatusCode::CREATED);
    assert_ne!(
        distinct.json::<Value>().await.unwrap()["id"],
        serde_json::from_str::<Value>(&text).unwrap()["projects"][0]["id"]
    );

    let entries = std::fs::read_dir(data.join("projects"))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert!(entries.iter().all(|e| {
        !e.file_name()
            .to_string_lossy()
            .contains("synthetic-secret-key")
    }));
    let res = client
        .post(&url)
        .bearer_auth("test-token")
        .json(&json!({"name":"Synthetic"}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CREATED);
    let unkeyed: Value = res.json().await.unwrap();
    let res = client
        .post(&url)
        .bearer_auth("test-token")
        .json(&json!({"name":"Synthetic"}))
        .send()
        .await
        .unwrap();
    assert_ne!(res.json::<Value>().await.unwrap()["id"], unkeyed["id"]);

    let corrupt = data
        .join("projects")
        .join(format!("{}.json", unkeyed["id"].as_str().unwrap()));
    std::fs::write(corrupt, b"invalid").unwrap();
    let res = client
        .post(&url)
        .bearer_auth("test-token")
        .header("Idempotency-Key", "new-key")
        .json(&json!({"name":"Synthetic"}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    let res = client
        .post(&url)
        .bearer_auth("test-token")
        .header("Idempotency-Key", "synthetic-secret-key")
        .json(&json!({"name":"Synthetic"}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    drop(agent);
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn project_api_serializes_parallel_creates_and_gets() {
    use std::{collections::HashSet, path::PathBuf, time::Duration};
    use tokio::sync::Barrier;
    use uuid::Uuid;

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("project-parallel-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let config = test_config("http://127.0.0.1:1", 5000, false, 1);
    let agent = serve(crate::router_with_project_data(
        config,
        Some(root.join("Data")),
    ))
    .await;
    let url = format!("{}/v1/projects", agent.url);
    let client = reqwest::Client::new();
    let barrier = Arc::new(Barrier::new(32));
    let mut tasks = Vec::new();
    for i in 0..32 {
        let client = client.clone();
        let barrier = barrier.clone();
        let url = url.clone();
        tasks.push(tokio::spawn(async move {
            barrier.wait().await;
            if i < 16 {
                let name = format!("Synthetic {i}");
                let response = client
                    .post(&url)
                    .bearer_auth("test-token")
                    .json(&json!({"name":name}))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(response.status(), StatusCode::CREATED);
                let project: Value = response.json().await.unwrap();
                assert_eq!(project["definition"]["name"], name);
                Some((project["id"].as_str().unwrap().to_string(), name))
            } else {
                let response = client
                    .get(&url)
                    .bearer_auth("test-token")
                    .send()
                    .await
                    .unwrap();
                assert_eq!(response.status(), StatusCode::OK);
                let body: Value = response.json().await.unwrap();
                let projects = body["projects"].as_array().unwrap();
                assert!(
                    projects
                        .windows(2)
                        .all(|p| p[0]["id"].as_str() < p[1]["id"].as_str())
                );
                None
            }
        }));
    }
    let mut ids = HashSet::new();
    for task in tasks {
        if let Some((id, name)) = tokio::time::timeout(Duration::from_secs(30), task)
            .await
            .unwrap()
            .unwrap()
        {
            assert!(ids.insert(id.clone()));
            let response = client
                .get(format!("{url}/{id}"))
                .bearer_auth("test-token")
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(
                response.json::<Value>().await.unwrap()["definition"]["name"],
                name
            );
        }
    }
    assert_eq!(ids.len(), 16);
    let listed: Value = client
        .get(&url)
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let listed_ids: HashSet<_> = listed["projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(listed_ids, ids);
    drop(agent);
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn project_pages_are_bounded_authenticated_and_validate_cursors() {
    use std::os::unix::fs::PermissionsExt;
    use std::{fs, path::PathBuf};
    use uuid::Uuid;

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("project-page-{}", Uuid::new_v4()));
    fs::create_dir_all(&root).unwrap();
    let data = root.join("Data");
    let config = test_config("http://127.0.0.1:1", 5000, false, 1);
    let agent = serve(crate::router_with_project_data(config, Some(data.clone()))).await;
    let client = reqwest::Client::new();
    let pages = format!("{}/v1/project-pages", agent.url);
    assert_eq!(
        client.get(&pages).send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    assert!(!data.exists());
    for query in [
        "limit=0",
        "limit=101",
        "limit=1&limit=2",
        "after=INVALID",
        "extra=1",
    ] {
        assert_eq!(
            client
                .get(format!("{pages}?{query}"))
                .bearer_auth("test-token")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
    let empty = client
        .get(&pages)
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(empty.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        empty.json::<Value>().await.unwrap(),
        json!({"projects": [], "nextCursor": null})
    );

    let mut ids = Vec::new();
    for name in ["First", "Second", "Third"] {
        let project: Value = client
            .post(format!("{}/v1/projects", agent.url))
            .bearer_auth("test-token")
            .header("idempotency-key", format!("create-{name}"))
            .json(&json!({"name": name}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        ids.push(project["id"].as_str().unwrap().to_string());
    }
    ids.sort();
    let first: Value = client
        .get(format!("{pages}?limit=2"))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(first["projects"].as_array().unwrap().len(), 2);
    assert_eq!(first["projects"][0]["id"], ids[0]);
    assert_eq!(first["projects"][1]["id"], ids[1]);
    assert!(first["projects"][0].get("idempotency_key").is_none());
    assert_eq!(first["nextCursor"], ids[1]);
    let last: Value = client
        .get(format!("{pages}?limit=2&after={}", ids[1]))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(last["projects"].as_array().unwrap().len(), 1);
    assert_eq!(last["projects"][0]["id"], ids[2]);
    assert!(last["nextCursor"].is_null());

    let maximum: Value = client
        .get(format!("{pages}?limit=100"))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(maximum["projects"].as_array().unwrap().len(), 3);
    assert!(maximum["nextCursor"].is_null());

    fs::write(data.join("projects/unexpected"), b"invalid").unwrap();
    assert_eq!(
        client
            .get(format!("{pages}?after={}", ids[2]))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    fs::remove_file(data.join("projects/unexpected")).unwrap();
    let corrupt_path = data.join("projects").join(format!("{}.json", ids[2]));
    let original = fs::read(&corrupt_path).unwrap();
    fs::write(&corrupt_path, b"invalid").unwrap();
    assert_eq!(
        client
            .get(format!("{pages}?after={}", ids[1]))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    fs::write(corrupt_path, original).unwrap();

    for number in 0..101 {
        let id = Uuid::from_u128(number + 1).to_string();
        let path = data.join("projects").join(format!("{id}.json"));
        let record = json!({
            "version": 1,
            "id": id,
            "definition": {"name": "Synthetic", "description": ""}
        });
        fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let first: Value = client
        .get(format!("{pages}?limit=100"))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(first["projects"].as_array().unwrap().len(), 100);
    let cursor = first["nextCursor"].as_str().unwrap();
    assert_eq!(cursor, first["projects"][99]["id"].as_str().unwrap());
    let second: Value = client
        .get(format!("{pages}?limit=100&after={cursor}"))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(second["projects"].as_array().unwrap().len(), 4);
    assert!(second["nextCursor"].is_null());
    drop(agent);
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn projects_are_authenticated_persistent_isolated_and_fail_closed() {
    use std::fs;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{PermissionsExt, symlink};

    use std::path::PathBuf;
    use uuid::Uuid;

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("project-api-{}", Uuid::new_v4()));
    fs::create_dir_all(&root).unwrap();
    let data = root.join("Data");
    let config = test_config("http://127.0.0.1:1", 5000, false, 1);
    let agent = serve(crate::router_with_project_data(
        config.clone(),
        Some(data.clone()),
    ))
    .await;
    let client = reqwest::Client::new();
    let projects = format!("{}/v1/projects", agent.url);
    for token in [None, Some("wrong")] {
        let mut request = client.post(&projects).json(&json!({"name":"unauthorized"}));
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let mut request = client.get(&projects);
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    }
    let response = client
        .get(format!("{projects}/{}", Uuid::new_v4()))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(!data.exists());
    let empty = client
        .get(&projects)
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(empty.status(), StatusCode::OK);
    assert_eq!(empty.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(empty.json::<Value>().await.unwrap(), json!({"projects":[]}));
    for invalid in [
        json!({"name": ""}),
        json!({"name": "a", "path": "../outside"}),
        json!({"name": "a".repeat(257)}),
    ] {
        assert_eq!(
            client
                .post(&projects)
                .bearer_auth("test-token")
                .json(&invalid)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
    assert!(data.exists());

    let mut ids = Vec::new();
    for name in ["../../outside", "Second project"] {
        let response = client
            .post(&projects)
            .bearer_auth("test-token")
            .json(&json!({"name": name, "description": "synthetic"}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CREATED);
        let project: Value = response.json().await.unwrap();
        assert_eq!(project["definition"]["name"], name);
        ids.push(project["id"].as_str().unwrap().to_string());
    }
    assert_ne!(ids[0], ids[1]);
    let escaped = "\u{0001}".repeat(3000);
    let response = client
        .post(&projects)
        .bearer_auth("test-token")
        .json(&json!({"name":"Escaped", "description":escaped}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    let escaped_id = response.json::<Value>().await.unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let response = client
        .get(format!("{projects}/{escaped_id}"))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(
        response.json::<Value>().await.unwrap()["definition"]["description"],
        escaped
    );
    assert!(!root.join("outside").exists());
    assert_eq!(
        fs::metadata(data.join("projects"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    let path = data.join("projects").join(format!("{}.json", ids[0]));
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    drop(agent);
    let agent = serve(crate::router_with_project_data(config, Some(data.clone()))).await;
    let projects = format!("{}/v1/projects", agent.url);
    let get = |id: String| {
        client
            .get(format!("{projects}/{id}"))
            .bearer_auth("test-token")
    };
    let list = || client.get(&projects).bearer_auth("test-token");
    let listed: Value = list().send().await.unwrap().json().await.unwrap();
    let projects_array = listed["projects"].as_array().unwrap();
    assert_eq!(projects_array.len(), 3);
    assert!(
        projects_array
            .windows(2)
            .all(|p| p[0]["id"].as_str() < p[1]["id"].as_str())
    );
    for (id, name) in ids.iter().zip(["../../outside", "Second project"]) {
        let response = get(id.clone()).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.json::<Value>().await.unwrap()["definition"]["name"],
            name
        );
    }
    assert_eq!(
        get(Uuid::new_v4().to_string())
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    for id in [
        "..%2Foutside".to_string(),
        ids[0].to_uppercase(),
        "not-a-uuid".into(),
    ] {
        assert_eq!(
            get(id).send().await.unwrap().status(),
            StatusCode::BAD_REQUEST
        );
    }

    let original = fs::read(&path).unwrap();
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(data.join("projects/lock"))
        .unwrap();
    assert_eq!(
        unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
        0
    );
    let request = list();
    let waiting = tokio::spawn(async move { request.send().await.unwrap() });
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(!waiting.is_finished());
    drop(lock);
    let unlocked = tokio::time::timeout(std::time::Duration::from_secs(5), waiting)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(unlocked.status(), StatusCode::OK);
    fs::write(&path, b"{corrupt").unwrap();
    let corrupt = get(ids[0].clone()).send().await.unwrap();
    assert_eq!(corrupt.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        corrupt.json::<Value>().await.unwrap()["error"],
        "Project data is corrupt"
    );
    assert_eq!(
        get(ids[1].clone()).send().await.unwrap().status(),
        StatusCode::OK
    );
    assert_eq!(fs::read(&path).unwrap(), b"{corrupt");
    let response = list().send().await.unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"error":"Project data is corrupt"})
    );
    let mut mismatched: Value = serde_json::from_slice(&original).unwrap();
    mismatched["id"] = json!(ids[1]);
    fs::write(&path, serde_json::to_vec(&mismatched).unwrap()).unwrap();
    assert_eq!(
        get(ids[0].clone()).send().await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        list().send().await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    fs::write(&path, vec![b'x'; 64 * 1024 + 1]).unwrap();
    let oversized = get(ids[0].clone()).send().await.unwrap();
    assert_eq!(oversized.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        oversized.json::<Value>().await.unwrap()["error"],
        "Project data is corrupt"
    );
    assert_eq!(
        list().send().await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    fs::write(&path, &original).unwrap();
    fs::hard_link(&path, root.join("extra-link")).unwrap();
    assert_eq!(
        list().send().await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        get(ids[0].clone()).send().await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    fs::remove_file(root.join("extra-link")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(
        list().send().await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        get(ids[0].clone()).send().await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    fs::remove_file(&path).unwrap();
    symlink(root.join("outside"), &path).unwrap();
    let response = list().send().await.unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"error":"Project storage failed"})
    );
    assert_eq!(
        get(ids[0].clone()).send().await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert!(!root.join("outside").exists());
    fs::remove_file(&path).unwrap();
    fs::rename(data.join("projects"), data.join("saved-projects")).unwrap();
    symlink(data.join("saved-projects"), data.join("projects")).unwrap();
    let response = list().send().await.unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"error":"Project storage failed"})
    );
    fs::remove_file(data.join("projects")).unwrap();
    fs::write(data.join("projects"), b"not a directory").unwrap();
    assert_eq!(
        client
            .post(&projects)
            .bearer_auth("test-token")
            .json(&json!({"name":"fail"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    drop(agent);
    fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn project_list_rejects_unexpected_and_unsafe_entries_without_network_access() {
    use std::ffi::{CString, OsString};
    use std::fs;
    use std::os::unix::ffi::OsStringExt;
    use std::path::PathBuf;
    use uuid::Uuid;

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("project-list-{}", Uuid::new_v4()));
    fs::create_dir_all(&root).unwrap();
    let state = Arc::new(Mutex::new(MockState::default()));
    let mock = serve(
        Router::new()
            .route("/api/tags", get(tags))
            .route("/api/chat", post(chat))
            .route("/mcp", post(mcp))
            .with_state(state.clone()),
    )
    .await;
    let agent = serve(crate::router_with_project_data(
        test_config(&mock.url, 5000, true, 1),
        Some(root.join("Data")),
    ))
    .await;
    let client = reqwest::Client::new();
    let url = format!("{}/v1/projects", agent.url);
    let request = || client.get(&url).bearer_auth("test-token");
    let created: Value = client
        .post(&url)
        .bearer_auth("test-token")
        .json(&json!({"name":"Synthetic secret"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let dir = root.join("Data/projects");
    for name in [
        OsString::from("unknown.json"),
        OsString::from(format!(
            "{}.json",
            Uuid::new_v4().to_string().to_uppercase()
        )),
        OsString::from_vec(vec![0xff, b'.', b'j', b's', b'o', b'n']),
    ] {
        let path = dir.join(name);
        if let Err(error) = fs::write(&path, b"private sentinel") {
            assert!(path.file_name().unwrap().to_str().is_none());
            assert_eq!(error.raw_os_error(), Some(libc::EILSEQ));
            continue;
        }
        let response = request().send().await.unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"error":"Project data is corrupt"})
        );
        assert_eq!(fs::read(&path).unwrap(), b"private sentinel");
        fs::remove_file(path).unwrap();
    }
    let path = dir.join(format!("{}.json", Uuid::new_v4()));
    let path_c = CString::new(path.to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(path_c.as_ptr(), 0o600) }, 0);
    let response = tokio::time::timeout(std::time::Duration::from_secs(5), request().send())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"error":"Project storage failed"})
    );
    fs::remove_file(path).unwrap();
    assert_eq!(
        request()
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        json!({"projects":[created]})
    );
    let state = state.lock().unwrap();
    assert_eq!(state.tag_requests, 0);
    assert!(state.mcp_methods.is_empty());
    assert!(state.chats.is_empty());
    drop(state);
    drop(agent);
    drop(mock);
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn project_list_unavailable_storage_fails_closed() {
    let agent = serve(crate::router_with_project_data(
        test_config("http://127.0.0.1:1", 5000, false, 1),
        None,
    ))
    .await;
    let response = reqwest::Client::new()
        .get(format!("{}/v1/projects", agent.url))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"error":"Project storage unavailable"})
    );
}

#[cfg(not(unix))]
#[tokio::test]
async fn project_list_unsupported_platform_fails_closed() {
    let agent = serve(crate::router_with_project_data(
        test_config("http://127.0.0.1:1", 5000, false, 1),
        Some("unused".into()),
    ))
    .await;
    let response = reqwest::Client::new()
        .get(format!("{}/v1/projects", agent.url))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"error":"Project storage failed"})
    );
}

#[tokio::test]
async fn provider_session_api_creates_ollama_session_and_rejects_unavailable_models() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([json!({"role":"assistant","content":"synthetic answer"})]),
        ..Default::default()
    }));
    let (_mock, agent) = setup(state, 6).await;
    let client = reqwest::Client::new();
    let url = format!("{}/v1/sessions", agent.url);
    let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let body = json!({"repositoryId": repo, "provider": "ollama", "model": "test-model"});
    let response = client.post(&url).json(&body).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let response = client
        .post(&url)
        .bearer_auth("test-token")
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    let created: Value = response.json().await.unwrap();
    assert_eq!(created["provider"], "ollama");
    assert_eq!(created["model"], "test-model");
    let session = created["sessionId"].as_str().unwrap();
    assert_eq!(
        crate::sessions::read_model_selection(session)
            .unwrap()
            .unwrap()
            .unwrap()
            .model,
        "test-model"
    );
    let (status, response) = send(
        &client,
        &agent,
        json!({
            "sessionId": session, "message": "Hej", "expectedProvider": "ollama",
            "context": {"repositoryId": repo}
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(response["reply"], "synthetic answer");
    let (status, _) = send(
        &client,
        &agent,
        json!({
            "sessionId": session, "message": "Hej", "expectedProvider": "copilot-2c8-grounded",
            "context": {"repositoryId": repo}
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let mut missing = body.clone();
    missing["model"] = json!("missing-model");
    let response = client
        .post(&url)
        .bearer_auth("test-token")
        .json(&missing)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let mut unknown = body;
    unknown["provider"] = json!("unknown");
    let response = client
        .post(&url)
        .bearer_auth("test-token")
        .json(&unknown)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    crate::sessions::clear_session(session).unwrap();
}

#[tokio::test]
async fn provider_model_catalog_is_authenticated_and_provider_neutral() {
    let state = Arc::new(Mutex::new(MockState::default()));
    let (_mock, agent) = setup(state, 6).await;
    let client = reqwest::Client::new();
    let url = format!("{}/v1/providers/ollama/models", agent.url);
    assert_eq!(
        client.get(&url).send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    let response = client
        .get(&url)
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let body: Value = response.json().await.unwrap();
    assert_eq!(
        body["models"],
        json!([{"id":"test-model","name":"test-model","metadata":{}}])
    );
    let response = client
        .get(format!("{}/v1/providers/unknown/models", agent.url))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let response = client
        .post(format!("{}/v1/providers/ollama/login", agent.url))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn ollama_models_offer_the_thinking_settings_they_declare() {
    let state = Arc::new(Mutex::new(MockState::default()));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let client = reqwest::Client::new();
    let url = format!("{}/v1/providers/ollama/models", agent.url);
    for (details, metadata) in [
        (
            json!({"thinking": {"values": [false, true], "default": true}}),
            json!({"supportedReasoningEfforts": ["off", "on"], "defaultReasoningEffort": "on"}),
        ),
        (
            json!({"thinking": {"values": ["low", "high", "<b>", 3], "default": "<b>"}}),
            json!({"supportedReasoningEfforts": ["low", "high"]}),
        ),
        // Nothing to choose between.
        (
            json!({"thinking": {"values": [true], "default": true}}),
            json!({}),
        ),
        (json!({"capabilities": ["thinking"]}), json!({})),
    ] {
        state.lock().unwrap().show_response = Some(details);
        let response = client
            .get(&url)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap();
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["models"][0]["metadata"], metadata);
    }
}

#[tokio::test]
async fn the_chosen_thinking_setting_reaches_ollama() {
    let state = Arc::new(Mutex::new(MockState::default()));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let client = reqwest::Client::new();
    let session = "thinking-setting";
    let choices = [
        (None, None),
        (Some("off"), Some(json!(false))),
        (Some("on"), Some(json!(true))),
        (Some("low"), Some(json!("low"))),
    ];
    for (index, (chosen, sent)) in choices.into_iter().enumerate() {
        state
            .lock()
            .unwrap()
            .replies
            .push_back(json!({"role": "assistant", "content": "Klart"}));
        let mut body = request("Hej");
        body["sessionId"] = json!(session);
        if let Some(chosen) = chosen {
            body["reasoningEffort"] = json!(chosen);
        }
        let (status, result) = send(&client, &agent, body).await;
        assert_eq!(status, StatusCode::OK, "{result}");
        assert_eq!(
            state.lock().unwrap().chats[index].get("think"),
            sent.as_ref()
        );
    }
    crate::sessions::clear_session(session).unwrap();

    // The web view's chats name their provider and model when they are created.
    state
        .lock()
        .unwrap()
        .replies
        .push_back(json!({"role": "assistant", "content": "Klart"}));
    let created: Value = client
        .post(format!("{}/v1/sessions", agent.url))
        .bearer_auth("test-token")
        .json(&json!({"repositoryId": REPO_ID, "provider": "ollama", "model": "test-model"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let session = created["sessionId"].as_str().unwrap();
    let mut body = request("Hej");
    body["sessionId"] = json!(session);
    body["expectedProvider"] = json!("ollama");
    body["reasoningEffort"] = json!("off");
    let (status, result) = send(&client, &agent, body).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(
        state.lock().unwrap().chats.last().unwrap()["think"],
        json!(false)
    );
    crate::sessions::clear_session(session).unwrap();
}

#[tokio::test]
async fn a_warm_up_sends_the_prompt_start_of_the_chat_s_questions() {
    let state = Arc::new(Mutex::new(MockState::default()));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let client = reqwest::Client::new();
    for _ in 0..3 {
        state
            .lock()
            .unwrap()
            .replies
            .push_back(json!({"role": "assistant", "content": "Klart"}));
    }
    let created: Value = client
        .post(format!("{}/v1/sessions", agent.url))
        .bearer_auth("test-token")
        .json(&json!({"repositoryId": REPO_ID, "provider": "ollama", "model": "test-model"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let session = created["sessionId"].as_str().unwrap();
    let url = format!("{}/v1/chat/warmup", agent.url);
    let body = json!({"sessionId": session, "reasoningEffort": "off"});
    for (token, body, expected) in [
        (None, body.clone(), StatusCode::UNAUTHORIZED),
        (
            Some("test-token"),
            json!({"sessionId": session, "reasoningEffort": "Av!"}),
            StatusCode::BAD_REQUEST,
        ),
        (
            Some("test-token"),
            json!({"sessionId": session, "message": "Hej"}),
            StatusCode::BAD_REQUEST,
        ),
        (
            Some("test-token"),
            json!({"sessionId": "unknown-chat"}),
            StatusCode::NOT_FOUND,
        ),
    ] {
        let mut request = client.post(&url).json(&body);
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        assert_eq!(request.send().await.unwrap().status(), expected, "{body}");
    }
    assert!(state.lock().unwrap().chats.is_empty());

    let response = client
        .post(&url)
        .bearer_auth("test-token")
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    assert_eq!(response.json::<Value>().await.unwrap()["warming"], true);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while state.lock().unwrap().chats.len() < 2 {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let mut question = request("Hej");
    question["sessionId"] = json!(session);
    question["expectedProvider"] = json!("ollama");
    question["reasoningEffort"] = json!("off");
    let (status, result) = send(&client, &agent, question).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let state = state.lock().unwrap();
    assert_eq!(state.chats.len(), 3);
    let (first, second, real) = (&state.chats[0], &state.chats[1], &state.chats[2]);
    for warm in [first, second] {
        // Anything that differs before the question would make the server read it again.
        assert_eq!(warm["messages"][0], real["messages"][0]);
        assert_eq!(warm["tools"], real["tools"]);
        assert_eq!(warm["model"], real["model"]);
        assert_eq!(warm["think"], real["think"]);
        assert_eq!(warm["options"], json!({"num_predict": 1}));
        assert_eq!(warm["messages"].as_array().unwrap().len(), 2);
    }
    assert_ne!(first["messages"][1], second["messages"][1]);
    assert!(real.get("options").is_none());
    drop(state);
    crate::sessions::clear_session(session).unwrap();
}

#[tokio::test]
async fn a_warm_up_asked_for_during_an_answer_follows_it() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("search_documents", json!({})),
            json!({"role": "assistant", "content": "Klart"}),
            json!({"role": "assistant", "content": ""}),
            json!({"role": "assistant", "content": ""}),
        ]),
        tool_delay_ms: 300,
        ..Default::default()
    }));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let client = reqwest::Client::new();
    let created: Value = client
        .post(format!("{}/v1/sessions", agent.url))
        .bearer_auth("test-token")
        .json(&json!({"repositoryId": REPO_ID, "provider": "ollama", "model": "test-model"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let session = created["sessionId"].as_str().unwrap().to_owned();
    let mut question = request("Visa dokument");
    question["sessionId"] = json!(session);
    question["expectedProvider"] = json!("ollama");
    let (answering, other) = (client.clone(), agent.url.clone());
    let answer = tokio::spawn(async move {
        answering
            .post(format!("{other}/v1/chat"))
            .bearer_auth("test-token")
            .json(&question)
            .send()
            .await
            .unwrap()
            .status()
    });
    let chats = || state.lock().unwrap().chats.len();
    let reaches = |count: usize| async move {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while chats() < count {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    };
    reaches(1).await;
    let response = client
        .post(format!("{}/v1/chat/warmup", agent.url))
        .bearer_auth("test-token")
        .json(&json!({"sessionId": session}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    assert_eq!(answer.await.unwrap(), StatusCode::OK);
    reaches(4).await;
    let state = state.lock().unwrap();
    // The answer's two requests come first, then the warm-up's two.
    let warmed: Vec<_> = state
        .chats
        .iter()
        .map(|chat| chat.get("options").is_some())
        .collect();
    assert_eq!(warmed, [false, false, true, true]);
    drop(state);
    crate::sessions::clear_session(&session).unwrap();
}

#[tokio::test]
async fn provider_overview_requires_auth_and_reports_model_presence() {
    let state = Arc::new(Mutex::new(MockState::default()));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let client = reqwest::Client::new();
    let url = format!("{}/v1/providers", agent.url);
    for token in [None, Some("wrong")] {
        let mut request = client.get(&url);
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    }
    assert_eq!(state.lock().unwrap().tag_requests, 0);

    for (missing, present, models) in [
        (false, true, json!(["test-model"])),
        (true, false, json!([])),
    ] {
        state.lock().unwrap().missing_model = missing;
        let response = client
            .get(&url)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let body: Value = response.json().await.unwrap();
        assert_eq!(
            body,
            json!({"providers": [{
                "id": "ollama", "name": "Ollama", "enabled": true, "configuredModel": "test-model",
                "status": "reachable", "models": models, "configuredModelPresent": present,
                "requiresLogin": false
            }]})
        );
    }
    assert_eq!(state.lock().unwrap().tag_requests, 2);
}

#[tokio::test]
async fn provider_overview_handles_disabled_and_failed_checks_without_leaking_details() {
    let state = Arc::new(Mutex::new(MockState::default()));
    let (_mock, agent) = setup_with_llm(state.clone(), 6, false).await;
    let client = reqwest::Client::new();
    let response: Value = client
        .get(format!("{}/v1/providers", agent.url))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        response,
        json!({"providers": [{
            "id": "ollama", "name": "Ollama", "enabled": false, "configuredModel": "test-model",
            "status": "not_checked", "models": null, "configuredModelPresent": null,
            "requiresLogin": false
        }]})
    );
    assert_eq!(state.lock().unwrap().tag_requests, 0);

    let (_mock, agent) = setup(state.clone(), 6).await;
    for (status, body) in [
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"error": "secret-from-server"}),
        ),
        (StatusCode::OK, json!({"unexpected": "secret-from-server"})),
        (StatusCode::OK, json!({"models": [{}]})),
        (StatusCode::OK, json!({"models": [{"name": ""}]})),
    ] {
        state.lock().unwrap().tags_response = Some((status, body));
        let response: Value = client
            .get(format!("{}/v1/providers", agent.url))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(
            response,
            json!({"providers": [{
                "id": "ollama", "name": "Ollama", "enabled": true, "configuredModel": "test-model",
                "status": "unavailable", "models": null, "configuredModelPresent": null,
                "requiresLogin": false
            }]})
        );
    }
    assert_eq!(state.lock().unwrap().tag_requests, 4);

    let unreachable = serve(Router::new()).await;
    let url = unreachable.url.replace("http://", "http://user:secret@");
    drop(unreachable);
    let agent = serve(crate::router(test_config(&url, 5000, true, 6))).await;
    let response: Value = client
        .get(format!("{}/v1/providers", agent.url))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(response["providers"][0]["status"], "unavailable");
    assert!(!response.to_string().contains("secret"));
    assert!(!response.to_string().contains("user"));
}

#[tokio::test]
async fn rule_based_and_http_errors_remain_supported() {
    let state = Arc::new(Mutex::new(MockState::default()));
    let (_mock, agent) = setup_with_llm(state.clone(), 6, false).await;
    let client = reqwest::Client::new();
    let unauthorized = client
        .post(format!("{}/v1/chat", agent.url))
        .json(&request("test"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    let (status, invalid) = send(&client, &agent, request("")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(invalid["error"].as_str().unwrap().contains("message"));
    let (status, response) = send(&client, &agent, request("Lista repon")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(response["toolsUsed"], json!(["list_repositories"]));
    assert!(response["reply"].as_str().unwrap().contains("Test Repo"));
    let state = state.lock().unwrap();
    assert_eq!(state.tools.len(), 1);
    assert!(state.chats.is_empty());
}

fn call(name: &str, arguments: Value) -> Value {
    json!({"role": "assistant", "content": "", "tool_calls": [
        {"function": {"name": name, "arguments": arguments}}
    ]})
}

fn request(message: &str) -> Value {
    json!({
        "sessionId": "integration-test",
        "message": message,
        "context": {"repositoryId": REPO_ID, "modelId": "model-1"}
    })
}

#[tokio::test]
async fn repository_binding_protects_every_chat_mode() {
    let other = "87654321-4321-4321-4321-cba987654321";
    for (use_llm, grounded) in [(false, false), (false, true), (true, false), (true, true)] {
        let state = Arc::new(Mutex::new(MockState {
            replies: VecDeque::from([if grounded {
                call("source_repositories", json!({}))
            } else {
                json!({"role":"assistant","content":"synthetic answer"})
            }]),
            ..Default::default()
        }));
        let mock = serve(
            Router::new()
                .route("/api/tags", get(tags))
                .route("/api/chat", post(chat))
                .route("/mcp", post(mcp))
                .with_state(state.clone()),
        )
        .await;
        let mut config = test_config(&mock.url, 5000, use_llm, 6);
        config.source_grounded = grounded;
        let agent = serve(crate::router(config)).await;
        let client = reqwest::Client::new();
        let id = format!("mode-binding-{use_llm}-{grounded}");
        let mut first = request("lista repon");
        first["sessionId"] = json!(id);
        assert_eq!(send(&client, &agent, first.clone()).await.0, StatusCode::OK);
        let before_turns = crate::sessions::read_session_turns(&id).unwrap();
        let (before_tools, before_chats) = {
            let s = state.lock().unwrap();
            (s.tools.len(), s.chats.len())
        };
        first["context"]["repositoryId"] = json!(other);
        let (status, body) = send(&client, &agent, first).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["reply"], "");
        assert_eq!(body["toolsUsed"], json!([]));
        assert_eq!(
            crate::sessions::read_session_turns(&id).unwrap(),
            before_turns
        );
        let s = state.lock().unwrap();
        assert_eq!((s.tools.len(), s.chats.len()), (before_tools, before_chats));
        drop(s);
        crate::sessions::clear_session(&id).unwrap();
    }
}

#[tokio::test]
async fn chat_rejects_names_and_normalizes_repository_uuids() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            json!({"role":"assistant","content":"first"}),
            json!({"role":"assistant","content":"second"}),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let client = reqwest::Client::new();
    let mut req = request("first");
    req["sessionId"] = json!("uuid-normalization");
    req["context"]["repositoryId"] = json!("Test Repo");
    assert_eq!(
        send(&client, &agent, req.clone()).await.0,
        StatusCode::BAD_REQUEST
    );
    assert!(state.lock().unwrap().chats.is_empty());
    req["context"]["repositoryId"] = json!(REPO_ID.to_uppercase());
    assert_eq!(send(&client, &agent, req.clone()).await.0, StatusCode::OK);
    req["context"]["repositoryId"] = json!(REPO_ID);
    req["message"] = json!("second");
    assert_eq!(send(&client, &agent, req).await.0, StatusCode::OK);
    let state = state.lock().unwrap();
    let messages = state.chats[1]["messages"].as_array().unwrap();
    assert!(messages.iter().any(|message| message["content"] == "first"));
    drop(state);
    crate::sessions::clear_session("uuid-normalization").unwrap();
}

#[tokio::test]
async fn concurrent_different_repositories_cannot_share_a_session() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("search_documents", json!({"query":"synthetic"})),
            json!({"role":"assistant","content":"synthetic result"}),
        ]),
        tool_delay_ms: 250,
        ..Default::default()
    }));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let client = reqwest::Client::new();
    let id = "parallel-binding-http";
    let mut a = request("from A");
    a["sessionId"] = json!(id);
    let mut b = a.clone();
    b["message"] = json!("from B");
    b["context"]["repositoryId"] = json!("87654321-4321-4321-4321-cba987654321");
    let (a, b) = tokio::join!(send(&client, &agent, a), send(&client, &agent, b));
    assert!(
        (a.0 == StatusCode::OK && b.0 == StatusCode::CONFLICT)
            || (b.0 == StatusCode::OK && a.0 == StatusCode::CONFLICT)
    );
    let winner = if a.0 == StatusCode::OK {
        "from A"
    } else {
        "from B"
    };
    let turns = crate::sessions::read_session_turns(id).unwrap().unwrap();
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0].content, winner);
    assert_eq!(state.lock().unwrap().chats.len(), 2);
    crate::sessions::clear_session(id).unwrap();
}

#[tokio::test]
async fn llm_tool_cannot_import_a_different_repository() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([call(
            "search_documents",
            json!({
                "repositoryId":"87654321-4321-4321-4321-cba987654321", "query":"secret"
            }),
        )]),
        ..Default::default()
    }));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let mut req = request("synthetic");
    req["sessionId"] = json!("tool-binding");
    let (status, body) = send(&reqwest::Client::new(), &agent, req).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains("Tool repository differs")
    );
    assert!(state.lock().unwrap().tools.is_empty());
    crate::sessions::clear_session("tool-binding").unwrap();
}

async fn send(client: &reqwest::Client, agent: &TestServer, body: Value) -> (StatusCode, Value) {
    let response = client
        .post(format!("{}/v1/chat", agent.url))
        .bearer_auth("test-token")
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status();
    (status, response.json().await.unwrap())
}

async fn select(client: &reqwest::Client, agent: &TestServer, body: Value) -> (StatusCode, Value) {
    let response = client
        .post(format!("{}/v1/session/model", agent.url))
        .bearer_auth("test-token")
        .json(&body)
        .send()
        .await
        .unwrap();
    (response.status(), response.json().await.unwrap())
}

async fn read_selection(
    client: &reqwest::Client,
    agent: &TestServer,
    id: &str,
) -> (StatusCode, Value) {
    let mut url = reqwest::Url::parse(&format!("{}/v1/session/model", agent.url)).unwrap();
    url.query_pairs_mut().append_pair("sessionId", id);
    let response = client
        .get(url)
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    (response.status(), response.json().await.unwrap())
}

#[tokio::test]
async fn repository_session_discovery_is_bounded_and_read_only() {
    let state = Arc::new(Mutex::new(MockState::default()));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let client = reqwest::Client::new();
    let repo = uuid::Uuid::new_v4().to_string();
    let other = uuid::Uuid::new_v4().to_string();
    let endpoint = format!("{}/v1/session/repository-sessions", agent.url);
    let mut ids: Vec<_> = (0..103).map(|_| uuid::Uuid::new_v4().to_string()).collect();
    ids.sort();
    for id in &ids {
        drop(crate::sessions::bind_chat(id, &repo).unwrap());
    }
    let other_id = uuid::Uuid::new_v4().to_string();
    drop(crate::sessions::bind_chat(&other_id, &other).unwrap());
    let legacy_id = uuid::Uuid::new_v4().to_string();
    crate::sessions::append_session_turn(&legacy_id, crate::sessions::TurnRole::User, "private")
        .unwrap();
    let non_uuid = format!("discovery-non-uuid-{repo}");
    drop(crate::sessions::bind_chat(&non_uuid, &repo).unwrap());
    let url = |query_repo: &str, after: Option<&str>| {
        let mut url = reqwest::Url::parse(&endpoint).unwrap();
        url.query_pairs_mut()
            .append_pair("repositoryId", query_repo);
        if let Some(after) = after {
            url.query_pairs_mut().append_pair("after", after);
        }
        url
    };
    let unauthorized = client.get(url(&repo, None)).send().await.unwrap();
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(unauthorized.headers()[header::CACHE_CONTROL], "no-store");
    for query in ["", "?repositoryId=bad", "?repositoryId=bad&extra=x"] {
        let response = client
            .get(format!("{endpoint}{query}"))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    }
    let invalid = client
        .get(url(&repo, Some("bad")))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
    let response = client
        .get(url(&repo.to_uppercase(), None))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let first: Value = response.json().await.unwrap();
    assert_eq!(
        first,
        json!({"repositoryId": repo, "sessionIds": ids[..100], "nextCursor": ids[99]})
    );
    let second: Value = client
        .get(url(&repo, Some(&ids[99])))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        second,
        json!({"repositoryId": repo, "sessionIds": ids[100..], "nextCursor": null})
    );
    let other_page: Value = client
        .get(url(&other, None))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(other_page["sessionIds"], json!([other_id]));
    assert_eq!(state.lock().unwrap().tag_requests, 0);
    for id in ids.iter().chain([&other_id, &legacy_id, &non_uuid]) {
        crate::sessions::clear_session(id).unwrap();
    }
}

#[cfg(unix)]
fn extended_history_test_child(test_name: &str) -> bool {
    const DATA: &str = "JAINE_EXTENDED_HISTORY_TEST_DATA";
    if let Some(data) = std::env::var_os(DATA) {
        crate::sessions::enable_persistence(std::path::Path::new(&data), true).unwrap();
        return true;
    }
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("extended-history-api-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test_name, "--nocapture"])
        .env(DATA, root.join("Data"))
        .output()
        .unwrap();
    std::fs::remove_dir_all(&root).unwrap();
    assert!(
        output.status.success(),
        "child failed: {}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    false
}

#[cfg(unix)]
#[tokio::test]
async fn repository_history_requires_proven_binding_and_preserves_old_api() {
    if !extended_history_test_child(
        "integration_tests::repository_history_requires_proven_binding_and_preserves_old_api",
    ) {
        return;
    }
    let state = Arc::new(Mutex::new(MockState::default()));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let client = reqwest::Client::new();
    let id = "verified-history & id";
    let legacy = "verified-history-legacy";
    let other = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let endpoint = format!("{}/v1/session/repository-history", agent.url);
    let url = |sid: &str, repo: &str| {
        let mut url = reqwest::Url::parse(&endpoint).unwrap();
        url.query_pairs_mut()
            .append_pair("sessionId", sid)
            .append_pair("repositoryId", repo);
        url
    };
    let response = client.get(url(id, REPO_ID)).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    for query in [
        "",
        "?sessionId=x&repositoryId=bad",
        "?sessionId=x&repositoryId=bad&extra=x",
    ] {
        assert_eq!(
            client
                .get(format!("{endpoint}{query}"))
                .bearer_auth("test-token")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
    crate::sessions::append_session_turn(legacy, crate::sessions::TurnRole::User, "legacy private")
        .unwrap();
    let lease = crate::sessions::bind_chat(id, REPO_ID).unwrap();
    for n in 0..18 {
        let content = if n == 17 {
            "x".repeat(6001)
        } else {
            format!("turn {n}")
        };
        crate::sessions::append_session_turn(id, crate::sessions::TurnRole::User, &content)
            .unwrap();
    }
    drop(lease);
    for (sid, repo) in [(id, other), (legacy, REPO_ID), ("missing-history", REPO_ID)] {
        let response = client
            .get(url(sid, repo))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert!(!response.text().await.unwrap().contains("private"));
    }
    let response = client
        .get(url(id, REPO_ID))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["repositoryId"], REPO_ID);
    assert_eq!(body["sessionId"], id);
    assert_eq!(body["turns"].as_array().unwrap().len(), 16);
    assert_eq!(body["turns"][0]["content"], "turn 2");
    assert_eq!(
        body["turns"][15]["content"],
        format!("{}\n…[truncated]", "x".repeat(6000))
    );
    let pages = format!("{}/v1/session/repository-history-pages", agent.url);
    let page_url = |sid: &str, repo: &str, cursor: Option<&str>| {
        let mut url = reqwest::Url::parse(&pages).unwrap();
        let mut query = url.query_pairs_mut();
        query
            .append_pair("sessionId", sid)
            .append_pair("repositoryId", repo);
        if let Some(cursor) = cursor {
            query.append_pair("after", cursor);
        }
        drop(query);
        url
    };
    assert_eq!(
        client
            .get(page_url(id, REPO_ID, None))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    for (sid, repo) in [(id, other), (legacy, REPO_ID), ("missing-history", REPO_ID)] {
        assert_eq!(
            client
                .get(page_url(sid, repo, None))
                .bearer_auth("test-token")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_FOUND
        );
    }
    let first = client
        .get(page_url(id, REPO_ID, None))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(first.headers()[header::CACHE_CONTROL], "no-store");
    let first: Value = first.json().await.unwrap();
    assert_eq!(first["turns"].as_array().unwrap().len(), 16);
    assert_eq!(first["turns"][0]["content"], "turn 0");
    let cursor = first["nextCursor"].as_str().unwrap();
    crate::sessions::append_session_turn(id, crate::sessions::TurnRole::Assistant, "late turn")
        .unwrap();
    let second: Value = client
        .get(page_url(id, REPO_ID, Some(cursor)))
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(second["turns"].as_array().unwrap().len(), 3);
    assert_eq!(second["turns"][0]["content"], "turn 16");
    assert_eq!(second["turns"][2]["content"], "late turn");
    assert!(second["nextCursor"].is_null());
    assert_eq!(
        client
            .get(page_url(id, REPO_ID, Some("bad")))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    crate::sessions::clear_session(id).unwrap();
    drop(crate::sessions::bind_chat(id, REPO_ID).unwrap());
    assert_eq!(
        client
            .get(page_url(id, REPO_ID, Some(cursor)))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    let mut old = reqwest::Url::parse(&format!("{}/v1/session/history", agent.url)).unwrap();
    old.query_pairs_mut().append_pair("sessionId", legacy);
    let body: Value = client
        .get(old)
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        body,
        json!({"sessionId": legacy, "turns": [{"role":"user","content":"legacy private"}]})
    );
    assert_eq!(state.lock().unwrap().tag_requests, 0);
    crate::sessions::clear_session(id).unwrap();
    crate::sessions::clear_session(legacy).unwrap();
}

#[tokio::test]
async fn session_history_requires_auth_and_reads_only_existing_turns() {
    let state = Arc::new(Mutex::new(MockState::default()));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let client = reqwest::Client::new();
    let id = "history-encoded & value";
    let endpoint = format!("{}/v1/session/history", agent.url);
    let mut url = reqwest::Url::parse(&endpoint).unwrap();
    url.query_pairs_mut().append_pair("sessionId", id);

    for token in [None, Some("wrong")] {
        let mut req = client.get(url.clone());
        if let Some(token) = token {
            req = req.bearer_auth(token);
        }
        let response = req.send().await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    }
    for query in ["", "?sessionId=", "?sessionId=a&sessionId=b", "?extra=x"] {
        let response = client
            .get(format!("{endpoint}{query}"))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    }
    let response = client
        .get(url.clone())
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(crate::sessions::read_session_turns(id).unwrap(), None);
    crate::sessions::append_session_turn(id, crate::sessions::TurnRole::User, "question").unwrap();
    crate::sessions::append_session_turn(id, crate::sessions::TurnRole::Assistant, "answer")
        .unwrap();
    let response = client
        .get(url)
        .bearer_auth("test-token")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({
            "sessionId": id,
            "turns": [{"role":"user","content":"question"},{"role":"assistant","content":"answer"}]
        })
    );
    assert_eq!(state.lock().unwrap().tag_requests, 0);
    crate::sessions::clear_session(id).unwrap();
}

#[tokio::test]
async fn read_session_selection_is_offline_and_distinguishes_legacy_and_missing() {
    let state = Arc::new(Mutex::new(MockState {
        extra_model: true,
        ..Default::default()
    }));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let client = reqwest::Client::new();
    let id = "read-model-encoded & value";
    let legacy = "read-model-legacy";
    crate::sessions::append_session_turn(legacy, crate::sessions::TurnRole::User, "private")
        .unwrap();
    for token in [None, Some("wrong")] {
        let mut req = client.get(format!("{}/v1/session/model", agent.url));
        if let Some(token) = token {
            req = req.bearer_auth(token);
        }
        let response = req.send().await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    }
    for query in ["", "?sessionId=", "?sessionId=a&sessionId=b", "?extra=x"] {
        let response = client
            .get(format!("{}/v1/session/model{query}", agent.url))
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    }
    assert_eq!(
        read_selection(&client, &agent, id).await,
        (StatusCode::NOT_FOUND, json!({"error":"Session not found"}))
    );
    assert_eq!(crate::sessions::read_model_selection(id).unwrap(), None);
    assert_eq!(
        read_selection(&client, &agent, legacy).await,
        (
            StatusCode::OK,
            json!({"sessionId":legacy,"provider":null,"model":null})
        )
    );
    assert_eq!(state.lock().unwrap().tag_requests, 0);
    for model in ["test-model", "other-model"] {
        assert_eq!(
            select(
                &client,
                &agent,
                json!({"sessionId":id,"provider":"ollama","model":model})
            )
            .await
            .0,
            StatusCode::OK
        );
        let before = state.lock().unwrap().tag_requests;
        state.lock().unwrap().missing_model = true;
        assert_eq!(
            read_selection(&client, &agent, id).await,
            (
                StatusCode::OK,
                json!({"sessionId":id,"provider":"ollama","model":model})
            )
        );
        assert_eq!(state.lock().unwrap().tag_requests, before);
        state.lock().unwrap().missing_model = false;
    }
    crate::sessions::clear_session(id).unwrap();
    crate::sessions::clear_session(legacy).unwrap();
}

#[tokio::test]
async fn session_model_selection_isolated_switchable_and_preserves_history_and_policy() {
    let state = Arc::new(Mutex::new(MockState {
        extra_model: true,
        replies: VecDeque::from([
            json!({"role":"assistant","content":"one"}),
            json!({"role":"assistant","content":"two"}),
            json!({"role":"assistant","content":"three"}),
            call("not_allowed", json!({})),
            call("search_documents", json!({"query":"hej"})),
            json!({"role":"assistant","content":"four"}),
            json!({"role":"assistant","content":"five"}),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let client = reqwest::Client::new();
    let a = "selection-a";
    let b = "selection-b";
    assert_eq!(
        send(&client, &agent, source_request(a, "first")).await.0,
        StatusCode::OK
    );
    let choice = json!({"sessionId":a,"provider":"ollama","model":"other-model"});
    let unauthorized = client
        .post(format!("{}/v1/session/model", agent.url))
        .json(&choice)
        .send()
        .await
        .unwrap();
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(unauthorized.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(select(&client, &agent, choice).await.0, StatusCode::OK);
    assert_eq!(
        send(&client, &agent, source_request(a, "second")).await.0,
        StatusCode::OK
    );
    assert_eq!(
        send(&client, &agent, source_request(b, "isolated")).await.0,
        StatusCode::OK
    );
    let (status, response) = send(&client, &agent, source_request(a, "tools")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        response["toolsUsed"],
        json!(["not_allowed", "search_documents"])
    );
    assert_eq!(
        select(
            &client,
            &agent,
            json!({"sessionId":a,"provider":"ollama","model":"test-model"})
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        send(&client, &agent, source_request(a, "after switch"))
            .await
            .0,
        StatusCode::OK
    );
    let state = state.lock().unwrap();
    assert_eq!(
        state
            .chats
            .iter()
            .map(|c| c["model"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "test-model",
            "other-model",
            "test-model",
            "other-model",
            "other-model",
            "other-model",
            "test-model"
        ]
    );
    assert!(
        state.chats[1]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["content"] == "first")
    );
    assert!(
        state.chats[6]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["content"] == "four")
    );
    assert_eq!(state.tools.len(), 1);
    assert_eq!(state.tools[0]["name"], "search_documents");
    drop(state);
    crate::sessions::clear_session(a).unwrap();
    crate::sessions::clear_session(b).unwrap();
}

#[tokio::test]
async fn selection_errors_do_not_change_existing_choice() {
    let state = Arc::new(Mutex::new(MockState {
        extra_model: true,
        replies: VecDeque::from([json!({"role":"assistant","content":"ok"})]),
        ..Default::default()
    }));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let client = reqwest::Client::new();
    let id = "selection-errors";
    assert_eq!(
        select(
            &client,
            &agent,
            json!({"sessionId":id,"provider":"ollama","model":"other-model"})
        )
        .await
        .0,
        StatusCode::OK
    );
    for body in [
        json!({"sessionId":id,"provider":"copilot","model":"other-model"}),
        json!({"sessionId":id,"provider":"ollama","model":""}),
        json!({"sessionId":id,"provider":"ollama","model":" missing "}),
        json!({"sessionId":id,"provider":"ollama","model":"missing"}),
        json!({"sessionId":"","provider":"ollama","model":"test-model"}),
        json!({"sessionId":id,"provider":"ollama","model":null}),
    ] {
        let (status, response) = select(&client, &agent, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(response["error"].as_str().is_some_and(|s| !s.is_empty()));
    }
    state.lock().unwrap().missing_model = true;
    assert_eq!(
        select(
            &client,
            &agent,
            json!({"sessionId":id,"provider":"ollama","model":"test-model"})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (status, response) = send(&client, &agent, source_request(id, "unavailable")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(response["error"].as_str().unwrap().contains("other-model"));
    state.lock().unwrap().missing_model = false;
    assert_eq!(
        send(&client, &agent, source_request(id, "check")).await.0,
        StatusCode::OK
    );
    assert_eq!(state.lock().unwrap().chats[0]["model"], "other-model");
    crate::sessions::clear_session(id).unwrap();
}

#[tokio::test]
async fn selection_applies_to_grounded_planner() {
    let state = Arc::new(Mutex::new(MockState {
        extra_model: true,
        replies: VecDeque::from([json!({"role":"assistant","content":"no tool"})]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state.clone()).await;
    let client = reqwest::Client::new();
    let id = "selection-grounded";
    assert_eq!(
        select(
            &client,
            &agent,
            json!({"sessionId":id,"provider":"ollama","model":"other-model"})
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        send(&client, &agent, source_request(id, "question"))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(state.lock().unwrap().chats[0]["model"], "other-model");
    crate::sessions::clear_session(id).unwrap();
}

#[tokio::test]
async fn selection_does_not_expose_ollama_url_credentials() {
    let agent = serve(crate::router(test_config(
        "http://user:synthetic-secret@127.0.0.1:1",
        5000,
        true,
        1,
    )))
    .await;
    let (status, error) = select(
        &reqwest::Client::new(),
        &agent,
        json!({"sessionId":"selection-secret","provider":"ollama","model":"test-model"}),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(error["error"], "Provider model list unavailable");
    assert!(!error.to_string().contains("synthetic-secret"));
}

#[tokio::test]
async fn selection_reports_ollama_unavailable_without_changing_choice() {
    let state = Arc::new(Mutex::new(MockState {
        extra_model: true,
        ..Default::default()
    }));
    let (mock, agent) = setup(state, 6).await;
    let client = reqwest::Client::new();
    let id = "selection-offline";
    assert_eq!(
        select(
            &client,
            &agent,
            json!({"sessionId":id,"provider":"ollama","model":"other-model"})
        )
        .await
        .0,
        StatusCode::OK
    );
    drop(mock);
    let (status, error) = select(
        &client,
        &agent,
        json!({"sessionId":id,"provider":"ollama","model":"test-model"}),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(error["error"].as_str().is_some_and(|s| !s.is_empty()));
    assert_eq!(
        crate::sessions::get_model_selection(id)
            .unwrap()
            .unwrap()
            .model,
        "other-model"
    );
    crate::sessions::clear_session(id).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn selection_restart_child() {
    let Some(data) = std::env::var_os("JAINE_SELECTION_TEST_DATA") else {
        return;
    };
    crate::sessions::enable_persistence(std::path::Path::new(&data), false).unwrap();
    let url = std::env::var("JAINE_SELECTION_TEST_URL").unwrap();
    let mode = std::env::var("JAINE_SELECTION_TEST_MODE").unwrap();
    let agent = serve(crate::router(test_config(&url, 5000, true, 6))).await;
    let client = reqwest::Client::new();
    let session = "selection-restart";
    let discovered = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let discovery = format!(
        "{}/v1/session/repository-sessions?repositoryId={REPO_ID}",
        agent.url
    );
    if mode == "write" {
        drop(crate::sessions::bind_chat(discovered, REPO_ID).unwrap());
        crate::sessions::append_session_turn(
            "selection-restart-legacy",
            crate::sessions::TurnRole::User,
            "legacy",
        )
        .unwrap();
        assert_eq!(
            send(&client, &agent, source_request(session, "before restart"))
                .await
                .0,
            StatusCode::OK
        );
        assert_eq!(
            select(
                &client,
                &agent,
                json!({"sessionId":session,"provider":"ollama","model":"other-model"})
            )
            .await
            .0,
            StatusCode::OK
        );
    } else if mode == "fault" {
        std::fs::rename(
            std::path::Path::new(&data).join("sessions"),
            std::path::Path::new(&data).join("moved"),
        )
        .unwrap();
        assert!(
            crate::sessions::set_model_selection(
                session,
                crate::sessions::ModelSelection {
                    provider: "ollama".into(),
                    model: "failed".into()
                }
            )
            .is_err()
        );
        assert_eq!(
            read_selection(&client, &agent, session).await,
            (
                StatusCode::SERVICE_UNAVAILABLE,
                json!({"error":"session storage unavailable; restart required"})
            )
        );
        let response = client
            .get(&discovery)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    } else {
        let offline = serve(crate::router(test_config(
            "http://user:synthetic-secret@127.0.0.1:1",
            5000,
            true,
            6,
        )))
        .await;
        let path = std::path::Path::new(&data).join("sessions/sessions.json");
        let before = std::fs::read(&path).unwrap();
        assert_eq!(
            read_selection(&client, &offline, session).await,
            (
                StatusCode::OK,
                json!({"sessionId":session,"provider":"ollama","model":"other-model"})
            )
        );
        assert_eq!(
            read_selection(&client, &offline, "selection-restart-legacy").await,
            (
                StatusCode::OK,
                json!({"sessionId":"selection-restart-legacy","provider":null,"model":null})
            )
        );
        let response = client
            .get(&discovery)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({
                "repositoryId": REPO_ID, "sessionIds": [discovered], "nextCursor": null
            })
        );
        assert_eq!(std::fs::read(path).unwrap(), before);
        let mut switched = source_request(session, "wrong repository after restart");
        switched["context"]["repositoryId"] = json!("87654321-4321-4321-4321-cba987654321");
        let (status, response) = send(&client, &agent, switched).await;
        assert_eq!(status, StatusCode::CONFLICT, "{response}");
        let (status, response) = send(
            &client,
            &agent,
            source_request("selection-restart-legacy", "legacy chat"),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{response}");
        assert!(response["error"].as_str().unwrap().contains("unknown"));
        assert_eq!(
            send(&client, &agent, source_request(session, "after restart"))
                .await
                .0,
            StatusCode::OK
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn selected_model_and_history_survive_process_restart() {
    let state = Arc::new(Mutex::new(MockState {
        extra_model: true,
        replies: VecDeque::from([
            json!({"role":"assistant","content":"before reply"}),
            json!({"role":"assistant","content":"after reply"}),
        ]),
        ..Default::default()
    }));
    let mock = serve(
        Router::new()
            .route("/api/tags", get(tags))
            .route("/api/chat", post(chat))
            .with_state(state.clone()),
    )
    .await;
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("selection-test-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    for mode in ["write", "read", "fault"] {
        let output = tokio::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "integration_tests::selection_restart_child"])
            .env("JAINE_SELECTION_TEST_DATA", root.join("Data"))
            .env("JAINE_SELECTION_TEST_URL", &mock.url)
            .env("JAINE_SELECTION_TEST_MODE", mode)
            .output()
            .await
            .unwrap();
        assert!(
            output.status.success(),
            "child failed: {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let guard = state.lock().unwrap();
    assert_eq!(guard.chats[0]["model"], "test-model");
    assert_eq!(guard.chats[1]["model"], "other-model");
    assert!(
        guard.chats[1]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["content"] == "before restart")
    );
    drop(guard);
    std::fs::remove_dir_all(root).unwrap();
}

fn source_result(value: Value) -> Value {
    json!({"content": [{"type": "text", "text": value.to_string()}]})
}

fn source_request(session: &str, message: &str) -> Value {
    let mut body = request(message);
    body["sessionId"] = json!(session);
    body["context"]["repositoryName"] = json!("Test Repo");
    body
}

fn review_results() -> HashMap<String, Value> {
    HashMap::from([
        (
            "find_models".into(),
            source_result(json!({"models": [
                {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Ärendeprocess"}
            ]})),
        ),
        (
            "describe_process".into(),
            source_result(json!({
                "overview": {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Ärendeprocess", "modelType": "PROCESS"},
                "kind": "process", "summaryText": "En process."
            })),
        ),
        (
            "review_process_model".into(),
            source_result(json!({
                "modelId": "33333333-3333-3333-3333-333333333333",
                "modelKind": "process", "ok": false,
                "summary": {"errorCount": 1, "warningCount": 1, "infoCount": 0, "ok": false},
                "findings": [
                    {"id": "activity-missing-input-bo", "severity": "error", "category": "methodology",
                     "message": "Indata saknas.", "suggestion": "Lägg till indata.",
                     "titles": ["Registrera"], "vertexIds": ["vertex-1"]},
                    {"id": "overlap", "severity": "warning", "category": "layout", "message": "Överlapp."}
                ]
            })),
        ),
    ])
}

#[tokio::test]
async fn explicit_process_review_binds_session_and_exact_ids_without_provider_or_writes() {
    let state = Arc::new(Mutex::new(MockState {
        source_results: review_results(),
        ..Default::default()
    }));
    let (_mock, agent) = setup_with_llm(state.clone(), 1, false).await;
    let client = reqwest::Client::new();
    let session = uuid::Uuid::new_v4().to_string();
    let other_session = uuid::Uuid::new_v4().to_string();
    let model = "33333333-3333-3333-3333-333333333333";
    let other_repo = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    drop(crate::sessions::bind_chat(&session, REPO_ID).unwrap());
    let copilot = crate::sessions::create_copilot_session(
        REPO_ID,
        "synthetic",
        crate::sessions::ProviderBinding::Server(uuid::Uuid::new_v4()),
    )
    .unwrap();
    let url = format!("{}/v1/process-model/review", agent.url);
    let body = json!({"sessionId":session,"repositoryId":REPO_ID,"modelId":model});
    let unauthorized = client.post(&url).json(&body).send().await.unwrap();
    assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(unauthorized.headers()[header::CACHE_CONTROL], "no-store");
    for (request, expected) in [
        (
            json!({"sessionId":other_session,"repositoryId":REPO_ID,"modelId":model}),
            StatusCode::CONFLICT,
        ),
        (
            json!({"sessionId":session,"repositoryId":other_repo,"modelId":model}),
            StatusCode::CONFLICT,
        ),
        (
            json!({"sessionId":session,"repositoryId":REPO_ID,"modelId":"invalid"}),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"sessionId":session,"repositoryId":REPO_ID,"modelId":model,"unexpected":true}),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let response = client
            .post(&url)
            .bearer_auth("test-token")
            .json(&request)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), expected);
    }
    let lease = crate::sessions::bind_chat(&session, REPO_ID).unwrap();
    let response = client
        .post(&url)
        .bearer_auth("test-token")
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    drop(lease);
    assert!(state.lock().unwrap().tools.is_empty());

    let response = client
        .post(&url)
        .bearer_auth("test-token")
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let result: Value = response.json().await.unwrap();
    assert_eq!(result["sessionId"], session);
    assert_eq!(result["repositoryId"], REPO_ID);
    assert_eq!(result["modelId"], model);
    assert!(result["reply"].as_str().unwrap().contains("Indata saknas"));
    assert_eq!(
        result["toolsUsed"],
        json!(["describe_process", "review_process_model"])
    );
    assert!(
        crate::sessions::get_session_turns(&session)
            .unwrap()
            .is_empty()
    );
    assert!(
        crate::sessions::get_session_source(&session, REPO_ID)
            .unwrap()
            .is_none()
    );
    {
        let guard = state.lock().unwrap();
        assert_eq!(guard.tag_requests, 0);
        assert!(guard.chats.is_empty());
        assert_eq!(guard.tools.len(), 2);
        for tool in &guard.tools {
            assert_eq!(
                tool["arguments"],
                json!({"repositoryId":REPO_ID,"modelId":model})
            );
        }
    }
    let response = client
        .post(&url)
        .bearer_auth("test-token")
        .json(&json!({"sessionId":copilot,"repositoryId":REPO_ID,"modelId":model}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let result: Value = response.json().await.unwrap();
    assert_eq!(
        result["toolsUsed"],
        json!(["describe_process", "review_process_model"])
    );
    let mut bad = review_results();
    bad.insert(
        "review_process_model".into(),
        source_result(json!({
            "modelId":"aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            "modelKind":"process", "ok":true,
            "summary":{"errorCount":0,"warningCount":0,"infoCount":0,"ok":true},
            "findings":[]
        })),
    );
    state.lock().unwrap().source_results = bad;
    let response = client
        .post(&url)
        .bearer_auth("test-token")
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let result: Value = response.json().await.unwrap();
    assert_eq!(result, json!({"error":"Review unavailable"}));
    let mut bad = review_results();
    bad.insert("describe_process".into(), source_result(json!({
        "overview": {"uuid":"aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa","title":"Wrong","modelType":"PROCESS"}
    })));
    {
        let mut guard = state.lock().unwrap();
        guard.tools.clear();
        guard.source_results = bad;
    }
    let response = client
        .post(&url)
        .bearer_auth("test-token")
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    {
        let guard = state.lock().unwrap();
        assert_eq!(guard.tools.len(), 1);
        assert_eq!(guard.tools[0]["name"], "describe_process");
    }
    state.lock().unwrap().rpc_error = Some("synthetic-secret-error".into());
    let response = client
        .post(&url)
        .bearer_auth("test-token")
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        !response
            .text()
            .await
            .unwrap()
            .contains("synthetic-secret-error")
    );
    crate::sessions::clear_session(&session).unwrap();
    crate::sessions::clear_session(&copilot).unwrap();
}

#[tokio::test]
async fn cancelled_explicit_process_review_releases_session_lease() {
    let state = Arc::new(Mutex::new(MockState {
        source_results: review_results(),
        tool_delay_ms: 10_000,
        ..Default::default()
    }));
    let mock = serve(
        Router::new()
            .route("/mcp", post(mcp))
            .with_state(state.clone()),
    )
    .await;
    let config = test_config(&mock.url, 15_000, false, 1);
    let agent_state = Arc::new(crate::AppState {
        config,
        project_data: None,
        approvals: Default::default(),
        warmups: Default::default(),
    });
    let session = uuid::Uuid::new_v4().to_string();
    drop(crate::sessions::bind_chat(&session, REPO_ID).unwrap());
    let request = json!({
        "sessionId":session, "repositoryId":REPO_ID,
        "modelId":"33333333-3333-3333-3333-333333333333"
    });
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(header::AUTHORIZATION, "Bearer test-token".parse().unwrap());
    let task = tokio::spawn(async move {
        crate::review_process(
            State(agent_state),
            headers,
            axum::body::Bytes::from(request.to_string()),
        )
        .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while !state
            .lock()
            .unwrap()
            .mcp_methods
            .iter()
            .any(|m| m == "tools/call")
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(
        crate::sessions::bind_existing_process_review(&session, REPO_ID)
            .unwrap()
            .is_none()
    );
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    let lease = crate::sessions::bind_existing_process_review(&session, REPO_ID)
        .unwrap()
        .unwrap();
    drop(lease);
    crate::sessions::clear_session(&session).unwrap();
}

#[tokio::test]
async fn explicit_process_review_is_denied_during_web_key_gate() {
    let state = Arc::new(Mutex::new(MockState::default()));
    let mock = serve(
        Router::new()
            .route("/mcp", post(mcp))
            .with_state(state.clone()),
    )
    .await;
    let mut config = test_config(&mock.url, 5000, false, 1);
    config.modelm8_process = Some(Arc::new(crate::mcp::StdioManager::pending_web_key()));
    let agent = serve(crate::router(config)).await;
    let session = uuid::Uuid::new_v4().to_string();
    drop(crate::sessions::bind_chat(&session, REPO_ID).unwrap());
    let response = reqwest::Client::new()
        .post(format!("{}/v1/process-model/review", agent.url))
        .bearer_auth("test-token")
        .json(&json!({"sessionId":session,"repositoryId":REPO_ID,"modelId":uuid::Uuid::new_v4().to_string()}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(state.lock().unwrap().mcp_methods.is_empty());
    crate::sessions::clear_session(&session).unwrap();
}

#[tokio::test]
async fn source_review_reports_structured_findings_and_current_model() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("source_review", json!({"query": "Ärendeprocess"})),
            call("source_review", json!({"query": ""})),
        ]),
        source_results: review_results(),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state.clone()).await;
    let client = reqwest::Client::new();
    let (status, result) = send(
        &client,
        &agent,
        source_request("review-success", "Granska modellen Ärendeprocess"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let reply = result["reply"].as_str().unwrap();
    for evidence in [
        "activity-missing-input-bo",
        "error/methodology",
        "Indata saknas",
        "Lägg till indata",
        "Registrera",
        "vertex-1",
        "warning/layout",
        "Överlapp",
        REPO_ID,
        "33333333-3333-3333-3333-333333333333",
        "inte källtrohet",
    ] {
        assert!(reply.contains(evidence), "missing {evidence}: {reply}");
    }
    assert_eq!(
        result["toolsUsed"],
        json!(["find_models", "describe_process", "review_process_model"])
    );
    let mut current = source_request("review-current", "Granska den här modellen");
    current["context"]["modelId"] = json!("33333333-3333-3333-3333-333333333333");
    let (status, result) = send(&client, &agent, current).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(
        result["toolsUsed"],
        json!(["describe_process", "review_process_model"])
    );
    let guard = state.lock().unwrap();
    for tool in &guard.tools {
        assert_eq!(tool["arguments"]["repositoryId"], REPO_ID);
        assert!(
            ["find_models", "describe_process", "review_process_model"]
                .contains(&tool["name"].as_str().unwrap())
        );
        if tool["name"] == "review_process_model" {
            assert_eq!(
                tool["arguments"],
                json!({"repositoryId": REPO_ID, "modelId": "33333333-3333-3333-3333-333333333333"})
            );
        }
    }
    drop(guard);
    for session in ["review-success", "review-current"] {
        crate::sessions::clear_session(session).unwrap();
    }
}

#[tokio::test]
async fn source_review_rejects_errors_incomplete_and_wrong_model() {
    for (index, bad) in [
        json!({"isError": true, "content": [{"type": "text", "text": "synthetic failure"}]}),
        source_result(json!({"modelId": "33333333-3333-3333-3333-333333333333", "ok": true})),
        source_result(json!({"modelId": "44444444-4444-4444-4444-444444444444", "findings": [], "ok": true, "summary": {"errorCount":0, "warningCount":0, "infoCount":0, "ok":true}})),
        source_result(json!({"modelId": "33333333-3333-3333-3333-333333333333", "modelKind": "process", "findings": [], "ok": true, "summary": {"errorCount":1, "warningCount":0, "infoCount":0, "ok":true}})),
    ].into_iter().enumerate() {
        let session = format!("review-error-{index}");
        let mut results = review_results();
        results.insert("review_process_model".into(), bad);
        let state = Arc::new(Mutex::new(MockState {
            replies: VecDeque::from([call("source_review", json!({"query": "Ärendeprocess"}))]),
            source_results: results, ..Default::default()
        }));
        let (_mock, agent) = setup_source(state).await;
        let (status, result) = send(&reqwest::Client::new(), &agent, source_request(&session, "Granska Ärendeprocess")).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{result}");
        assert_eq!(result["reply"], "");
        assert!(result["error"].as_str().is_some_and(|s| !s.is_empty()));
        crate::sessions::clear_session(&session).unwrap();
    }
}

#[tokio::test]
async fn modelm8_error_secrets_do_not_reach_api_or_provider() {
    const SECRET: &str = "synthetic-secret-api-provider";
    let bad = json!({
        "isError": true,
        "content": [{"type":"text", "text": format!("2c8 API GET /repo/{SECRET} failed with 503: {SECRET}")}],
        "structuredContent": {"token": SECRET}
    });

    let state = Arc::new(Mutex::new(MockState {
        source_results: HashMap::from([("list_repositories".into(), bad.clone())]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_with_llm(state.clone(), 6, false).await;
    let mut body = request("lista repon");
    body["sessionId"] = json!("redaction-rule");
    let (status, response) = send(&reqwest::Client::new(), &agent, body).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(!response.to_string().contains(SECRET));
    assert!(
        response["error"]
            .as_str()
            .unwrap()
            .contains("list_repositories (HTTP 503")
    );
    assert!(state.lock().unwrap().chats.is_empty());

    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([call("source_role", json!({"query":"Handläggare"}))]),
        source_results: HashMap::from([("search_symbols".into(), bad.clone())]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state.clone()).await;
    let (status, response) = send(
        &reqwest::Client::new(),
        &agent,
        source_request("redaction-source", "Vad ansvarar Handläggare för?"),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(!response.to_string().contains(SECRET));
    assert!(
        response["error"]
            .as_str()
            .unwrap()
            .contains("search_symbols (HTTP 503")
    );
    {
        let state = state.lock().unwrap();
        assert_eq!(state.chats.len(), 1);
        assert!(!json!(state.chats).to_string().contains(SECRET));
    }

    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call(
                "review_process_model",
                json!({"modelId":"bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"}),
            ),
            json!({"role":"assistant", "content":"Granskningen misslyckades."}),
        ]),
        source_results: HashMap::from([("review_process_model".into(), bad)]),
        ..Default::default()
    }));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let mut body = request("Granska modellen");
    body["sessionId"] = json!("redaction-legacy");
    let (status, response) = send(&reqwest::Client::new(), &agent, body).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!response.to_string().contains(SECRET));
    let state = state.lock().unwrap();
    assert_eq!(state.chats.len(), 2);
    assert!(!json!(state.chats).to_string().contains(SECRET));
    let content = state.chats[1]["messages"][3]["content"].as_str().unwrap();
    assert!(
        content.contains("review_process_model (HTTP 503"),
        "{content}"
    );
    drop(state);
    for session in ["redaction-rule", "redaction-source", "redaction-legacy"] {
        crate::sessions::clear_session(session).unwrap();
    }
}

#[tokio::test]
async fn modelm8_http_rpc_errors_do_not_expose_server_message() {
    let state = Arc::new(Mutex::new(MockState {
        rpc_error: Some("synthetic-secret-rpc".into()),
        ..Default::default()
    }));
    let (_mock, agent) = setup_with_llm(state, 6, false).await;
    let mut body = request("lista repon");
    body["sessionId"] = json!("redaction-rpc");
    let (status, response) = send(&reqwest::Client::new(), &agent, body).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(!response.to_string().contains("synthetic-secret-rpc"));
    assert!(
        response["error"]
            .as_str()
            .unwrap()
            .contains("modelM8 request failed")
    );
    crate::sessions::clear_session("redaction-rpc").unwrap();
}

#[tokio::test]
async fn source_review_is_explicit_and_session_and_repo_scoped() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("source_review", json!({"query": "Ärendeprocess"})),
            call("source_review", json!({"query": ""})),
            call("source_review", json!({"query": ""})),
            call("source_review", json!({"query": ""})),
            call("source_review", json!({"query": "Ärendeprocess"})),
            call("source_review", json!({"query": "Ärendeprocess"})),
        ]),
        source_results: review_results(),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state.clone()).await;
    let client = reqwest::Client::new();
    let (status, _) = send(
        &client,
        &agent,
        source_request("review-isolation-a", "Granska Ärendeprocess"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, result) = send(
        &client,
        &agent,
        source_request("review-isolation-a", "Granska den"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(
        result["toolsUsed"],
        json!(["describe_process", "review_process_model"])
    );
    let (status, result) = send(
        &client,
        &agent,
        source_request("review-isolation-b", "Granska den"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(result["reply"].as_str().unwrap().contains("Ange namnet"));
    let mut switched = source_request("review-isolation-a", "Granska den");
    switched["context"]["repositoryId"] = json!("87654321-4321-4321-4321-cba987654321");
    let (status, result) = send(&client, &agent, switched).await;
    assert_eq!(status, StatusCode::CONFLICT, "{result}");
    assert_eq!(result["reply"], "");
    let (_, result) = send(
        &client,
        &agent,
        source_request("review-isolation-b", "Beskriv Ärendeprocess"),
    )
    .await;
    assert_eq!(result["toolsUsed"], json!([]));
    let (_, result) = send(
        &client,
        &agent,
        source_request("review-isolation-b", "Granska inte Ärendeprocess"),
    )
    .await;
    assert_eq!(result["toolsUsed"], json!([]));
    let guard = state.lock().unwrap();
    assert_eq!(
        guard
            .tools
            .iter()
            .filter(|t| t["name"] == "review_process_model")
            .count(),
        2
    );
    assert!(
        guard
            .tools
            .iter()
            .all(|t| t["arguments"]["repositoryId"] == REPO_ID)
    );
    drop(guard);
    for session in ["review-isolation-a", "review-isolation-b"] {
        crate::sessions::clear_session(session).unwrap();
    }
}

#[tokio::test]
async fn source_review_empty_findings_are_not_approval_and_missing_model_is_explicit() {
    let mut results = review_results();
    results.insert(
        "review_process_model".into(),
        source_result(json!({
            "modelId": "33333333-3333-3333-3333-333333333333", "modelKind": "process", "ok": true,
            "summary": {"errorCount": 0, "warningCount": 0, "infoCount": 0, "ok": true},
            "findings": []
        })),
    );
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("source_review", json!({"query": "Ärendeprocess"})),
            call("source_review", json!({"query": ""})),
            call("source_review", json!({"query": "Saknad"})),
        ]),
        source_results: results,
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state.clone()).await;
    let client = reqwest::Client::new();
    let (status, result) = send(
        &client,
        &agent,
        source_request("review-empty", "Granska Ärendeprocess"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let reply = result["reply"].as_str().unwrap();
    assert!(reply.contains("Inga fynd rapporterades"));
    assert!(reply.contains("inte källtrohet eller ett godkännande"));
    let mut no_model = source_request("review-missing", "Granska modellen");
    no_model["context"]
        .as_object_mut()
        .unwrap()
        .remove("modelId");
    let (status, result) = send(&client, &agent, no_model).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(result["reply"].as_str().unwrap().contains("Ange namnet"));
    state
        .lock()
        .unwrap()
        .source_results
        .insert("find_models".into(), source_result(json!({"models": []})));
    let (status, result) = send(
        &client,
        &agent,
        source_request("review-missing", "Granska Saknad"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(result["reply"].as_str().unwrap().contains("Ingen träff"));
    let guard = state.lock().unwrap();
    assert_eq!(
        guard
            .tools
            .iter()
            .filter(|t| t["name"] == "review_process_model")
            .count(),
        1
    );
    drop(guard);
    for session in ["review-empty", "review-missing"] {
        crate::sessions::clear_session(session).unwrap();
    }
}

#[tokio::test]
async fn source_review_process_map_accepts_omitted_optional_finding_fields() {
    let mut results = review_results();
    results.insert(
        "describe_process".into(),
        source_result(json!({
            "overview": {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Karta", "modelType": "PROCESS"},
            "kind": "process-map-candidate"
        })),
    );
    results.insert(
        "review_process_model".into(),
        source_result(json!({
            "modelId": "33333333-3333-3333-3333-333333333333", "modelKind": "process-map",
            "ok": true, "summary": {"errorCount": 0, "warningCount": 1, "infoCount": 1, "ok": true},
            "findings": [
                {"id": "flow-edge-crossings", "severity": "warning", "category": "layout",
                 "message": "En korsning.", "suggestion": "Förenkla."},
                {"id": "non-orthogonal-flow", "severity": "info", "category": "layout",
                 "message": "Ett segment."}
            ]
        })),
    );
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("source_review", json!({"query": "Ärendeprocess"})),
            call("source_review", json!({"query": "Ärendeprocess"})),
        ]),
        source_results: results,
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state.clone()).await;
    let (status, result) = send(
        &reqwest::Client::new(),
        &agent,
        source_request("review-map", "Granska Ärendeprocess"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let reply = result["reply"].as_str().unwrap();
    for evidence in [
        "processkarta",
        "flow-edge-crossings",
        "En korsning.",
        "Förenkla.",
        "non-orthogonal-flow",
        "Ett segment.",
        "0 fel, 1 varningar, 1 information",
        "omfattningskontroller för processkartor ingår inte",
    ] {
        assert!(reply.contains(evidence), "missing {evidence}: {reply}");
    }
    state.lock().unwrap().source_results.insert(
        "review_process_model".into(),
        source_result(json!({
            "modelId": "33333333-3333-3333-3333-333333333333", "modelKind": "process-map",
            "ok": true, "summary": {"errorCount": 0, "warningCount": 0, "infoCount": 0, "ok": true},
            "findings": []
        })),
    );
    let (status, result) = send(
        &reqwest::Client::new(),
        &agent,
        source_request("review-map", "Granska Ärendeprocess"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let reply = result["reply"].as_str().unwrap();
    assert!(reply.contains("Inga fynd rapporterades"));
    assert!(reply.contains("omfattningskontroller för processkartor ingår inte"));
    assert!(reply.contains("inte källtrohet eller ett godkännande"));
    crate::sessions::clear_session("review-map").unwrap();
}

#[tokio::test]
async fn source_review_rejects_null_malformed_and_incomplete_contracts() {
    let valid = json!({
        "modelId": "33333333-3333-3333-3333-333333333333", "modelKind": "process",
        "ok": false, "summary": {"errorCount": 1, "warningCount": 0, "infoCount": 0, "ok": false},
        "findings": [{"id": "activity-missing-input-bo", "severity": "error",
            "category": "methodology", "message": "Indata saknas."}]
    });
    let mut cases = Vec::new();
    for field in ["suggestion", "titles", "vertexIds"] {
        let mut value = valid.clone();
        value["findings"][0][field] = Value::Null;
        cases.push(value);
    }
    let mut invalid_element = valid.clone();
    invalid_element["findings"][0]["vertexIds"] = json!(["vertex-1", null]);
    cases.push(invalid_element);
    let mut missing_finding = valid.clone();
    missing_finding["findings"][0]
        .as_object_mut()
        .unwrap()
        .remove("message");
    cases.push(missing_finding);
    let mut null_summary = valid.clone();
    null_summary["summary"] = Value::Null;
    cases.push(null_summary);
    let mut missing_count = valid.clone();
    missing_count["summary"]
        .as_object_mut()
        .unwrap()
        .remove("warningCount");
    cases.push(missing_count);
    let mut bad_ok = valid.clone();
    bad_ok["ok"] = json!(true);
    cases.push(bad_ok);
    let mut unknown = valid.clone();
    unknown["modelKind"] = json!("unknown");
    unknown["findings"] = json!([]);
    unknown["ok"] = json!(true);
    unknown["summary"] = json!({"errorCount": 0, "warningCount": 0, "infoCount": 0, "ok": true});
    cases.push(unknown);
    let mut missing_kind = valid.clone();
    missing_kind.as_object_mut().unwrap().remove("modelKind");
    cases.push(missing_kind);
    let mut mismatched_kind = valid;
    mismatched_kind["modelKind"] = json!("process-map");
    cases.push(mismatched_kind);

    for (index, value) in cases.into_iter().enumerate() {
        let session = format!("review-contract-{index}");
        let mut results = review_results();
        results.insert("describe_process".into(), source_result(json!({
            "overview": {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Ärendeprocess", "modelType": "process"},
            "kind": "activity-process"
        })));
        results.insert("review_process_model".into(), source_result(value));
        let state = Arc::new(Mutex::new(MockState {
            replies: VecDeque::from([call("source_review", json!({"query": "Ärendeprocess"}))]),
            source_results: results,
            ..Default::default()
        }));
        let (_mock, agent) = setup_source(state).await;
        let (status, result) = send(
            &reqwest::Client::new(),
            &agent,
            source_request(&session, "Granska Ärendeprocess"),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::SERVICE_UNAVAILABLE,
            "case {index}: {result}"
        );
        assert_eq!(result["reply"], "");
        assert!(result["error"].as_str().is_some_and(|s| !s.is_empty()));
        crate::sessions::clear_session(&session).unwrap();
    }
}

#[tokio::test]
async fn ollama_provider_contract_preserves_request_response_and_error() {
    async fn exercise<P: LlmProvider>(provider: &P)
    where
        P::Error: std::fmt::Debug,
    {
        assert_eq!(provider.list_models().await.unwrap(), ["test-model"]);
        let messages = vec![Message::new("user", "Hej")];
        let tools = json!([{"type": "function", "function": {"name": "find_models"}}]);
        let response = provider.send(&messages, &tools).await.unwrap();
        assert_eq!(response.content, "Svar");
        assert_eq!(response.thinking.as_deref(), Some("tanke"));
        assert_eq!(response.tool_calls[0].arguments().unwrap()["query"], "hej");
        let error = provider.send(&messages, &tools).await.unwrap_err();
        assert_eq!(error.to_string(), "Ollama /api/chat HTTP 500");
    }

    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([json!({
            "role": "assistant", "content": "Svar", "thinking": "tanke",
            "tool_calls": [{"function": {"name": "find_models", "arguments": "{\"query\":\"hej\"}"}}]
        })]),
        ..Default::default()
    }));
    let mock = serve(
        Router::new()
            .route("/api/tags", get(tags))
            .route("/api/chat", post(chat))
            .with_state(state.clone()),
    )
    .await;
    let config = test_config(&mock.url, 5000, true, 6);
    let provider = provider::ollama(&config).unwrap();
    exercise(&provider).await;
    let state = state.lock().unwrap();
    assert_eq!(
        state.chats[0],
        json!({
            "model": "test-model",
            "stream": false,
            "messages": [{"role": "user", "content": "Hej"}],
            "tools": [{"type": "function", "function": {"name": "find_models"}}]
        })
    );
    assert_eq!(state.chats[1], state.chats[0]);
}

#[tokio::test]
async fn ollama_error_kinds_are_safe_and_preserve_existing_responses() {
    use crate::provider::{ProviderError, ProviderErrorKind};

    let slow = serve(Router::new().route(
        "/api/tags",
        get(|| async {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            Json(json!({"models": []}))
        }),
    ))
    .await;
    let mut config = test_config(&slow.url, 5000, true, 6);
    config.ollama_timeout_ms = 50;
    let client = crate::ollama::OllamaClient::new(&config).unwrap();
    assert_eq!(
        client.list_models().await.unwrap_err().kind(),
        ProviderErrorKind::Timeout
    );

    let mut stopped = serve(Router::new()).await;
    stopped.task.abort();
    let _ = (&mut stopped.task).await;
    config.ollama_base_url = format!("{}/secret-url-component", stopped.url);
    config.ollama_timeout_ms = 5000;
    let error = crate::ollama::OllamaClient::new(&config)
        .unwrap()
        .list_models()
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ProviderErrorKind::Unavailable);
    assert!(!format!("{:?}", error.kind()).contains("secret-url-component"));

    let invalid = serve(
        Router::new()
            .route("/api/tags", get(|| async { "{invalid" }))
            .route("/api/chat", post(|| async { Json(json!({})) })),
    )
    .await;
    config.ollama_base_url = invalid.url.clone();
    let client = crate::ollama::OllamaClient::new(&config).unwrap();
    assert_eq!(
        client.list_models().await.unwrap_err().kind(),
        ProviderErrorKind::InvalidResponse
    );
    assert_eq!(
        client.send(&[], &json!([])).await.unwrap_err().kind(),
        ProviderErrorKind::InvalidResponse
    );

    let state = Arc::new(Mutex::new(MockState {
        tags_response: Some((StatusCode::OK, json!({"models": [{"name": ""}]}))),
        ..Default::default()
    }));
    let mock = serve(
        Router::new()
            .route("/api/tags", get(tags))
            .with_state(state),
    )
    .await;
    config.ollama_base_url = mock.url.clone();
    let client = crate::ollama::OllamaClient::new(&config).unwrap();
    assert!(client.list_models().await.unwrap().is_empty());
    let error = client.list_models_strict().await.unwrap_err();
    assert_eq!(error.kind(), ProviderErrorKind::InvalidResponse);
    assert_eq!(
        error.to_string(),
        "Ollama /api/tags returned an empty model name"
    );

    let server_error = serve(Router::new().route(
        "/api/tags",
        get(|| async { StatusCode::INTERNAL_SERVER_ERROR }),
    ))
    .await;
    config.ollama_base_url = server_error.url.clone();
    let error = crate::ollama::OllamaClient::new(&config)
        .unwrap()
        .list_models()
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ProviderErrorKind::Other);
    assert_eq!(error.to_string(), "Ollama /api/tags HTTP 500");
}

#[tokio::test]
async fn provider_error_contract_classifies_http_failures_without_response_bodies() {
    use crate::provider::{ProviderError, ProviderErrorKind};

    async fn exercise<P: LlmProvider>(provider: &P, status: u16, expected: ProviderErrorKind) {
        for error in [
            provider.list_models().await.err().unwrap(),
            provider.send(&[], &json!([])).await.err().unwrap(),
        ] {
            assert_eq!(error.kind(), expected);
            assert!(error.to_string().ends_with(&format!("HTTP {status}")));
            assert!(!error.to_string().contains("private-response"));
        }
    }

    for (status, expected) in [
        (401, ProviderErrorKind::Authentication),
        (403, ProviderErrorKind::PermissionDenied),
        (429, ProviderErrorKind::RateLimited),
        (502, ProviderErrorKind::ServiceUnavailable),
        (503, ProviderErrorKind::ServiceUnavailable),
        (504, ProviderErrorKind::ServiceUnavailable),
        (500, ProviderErrorKind::Other),
    ] {
        let response =
            move || async move { (StatusCode::from_u16(status).unwrap(), "private-response") };
        let mock = serve(
            Router::new()
                .route("/api/tags", get(response))
                .route("/api/chat", post(response)),
        )
        .await;
        let config = test_config(&mock.url, 5000, true, 6);
        exercise(&provider::ollama(&config).unwrap(), status, expected).await;
    }
}

#[tokio::test]
async fn provider_double_runs_tool_cycle_under_jaine_policy() {
    #[derive(Debug)]
    struct FakeError;
    impl std::fmt::Display for FakeError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("No reply")
        }
    }
    impl crate::provider::ProviderError for FakeError {
        fn kind(&self) -> crate::provider::ProviderErrorKind {
            crate::provider::ProviderErrorKind::Other
        }
    }
    struct FakeProvider {
        replies: Mutex<VecDeque<Message>>,
        requests: Mutex<Vec<Vec<Message>>>,
    }

    impl LlmProvider for FakeProvider {
        type Error = FakeError;

        async fn list_models(&self) -> Result<Vec<String>, Self::Error> {
            Ok(vec!["test-model".into()])
        }

        async fn send(&self, messages: &[Message], _tools: &Value) -> Result<Message, Self::Error> {
            self.requests.lock().unwrap().push(messages.to_vec());
            self.replies.lock().unwrap().pop_front().ok_or(FakeError)
        }
    }

    let state = Arc::new(Mutex::new(MockState::default()));
    let mock = serve(
        Router::new()
            .route("/mcp", post(mcp))
            .with_state(state.clone()),
    )
    .await;
    let mut config = test_config(&mock.url, 5000, true, 6);
    config.ollama_model = "different-ollama-model".into();
    let provider = FakeProvider {
        replies: Mutex::new(VecDeque::from([
            serde_json::from_value(call("not_allowed", json!({}))).unwrap(),
            serde_json::from_value(call("search_documents", json!({"query": "hej"}))).unwrap(),
            Message::new("assistant", "Klart"),
        ])),
        requests: Mutex::new(Vec::new()),
    };
    let request = serde_json::from_value(request("Visa dokument")).unwrap();
    let session = "fake-provider-cycle";
    let result = crate::chat::handle_chat_with_provider(
        &config,
        &request,
        session,
        "test-model",
        &provider,
        None,
    )
    .await
    .unwrap();
    assert_eq!(result.reply, "Klart");
    assert_eq!(result.tools_used, ["not_allowed", "search_documents"]);
    let requests = provider.requests.lock().unwrap();
    let rejected: Value = serde_json::from_str(&requests[1][3].content).unwrap();
    assert_eq!(rejected["error"], "Unknown tool: not_allowed");
    assert_eq!(requests[2][5].role, "tool");
    assert_eq!(
        requests[2][5].tool_name.as_deref(),
        Some("search_documents")
    );
    assert_eq!(requests[2][5].content, "Dokument A");
    let state = state.lock().unwrap();
    assert_eq!(state.tools.len(), 1);
    assert_eq!(state.tools[0]["name"], "search_documents");
    drop(state);
    drop(requests);
    crate::sessions::clear_session(session).unwrap();
}

#[tokio::test]
async fn source_role_uses_selected_symbol_and_renders_evidence() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([call("source_role", json!({"query": "Handläggare"}))]),
        source_results: HashMap::from([
            (
                "search_symbols".into(),
                source_result(json!({"symbols": [
                    {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"}
                ]})),
            ),
            (
                "find_symbol_usage".into(),
                source_result(json!({
                    "symbol": {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"},
                    "scannedModels": 1, "truncated": false,
                    "usages": [{"modelId": "33333333-3333-3333-3333-333333333333", "modelTitle": "Ärendeprocess",
                        "responsibleForActivities": [{"title": "Registrera ärende"}]}]
                })),
            ),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state.clone()).await;
    let (status, result) = send(
        &reqwest::Client::new(),
        &agent,
        source_request("source-role", "Vad ansvarar Handläggare för?"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let reply = result["reply"].as_str().unwrap();
    for evidence in ["Handläggare", "Ärendeprocess", "Registrera ärende"] {
        assert!(reply.contains(evidence), "missing {evidence}: {reply}");
    }
    assert!(
        reply.contains("Test Repo") || reply.contains(REPO_ID),
        "{reply}"
    );
    assert!(
        reply.contains("11111111-1111-1111-1111-111111111111"),
        "{reply}"
    );
    let state = state.lock().unwrap();
    assert_eq!(
        state.chats.len(),
        1,
        "source evidence must not be handed back to the LLM"
    );
    assert_eq!(
        state
            .tools
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["search_symbols", "find_symbol_usage"]
    );
    assert_eq!(state.tools[0]["arguments"]["repositoryId"], REPO_ID);
    assert_eq!(state.tools[0]["arguments"]["query"], "Handläggare");
    assert_eq!(state.tools[0]["arguments"]["objectType"], "role");
    assert_eq!(state.tools[0]["arguments"]["maxResults"], "500");
    assert_eq!(state.tools[1]["arguments"]["repositoryId"], REPO_ID);
    assert_eq!(
        state.tools[1]["arguments"]["symbolId"],
        "11111111-1111-1111-1111-111111111111"
    );
    assert_eq!(state.tools[1]["arguments"]["maxModels"], 200);
    drop(state);
    crate::sessions::clear_session("source-role").unwrap();
}

#[tokio::test]
async fn source_role_accepts_older_usage_results_and_reports_unknown_scope() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([call("source_role", json!({"query": "Handläggare"}))]),
        source_results: HashMap::from([
            (
                "search_symbols".into(),
                source_result(json!({"symbols": [
                    {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"}
                ]})),
            ),
            (
                "find_symbol_usage".into(),
                source_result(json!({
                    "symbol": {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"},
                    "usages": [{"modelId": "33333333-3333-3333-3333-333333333333", "modelTitle": "Ärendeprocess",
                        "responsibleForActivities": [{"title": "Registrera ärende"}]}]
                })),
            ),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state).await;
    let (status, result) = send(
        &reqwest::Client::new(),
        &agent,
        source_request("source-role-legacy", "Vad ansvarar Handläggare för?"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let reply = result["reply"].as_str().unwrap();
    assert!(reply.contains("Registrera ärende"));
    assert!(reply.contains("Antal genomsökta modeller: okänt"));
    assert!(reply.contains("Sökningens omfattning är okänd"));
    assert!(reply.contains("Källa: 2c8"));
    crate::sessions::clear_session("source-role-legacy").unwrap();
}

#[tokio::test]
async fn source_role_rejects_invalid_usage_scope_fields() {
    for (session, scope) in [
        ("source-invalid-scanned", json!({"scannedModels": "10"})),
        ("source-invalid-truncated", json!({"truncated": null})),
    ] {
        let mut usage = json!({
            "symbol": {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"},
            "usages": []
        });
        usage
            .as_object_mut()
            .unwrap()
            .extend(scope.as_object().unwrap().clone());
        let state = Arc::new(Mutex::new(MockState {
            replies: VecDeque::from([call("source_role", json!({"query": "Handläggare"}))]),
            source_results: HashMap::from([
                (
                    "search_symbols".into(),
                    source_result(json!({"symbols": [
                        {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"}
                    ]})),
                ),
                ("find_symbol_usage".into(), source_result(usage)),
            ]),
            ..Default::default()
        }));
        let (_mock, agent) = setup_source(state).await;
        let (status, result) = send(
            &reqwest::Client::new(),
            &agent,
            source_request(session, "Vad ansvarar Handläggare för?"),
        )
        .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(result["error"].as_str().unwrap().contains("ogiltig"));
        crate::sessions::clear_session(session).unwrap();
    }
}

#[tokio::test]
async fn source_process_uses_selected_model_and_renders_evidence() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([call("source_process", json!({"query": "Ärendeprocess"}))]),
        source_results: HashMap::from([
            (
                "find_models".into(),
                source_result(json!({"models": [
                    {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Ärendeprocess"}
                ]})),
            ),
            (
                "describe_process".into(),
                source_result(json!({
                    "overview": {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Ärendeprocess", "modelType": "PROCESS"},
                    "summaryText": "Ärendet registreras och kontrolleras.", "kind": "process"
                })),
            ),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state.clone()).await;
    let (status, result) = send(
        &reqwest::Client::new(),
        &agent,
        source_request("source-process", "Beskriv Ärendeprocess"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let reply = result["reply"].as_str().unwrap();
    for evidence in [
        "Ärendeprocess",
        "Ärendet registreras och kontrolleras.",
        "33333333-3333-3333-3333-333333333333",
    ] {
        assert!(reply.contains(evidence), "missing {evidence}: {reply}");
    }
    assert!(
        reply.contains("Test Repo") || reply.contains(REPO_ID),
        "{reply}"
    );
    let state = state.lock().unwrap();
    assert_eq!(state.chats.len(), 1);
    assert_eq!(
        state
            .tools
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["find_models", "describe_process"]
    );
    assert_eq!(state.tools[0]["arguments"]["repositoryId"], REPO_ID);
    assert_eq!(state.tools[0]["arguments"]["query"], "Ärendeprocess");
    assert_eq!(state.tools[1]["arguments"]["repositoryId"], REPO_ID);
    assert_eq!(
        state.tools[1]["arguments"]["modelId"],
        "33333333-3333-3333-3333-333333333333"
    );
    drop(state);
    crate::sessions::clear_session("source-process").unwrap();
}

#[tokio::test]
async fn source_model_list_and_role_followup_use_model_context() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("source_process", json!({"query": "ledningens genomgång"})),
            call(
                "source_role",
                json!({"query": "Vilka roller finns i denna modell?"}),
            ),
        ]),
        source_results: HashMap::from([
            (
                "find_models".into(),
                source_result(json!({"models": [{
                    "uuid": "33333333-3333-3333-3333-333333333333",
                    "title": "Genomföra ledningens genomgång"
                }]})),
            ),
            (
                "describe_process".into(),
                source_result(json!({
                    "overview": {"uuid": "33333333-3333-3333-3333-333333333333",
                        "title": "Genomföra ledningens genomgång", "modelType": "PROCESS"},
                    "summaryText": "Beskrivning som inte ska ersätta en lista."
                })),
            ),
            (
                "get_roles_and_responsibilities".into(),
                source_result(json!({"performers": [
                    {"title": "Koncern-VD", "objectType": "ROLE", "symbolId": "11111111-1111-1111-1111-111111111111"},
                    {"title": "Koncern-VD", "objectType": "ROLE", "symbolId": "11111111-1111-1111-1111-111111111111"},
                    {"title": "Kvalitetschef", "objectType": "ROLE", "symbolId": "22222222-2222-2222-2222-222222222222"},
                    {"title": "Position", "objectType": "POSITION", "symbolId": "44444444-4444-4444-4444-444444444444"}
                ]})),
            ),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state.clone()).await;
    let client = reqwest::Client::new();
    let session = "source-model-list-roles";
    let (status, list) = send(
        &client,
        &agent,
        source_request(
            session,
            "Lista alla modeller som heter ledningens genomgång",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["toolsUsed"], json!(["find_models"]));
    assert!(
        list["reply"]
            .as_str()
            .unwrap()
            .contains("Genomföra ledningens genomgång")
    );
    let (status, roles) = send(
        &client,
        &agent,
        source_request(session, "Vilka roller finns i denna modell?"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{roles}");
    let reply = roles["reply"].as_str().unwrap();
    assert_eq!(reply.matches("Koncern-VD").count(), 1);
    assert!(reply.contains("Kvalitetschef"));
    assert!(!reply.contains("Position"));
    assert!(!reply.contains("Beskrivning som inte ska ersätta en lista."));
    assert_eq!(
        roles["toolsUsed"],
        json!(["describe_process", "get_roles_and_responsibilities"])
    );
    crate::sessions::clear_session(session).unwrap();
}

#[tokio::test]
async fn source_roles_in_named_model_does_not_search_model_name_as_role() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([call(
            "source_role",
            json!({"query": "ledningens genomgång"}),
        )]),
        source_results: HashMap::from([
            (
                "find_models".into(),
                source_result(json!({"models": [{
                    "uuid": "33333333-3333-3333-3333-333333333333",
                    "title": "Genomföra ledningens genomgång"
                }]})),
            ),
            (
                "describe_process".into(),
                source_result(json!({
                    "overview": {"uuid": "33333333-3333-3333-3333-333333333333",
                        "title": "Genomföra ledningens genomgång", "modelType": "PROCESS"}
                })),
            ),
            (
                "get_roles_and_responsibilities".into(),
                source_result(json!({"performers": [
                    {"title": "Koncern-VD", "objectType": "ROLE", "symbolId": "11111111-1111-1111-1111-111111111111"}
                ]})),
            ),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state.clone()).await;
    let session = "source-named-model-roles";
    let (status, result) = send(
        &reqwest::Client::new(),
        &agent,
        source_request(
            session,
            "Lista alla roller i modellen ledningens genomgång?",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(result["reply"].as_str().unwrap().contains("Koncern-VD"));
    assert_eq!(
        result["toolsUsed"],
        json!([
            "find_models",
            "describe_process",
            "get_roles_and_responsibilities"
        ])
    );
    assert!(
        state
            .lock()
            .unwrap()
            .tools
            .iter()
            .all(|tool| tool["name"] != "search_symbols")
    );
    crate::sessions::clear_session(session).unwrap();
}

#[tokio::test]
async fn source_model_list_with_multiple_matches_does_not_choose_for_followup() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("source_models", json!({"query": "ledningens genomgång"})),
            call("source_model_roles", json!({"query": ""})),
        ]),
        source_results: HashMap::from([(
            "find_models".into(),
            source_result(json!({"models": [
                {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Ledningens genomgång"},
                {"uuid": "44444444-4444-4444-4444-444444444444", "title": "Planera ledningens genomgång"}
            ]})),
        )]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state.clone()).await;
    let client = reqwest::Client::new();
    let session = "source-model-list-ambiguous";
    let (status, list) = send(
        &client,
        &agent,
        source_request(
            session,
            "Lista alla modeller som heter ledningens genomgång",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert!(
        list["reply"]
            .as_str()
            .unwrap()
            .contains("Planera ledningens genomgång")
    );
    let (status, roles) = send(
        &client,
        &agent,
        source_request(session, "Vilka roller finns i denna modell?"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{roles}");
    assert!(roles["reply"].as_str().unwrap().contains("Ange namnet"));
    assert_eq!(roles["toolsUsed"], json!([]));
    assert_eq!(state.lock().unwrap().tools.len(), 1);
    crate::sessions::clear_session(session).unwrap();
}

#[tokio::test]
async fn source_named_role_in_model_uses_exact_model_underlay() {
    for (session, performers, expected) in [
        (
            "role-in-model-found",
            json!([
                {"title": "Koncern-VD", "objectType": "ROLE", "symbolId": "11111111-1111-1111-1111-111111111111"}
            ]),
            "Rollen \"Koncern-VD\" finns",
        ),
        (
            "role-in-model-absent",
            json!([
                {"title": "VD", "objectType": "ROLE", "symbolId": "22222222-2222-2222-2222-222222222222"}
            ]),
            "Ingen roll med namnet \"Koncern-VD\"",
        ),
    ] {
        let state = Arc::new(Mutex::new(MockState {
            replies: VecDeque::from([call(
                "source_role_in_model",
                json!({
                    "query": "ledningens genomgång", "role_query": "Koncern-VD"
                }),
            )]),
            source_results: HashMap::from([
                (
                    "find_models".into(),
                    source_result(json!({"models": [{
                        "uuid": "33333333-3333-3333-3333-333333333333",
                        "title": "Genomföra ledningens genomgång"
                    }]})),
                ),
                (
                    "describe_process".into(),
                    source_result(json!({
                        "overview": {"uuid": "33333333-3333-3333-3333-333333333333",
                            "title": "Genomföra ledningens genomgång", "modelType": "PROCESS"}
                    })),
                ),
                (
                    "get_roles_and_responsibilities".into(),
                    source_result(json!({"performers": performers})),
                ),
            ]),
            ..Default::default()
        }));
        let (_mock, agent) = setup_source(state).await;
        let (status, result) = send(
            &reqwest::Client::new(),
            &agent,
            source_request(
                session,
                "Finns ingen Koncern-VD i modellen ledningens genomgång?",
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{result}");
        assert!(
            result["reply"].as_str().unwrap().contains(expected),
            "{result}"
        );
        assert_eq!(
            result["toolsUsed"],
            json!([
                "find_models",
                "describe_process",
                "get_roles_and_responsibilities"
            ])
        );
        if session == "role-in-model-absent" {
            assert!(result["reply"].as_str().unwrap().contains("annan version"));
        }
        crate::sessions::clear_session(session).unwrap();
    }
}

#[tokio::test]
async fn source_named_role_in_model_rejects_unsafe_planner_selection() {
    for (session, reply) in [
        (
            "role-in-model-shortened",
            call(
                "source_role_in_model",
                json!({
                    "query": "ledningens genomgång", "role_query": "VD"
                }),
            ),
        ),
        (
            "role-in-model-wrong-tool",
            call(
                "source_models",
                json!({
                    "query": "ledningens genomgång"
                }),
            ),
        ),
    ] {
        let state = Arc::new(Mutex::new(MockState {
            replies: VecDeque::from([reply]),
            ..Default::default()
        }));
        let (_mock, agent) = setup_source(state).await;
        let (status, result) = send(
            &reqwest::Client::new(),
            &agent,
            source_request(
                session,
                "Finns ingen Koncern-VD i modellen ledningens genomgång?",
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{result}");
        assert!(
            result["reply"]
                .as_str()
                .unwrap()
                .contains("identifiera både rollen och modellen säkert")
        );
        assert_eq!(result["toolsUsed"], json!([]));
        crate::sessions::clear_session(session).unwrap();
    }
}

#[tokio::test]
async fn source_mode_rejects_free_text_and_query_not_in_question() {
    for (session, planner_reply) in [
        (
            "source-free-text",
            json!({"role": "assistant", "content": "PÅHITTAD GENERISK FAKTA"}),
        ),
        (
            "source-invented-query",
            call("source_role", json!({"query": "PåhittadRoll"})),
        ),
    ] {
        let state = Arc::new(Mutex::new(MockState {
            replies: VecDeque::from([planner_reply]),
            ..Default::default()
        }));
        let (_mock, agent) = setup_source(state.clone()).await;
        let (_, result) = send(
            &reqwest::Client::new(),
            &agent,
            source_request(session, "Vad ansvarar Handläggare för?"),
        )
        .await;
        assert!(
            !result.to_string().contains("PÅHITTAD GENERISK FAKTA"),
            "{result}"
        );
        let state = state.lock().unwrap();
        assert!(
            state.tools.iter().all(|tool| {
                tool["arguments"]["query"] != "PåhittadRoll"
                    && tool["arguments"]["titleQuery"] != "PåhittadRoll"
            }),
            "{:?}",
            state.tools
        );
        drop(state);
        crate::sessions::clear_session(session).unwrap();
    }
}

#[tokio::test]
async fn source_role_empty_ambiguous_and_tool_errors_do_not_invent_facts() {
    let cases = [
        ("source-empty", source_result(json!({"symbols": []}))),
        (
            "source-ambiguous",
            source_result(json!({"symbols": [
                {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"},
                {"uuid": "22222222-2222-2222-2222-222222222222", "title": "Handläggare", "objectType": "ROLE"}
            ]})),
        ),
        (
            "source-error",
            json!({"isError": true,
            "content": [{"type": "text", "text": "Källan är inte tillgänglig"}]}),
        ),
    ];
    for (session, search_result) in cases {
        let state = Arc::new(Mutex::new(MockState {
            replies: VecDeque::from([
                call("source_role", json!({"query": "Handläggare"})),
                json!({"role": "assistant", "content": "PÅHITTAD GENERISK FAKTA"}),
            ]),
            source_results: HashMap::from([("search_symbols".into(), search_result)]),
            ..Default::default()
        }));
        let (_mock, agent) = setup_source(state.clone()).await;
        let (_, result) = send(
            &reqwest::Client::new(),
            &agent,
            source_request(session, "Vad ansvarar Handläggare för?"),
        )
        .await;
        assert!(
            !result.to_string().contains("PÅHITTAD GENERISK FAKTA"),
            "{result}"
        );
        let state = state.lock().unwrap();
        assert_eq!(state.chats.len(), 1, "must not ask LLM to fill gaps");
        assert!(
            state.tools.iter().all(|t| t["name"] != "find_symbol_usage"),
            "{:?}",
            state.tools
        );
        drop(state);
        crate::sessions::clear_session(session).unwrap();
    }
}

#[tokio::test]
async fn source_process_empty_and_ambiguous_do_not_describe_a_model() {
    for (session, models) in [
        ("source-process-empty", json!([])),
        (
            "source-process-ambiguous",
            json!([
                {"uuid": "44444444-4444-4444-4444-444444444444", "title": "Ärendeprocess"},
                {"uuid": "55555555-5555-5555-5555-555555555555", "title": "Ärendeprocess"}
            ]),
        ),
    ] {
        let state = Arc::new(Mutex::new(MockState {
            replies: VecDeque::from([
                call("source_process", json!({"query": "Ärendeprocess"})),
                json!({"role": "assistant", "content": "PÅHITTAD GENERISK FAKTA"}),
            ]),
            source_results: HashMap::from([(
                "find_models".into(),
                source_result(json!({"models": models})),
            )]),
            ..Default::default()
        }));
        let (_mock, agent) = setup_source(state.clone()).await;
        let (_, result) = send(
            &reqwest::Client::new(),
            &agent,
            source_request(session, "Beskriv Ärendeprocess"),
        )
        .await;
        assert!(
            !result.to_string().contains("PÅHITTAD GENERISK FAKTA"),
            "{result}"
        );
        let state = state.lock().unwrap();
        assert_eq!(state.chats.len(), 1);
        assert!(state.tools.iter().all(|t| t["name"] != "describe_process"));
        drop(state);
        crate::sessions::clear_session(session).unwrap();
    }
}

#[tokio::test]
async fn source_mode_rejects_truncated_or_mismatched_results() {
    let cases = [
        (
            "source-truncated",
            HashMap::from([(
                "find_models".into(),
                source_result(json!({
                    "truncated": true, "preview": "{\"models\":"
                })),
            )]),
        ),
        (
            "source-mismatch",
            HashMap::from([
                (
                    "find_models".into(),
                    source_result(json!({"models": [{
                        "uuid": "33333333-3333-3333-3333-333333333333", "title": "Ärendeprocess"
                    }]})),
                ),
                (
                    "describe_process".into(),
                    source_result(json!({
                        "overview": {"uuid": "44444444-4444-4444-4444-444444444444", "title": "Annan process", "modelType": "PROCESS"},
                        "summaryText": "Fel källa", "kind": "process"
                    })),
                ),
            ]),
        ),
        (
            "source-not-process",
            HashMap::from([
                (
                    "find_models".into(),
                    source_result(json!({"models": [{
                        "uuid": "33333333-3333-3333-3333-333333333333", "title": "Ärendeprocess"
                    }]})),
                ),
                (
                    "describe_process".into(),
                    source_result(json!({
                        "overview": {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Ärendeprocess", "modelType": "OTHER"},
                        "summaryText": "Fel modelltyp", "kind": "process"
                    })),
                ),
            ]),
        ),
    ];
    for (session, source_results) in cases {
        let state = Arc::new(Mutex::new(MockState {
            replies: VecDeque::from([call("source_process", json!({"query": "Ärendeprocess"}))]),
            source_results,
            ..Default::default()
        }));
        let (_mock, agent) = setup_source(state).await;
        let (status, result) = send(
            &reqwest::Client::new(),
            &agent,
            source_request(session, "Beskriv Ärendeprocess"),
        )
        .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(result["reply"], "");
        assert!(result["error"].as_str().is_some_and(|s| !s.is_empty()));
        crate::sessions::clear_session(session).unwrap();
    }
}

#[tokio::test]
async fn source_process_repo_switch_requires_new_session() {
    const OTHER_REPO: &str = "87654321-4321-4321-4321-cba987654321";
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("source_process", json!({"query": "Ärendeprocess"})),
            call("source_process", json!({"query": "Ärendeprocess"})),
        ]),
        source_results: HashMap::from([
            (
                "find_models".into(),
                source_result(json!({"models": [
                    {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Ärendeprocess"}
                ]})),
            ),
            (
                "describe_process".into(),
                source_result(json!({
                    "overview": {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Ärendeprocess", "modelType": "PROCESS"},
                    "summaryText": "Ärendet registreras.", "kind": "process"
                })),
            ),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state.clone()).await;
    let client = reqwest::Client::new();
    let (status, result) = send(
        &client,
        &agent,
        source_request("source-switch", "Beskriv Ärendeprocess"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let mut second = source_request("source-switch", "Beskriv Ärendeprocess i detta repo");
    second["context"]["repositoryId"] = json!(OTHER_REPO);
    second["context"]["repositoryName"] = json!("Andra repot");
    let (status, result) = send(&client, &agent, second).await;
    assert_eq!(status, StatusCode::CONFLICT, "{result}");
    assert_eq!(result["reply"], "");
    let state = state.lock().unwrap();
    let calls: Vec<_> = state
        .tools
        .iter()
        .filter(|t| t["name"] == "find_models" || t["name"] == "describe_process")
        .collect();
    assert_eq!(calls.len(), 2);
    assert!(
        calls[..2]
            .iter()
            .all(|t| t["arguments"]["repositoryId"] == REPO_ID)
    );
    drop(state);
    crate::sessions::clear_session("source-switch").unwrap();
}

#[tokio::test]
async fn source_followup_refetches_and_cannot_reuse_source_after_repo_switch() {
    const OTHER_REPO: &str = "87654321-4321-4321-4321-cba987654321";
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("source_process", json!({"query": "Ärendeprocess"})),
            call("source_process", json!({"query": ""})),
            call("source_process", json!({"query": ""})),
        ]),
        source_results: HashMap::from([
            (
                "find_models".into(),
                source_result(json!({"models": [
                    {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Ärendeprocess"}
                ]})),
            ),
            (
                "describe_process".into(),
                source_result(json!({
                    "overview": {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Ärendeprocess", "modelType": "PROCESS"},
                    "summaryText": "Ärendet registreras.", "kind": "process"
                })),
            ),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state.clone()).await;
    let client = reqwest::Client::new();
    let (status, result) = send(
        &client,
        &agent,
        source_request("source-followup", "Beskriv Ärendeprocess"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let (status, result) = send(
        &client,
        &agent,
        source_request("source-followup", "Berätta mer om den"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(
        result["reply"]
            .as_str()
            .unwrap()
            .contains("Ärendet registreras.")
    );
    let mut switched = source_request("source-followup", "Berätta mer om den");
    switched["context"]["repositoryId"] = json!(OTHER_REPO);
    let (status, result) = send(&client, &agent, switched).await;
    assert_eq!(status, StatusCode::CONFLICT, "{result}");
    assert_eq!(result["reply"], "");
    let state = state.lock().unwrap();
    let calls: Vec<_> = state
        .tools
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        calls,
        ["find_models", "describe_process", "describe_process"]
    );
    assert!(
        state
            .tools
            .iter()
            .all(|t| t["arguments"]["repositoryId"] == REPO_ID)
    );
    drop(state);
    crate::sessions::clear_session("source-followup").unwrap();
}

#[tokio::test]
async fn source_role_followup_finds_unique_process_and_uses_its_raci() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("source_role", json!({"query": "Handläggare"})),
            call("source_process", json!({"query": "ledningens genomgång"})),
            call("source_role", json!({"query": ""})),
        ]),
        source_results: HashMap::from([
            (
                "search_symbols".into(),
                source_result(json!({"symbols": [
                    {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"}
                ]})),
            ),
            (
                "find_symbol_usage".into(),
                source_result(json!({
                    "symbol": {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"},
                    "scannedModels": 1, "truncated": false, "usages": []
                })),
            ),
            (
                "find_models".into(),
                source_result(json!({"models": [
                    {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Genomföra ledningens genomgång"}
                ]})),
            ),
            (
                "describe_process".into(),
                source_result(json!({
                    "overview": {"uuid": "33333333-3333-3333-3333-333333333333",
                        "title": "Genomföra ledningens genomgång", "modelType": "PROCESS"},
                    "summaryText": "Generell processbeskrivning", "kind": "process"
                })),
            ),
            (
                "get_roles_and_responsibilities".into(),
                source_result(json!({"activities": [
                    {"title": "Förbereda underlag", "responsible": [
                        {"symbolId": "11111111-1111-1111-1111-111111111111", "title": "Handläggare"}
                    ]},
                    {"title": "Fatta beslut", "responsible": [
                        {"symbolId": "22222222-2222-2222-2222-222222222222", "title": "Chef"}
                    ]}
                ]})),
            ),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state.clone()).await;
    let client = reqwest::Client::new();
    let session = "source-role-process";
    let (status, _) = send(
        &client,
        &agent,
        source_request(session, "Vad gör Handläggare?"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, result) = send(
        &client,
        &agent,
        source_request(session, "Vad har hen för uppgifter i ledningens genomgång?"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let reply = result["reply"].as_str().unwrap();
    assert!(reply.contains("Handläggare"));
    assert!(reply.contains("Genomföra ledningens genomgång"));
    assert!(reply.contains("Förbereda underlag"));
    assert!(!reply.contains("Fatta beslut"));
    assert!(!reply.contains("Generell processbeskrivning"));
    assert!(!reply.contains("Ange processmodellens UUID"));
    assert_eq!(
        result["toolsUsed"],
        json!([
            "find_models",
            "describe_process",
            "get_roles_and_responsibilities"
        ])
    );
    let (status, result) = send(&client, &agent, source_request(session, "Vad gör hen?")).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(result["reply"].as_str().unwrap().contains("Handläggare"));
    let state = state.lock().unwrap();
    assert_eq!(state.tools.last().unwrap()["name"], "find_symbol_usage");
    drop(state);
    crate::sessions::clear_session(session).unwrap();
}

#[tokio::test]
async fn source_person_reference_requires_a_role_in_current_repo() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("source_role", json!({"query": "Handläggare"})),
            call("source_process", json!({"query": "ledningens genomgång"})),
        ]),
        source_results: HashMap::from([
            (
                "search_symbols".into(),
                source_result(json!({"symbols": [
                    {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"}
                ]})),
            ),
            (
                "find_symbol_usage".into(),
                source_result(json!({
                    "symbol": {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"},
                    "usages": []
                })),
            ),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state.clone()).await;
    let client = reqwest::Client::new();
    let session = "source-role-repo-switch";
    let (status, _) = send(
        &client,
        &agent,
        source_request(session, "Vad gör Handläggare?"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let mut followup = source_request(session, "Vad har hen för uppgifter i ledningens genomgång?");
    followup["context"]["repositoryId"] = json!("87654321-4321-4321-4321-cba987654321");
    let (status, result) = send(&client, &agent, followup).await;
    assert_eq!(status, StatusCode::CONFLICT, "{result}");
    assert_eq!(result["reply"], "");
    assert!(result["toolsUsed"].as_array().unwrap().is_empty());
    assert!(
        state
            .lock()
            .unwrap()
            .tools
            .iter()
            .all(|tool| tool["name"] != "find_models")
    );
    crate::sessions::clear_session(session).unwrap();
}

#[tokio::test]
async fn source_role_process_reports_unidentified_responsibility_links() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("source_role", json!({"query": "Handläggare"})),
            call("source_process", json!({"query": "ledningens genomgång"})),
        ]),
        source_results: HashMap::from([
            (
                "search_symbols".into(),
                source_result(json!({"symbols": [
                    {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"}
                ]})),
            ),
            (
                "find_symbol_usage".into(),
                source_result(json!({
                    "symbol": {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"},
                    "usages": []
                })),
            ),
            (
                "find_models".into(),
                source_result(json!({"models": [
                    {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Genomföra ledningens genomgång"}
                ]})),
            ),
            (
                "describe_process".into(),
                source_result(json!({
                    "overview": {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Genomföra ledningens genomgång", "modelType": "PROCESS"}
                })),
            ),
            (
                "get_roles_and_responsibilities".into(),
                source_result(json!({"activities": [
                    {"title": "Kontrollera", "responsible": [{"title": "Handläggare"}]}
                ]})),
            ),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state).await;
    let client = reqwest::Client::new();
    let session = "source-role-unknown-responsible";
    let (status, _) = send(
        &client,
        &agent,
        source_request(session, "Vad gör Handläggare?"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, result) = send(
        &client,
        &agent,
        source_request(session, "Vad har hen för uppgifter i ledningens genomgång?"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let reply = result["reply"].as_str().unwrap();
    assert!(reply.contains("saknar giltigt symbol-id"));
    assert!(!reply.contains("- Kontrollera"));
    crate::sessions::clear_session(session).unwrap();
}

#[tokio::test]
async fn source_role_process_keeps_role_while_user_disambiguates() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("source_role", json!({"query": "Handläggare"})),
            call("source_process", json!({"query": "genomgång"})),
            call(
                "source_process",
                json!({"query": "33333333-3333-3333-3333-333333333333"}),
            ),
        ]),
        source_results: HashMap::from([
            (
                "search_symbols".into(),
                source_result(json!({"symbols": [
                    {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"}
                ]})),
            ),
            (
                "find_symbol_usage".into(),
                source_result(json!({
                    "symbol": {"uuid": "11111111-1111-1111-1111-111111111111", "title": "Handläggare", "objectType": "ROLE"},
                    "usages": []
                })),
            ),
            (
                "find_models".into(),
                source_result(json!({"models": [
                    {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Ledningens genomgång"},
                    {"uuid": "44444444-4444-4444-4444-444444444444", "title": "Årlig genomgång"}
                ]})),
            ),
            (
                "describe_process".into(),
                source_result(json!({
                    "overview": {"uuid": "33333333-3333-3333-3333-333333333333", "title": "Ledningens genomgång", "modelType": "PROCESS"},
                    "summaryText": "Generell beskrivning"
                })),
            ),
            (
                "get_roles_and_responsibilities".into(),
                source_result(json!({"activities": [
                    {"title": "Förbereda underlag", "responsible": [
                        {"symbolId": "11111111-1111-1111-1111-111111111111"}
                    ]}
                ]})),
            ),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup_source(state).await;
    let client = reqwest::Client::new();
    let session = "source-role-disambiguation";
    let (status, _) = send(
        &client,
        &agent,
        source_request(session, "Vad gör Handläggare?"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, result) = send(
        &client,
        &agent,
        source_request(session, "Vad gör hen i genomgång?"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(
        result["reply"]
            .as_str()
            .unwrap()
            .contains("Ange processmodellens UUID")
    );
    let (status, result) = send(
        &client,
        &agent,
        source_request(session, "33333333-3333-3333-3333-333333333333"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(
        result["reply"]
            .as_str()
            .unwrap()
            .contains("Förbereda underlag")
    );
    assert!(
        !result["reply"]
            .as_str()
            .unwrap()
            .contains("Generell beskrivning")
    );
    crate::sessions::clear_session(session).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn full_history_rejects_chat_before_external_calls() {
    if !extended_history_test_child(
        "integration_tests::full_history_rejects_chat_before_external_calls",
    ) {
        return;
    }
    let state = Arc::new(Mutex::new(MockState::default()));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let id = "history-full-integration";
    drop(crate::sessions::bind_chat(id, REPO_ID).unwrap());
    for _ in 0..255 {
        crate::sessions::append_session_turn(id, crate::sessions::TurnRole::User, "synthetic")
            .unwrap();
    }
    let (status, body) = send(
        &reqwest::Client::new(),
        &agent,
        source_request(id, "synthetic"),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        body["error"],
        "session history is full; start a new session"
    );
    let state = state.lock().unwrap();
    assert!(state.chats.is_empty());
    assert!(state.tools.is_empty());
    assert_eq!(state.tag_requests, 0);
    drop(state);
    crate::sessions::clear_session(id).unwrap();
}

#[tokio::test]
async fn chat_runs_tools_and_preserves_session_history() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call(
                "search_documents",
                json!("{\"repositoryId\":\" test repo \",\"query\":\".\"}"),
            ),
            json!({"role": "assistant", "content": " Dokument A "}),
            json!({"role": "assistant", "content": "Uppföljning"}),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let client = reqwest::Client::new();
    let health: Value = client
        .get(format!("{}/health", agent.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["ollama"]["ok"], true);
    assert_eq!(health["ollama"]["models"], json!(["test-model"]));

    let (status, body) = send(&client, &agent, request("Visa dokument")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["reply"], "Dokument A");
    assert_eq!(body["toolsUsed"], json!(["search_documents"]));
    assert!(body["error"].is_null());

    let (status, body) = send(&client, &agent, request("Berätta mer")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["reply"], "Uppföljning");

    let state = state.lock().unwrap();
    assert_eq!(state.tools.len(), 2);
    assert_eq!(state.tools[0]["name"], "list_repositories");
    assert_eq!(state.tools[1]["name"], "search_documents");
    assert_eq!(
        state.tools[1]["arguments"],
        json!({"repositoryId": REPO_ID, "query": "-"})
    );
    assert_eq!(state.chats.len(), 3);
    for chat in &state.chats {
        assert_eq!(chat["model"], "test-model");
        assert_eq!(chat["stream"], false);
    }
    let prompt = state.chats[0]["messages"][0]["content"].as_str().unwrap();
    assert!(prompt.contains("Den ser ut sôm ett åkkôrspök"));
    assert!(prompt.contains("Den ä att uschlig men den dôger"));
    assert!(
        state.chats[0]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["function"]["name"] == "review_process_model")
    );
    assert_eq!(state.chats[1]["messages"][3]["role"], "tool");
    assert_eq!(
        state.chats[1]["messages"][3]["tool_name"],
        "search_documents"
    );
    assert_eq!(state.chats[2]["messages"][1]["content"], "Visa dokument");
    assert_eq!(state.chats[2]["messages"][2]["content"], "Dokument A");
    let follow_up = state.chats[2]["messages"][3]["content"].as_str().unwrap();
    assert!(follow_up.starts_with("[JAIne] "), "{follow_up}");
    assert!(
        follow_up.ends_with("[/JAIne]\n\nBerätta mer"),
        "{follow_up}"
    );
    // A model server can reuse its work only on an unchanged start of the prompt.
    assert_eq!(state.chats[0]["messages"][0], state.chats[2]["messages"][0]);
    assert_eq!(state.chats[0]["tools"], state.chats[2]["tools"]);
    drop(state);
    crate::sessions::clear_session("integration-test").unwrap();
}

#[tokio::test]
async fn progress_marks_a_failed_call_in_the_ordinary_loop() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("search_documents", json!({})),
            call("search_documents", json!({})),
            json!({"role": "assistant", "content": "Byt inte repository."}),
        ]),
        write_blocked: true,
        // Long enough to read the progress while the second call runs.
        tool_delay_ms: 500,
        ..Default::default()
    }));
    let (_mock, agent) = setup(state, 6).await;
    let client = reqwest::Client::new();
    let session = "progress-failed-call";
    let mut question = request("Visa dokument");
    question["sessionId"] = json!(session);
    question["interactiveApproval"] = json!(true);
    let (asking, url) = (client.clone(), agent.url.clone());
    let answer = tokio::spawn(async move {
        asking
            .post(format!("{url}/v1/chat"))
            .bearer_auth("test-token")
            .json(&question)
            .send()
            .await
            .unwrap()
            .status()
    });
    let url = format!("{}/v1/chat/progress?sessionId={session}", agent.url);
    let steps = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let progress: Value = client
                .get(&url)
                .bearer_auth("test-token")
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if progress["count"].as_u64() >= Some(1) {
                return progress["steps"].clone();
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        steps[0],
        json!({"tool": "search_documents", "failed": true})
    );
    assert_eq!(answer.await.unwrap(), StatusCode::OK);
    crate::sessions::clear_session(session).unwrap();
}

#[tokio::test]
async fn write_blocked_hint_is_sent_to_ollama() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("search_documents", json!({})),
            json!({"role": "assistant", "content": "Byt inte repository."}),
        ]),
        write_blocked: true,
        ..Default::default()
    }));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let mut body = request("Visa dokument");
    body["sessionId"] = json!("write-blocked-test");
    let (status, result) = send(&reqwest::Client::new(), &agent, body).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(result["toolsUsed"], json!(["search_documents"]));
    let state = state.lock().unwrap();
    assert_eq!(
        state.tools[0]["arguments"],
        json!({"repositoryId": REPO_ID, "query": "-"})
    );
    let tool_content = state.chats[1]["messages"][3]["content"].as_str().unwrap();
    let tool_result: Value = serde_json::from_str(tool_content).unwrap();
    assert!(
        tool_result["hint"]
            .as_str()
            .unwrap()
            .contains("get_write_scope")
    );
    assert_eq!(tool_result["repositoryIdUsed"], REPO_ID);
    drop(state);
    crate::sessions::clear_session("write-blocked-test").unwrap();
}

#[tokio::test]
async fn interactive_review_forwards_concrete_findings_through_agent_api() {
    let model_id = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let review = json!({
        "modelId": model_id,
        "modelTitle": "Hantera ansökan",
        "modelKind": "process",
        "ok": false,
        "summary": {"errorCount": 1, "warningCount": 0, "infoCount": 0, "ok": false},
        "findings": [{
            "id": "activity-missing-input-bo",
            "severity": "error",
            "category": "methodology",
            "message": "Activity \"Granska ansökan\" has no FLOW business-object input.",
            "suggestion": "Add a value/artefact BO on the left of the activity and connect with FLOW (left-in).",
            "titles": ["Granska ansökan"],
            "vertexIds": []
        }],
        "summaryText": "Hantera ansökan — granskning (process):\n1 error(s), 0 warning(s), 0 info."
    });
    let reply = "Den ser ut sôm ett åkkôrspök. Granska ansökan saknar indata; lägg till ett verksamhetsobjekt och en FLOW-relation.";
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("review_process_model", json!({"modelId": model_id})),
            json!({"role": "assistant", "content": reply}),
        ]),
        source_results: HashMap::from([(
            "review_process_model".into(),
            json!({"content": [{"type": "text", "text": review.to_string()}]}),
        )]),
        ..Default::default()
    }));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let mut body = request("Granska modellen");
    body["sessionId"] = json!("review-findings-test");
    body["context"]["modelId"] = json!(model_id);
    body["context"]["modelTitle"] = json!("Hantera ansökan");
    let (status, result) = send(&reqwest::Client::new(), &agent, body).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(result["toolsUsed"], json!(["review_process_model"]));
    assert_eq!(result["reply"], reply);
    assert!(result["error"].is_null());
    let state = state.lock().unwrap();
    assert_eq!(state.tools.len(), 1);
    assert_eq!(state.tools[0]["name"], "review_process_model");
    assert_eq!(
        state.tools[0]["arguments"],
        json!({"repositoryId": REPO_ID, "modelId": model_id})
    );
    assert_eq!(state.chats.len(), 2);
    let instructions = state.chats[0]["messages"][0]["content"].as_str().unwrap();
    assert!(!instructions.contains(model_id));
    assert!(!instructions.contains(REPO_ID));
    let question = state.chats[0]["messages"][1]["content"].as_str().unwrap();
    assert!(question.contains(REPO_ID));
    assert!(question.contains(model_id));
    assert!(question.contains("modelTitle: Hantera ansökan"));
    let tool_message = &state.chats[1]["messages"][3];
    assert_eq!(tool_message["role"], "tool");
    assert_eq!(tool_message["tool_name"], "review_process_model");
    let forwarded: Value = serde_json::from_str(tool_message["content"].as_str().unwrap()).unwrap();
    assert_eq!(forwarded, review);
    drop(state);
    crate::sessions::clear_session("review-findings-test").unwrap();
}

#[tokio::test]
async fn interactive_review_tool_error_reaches_provider_and_agent_remains_available() {
    let model_id = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("review_process_model", json!({"modelId": model_id})),
            json!({"role": "assistant", "content": "Modellen kunde inte granskas: modellen finns inte."}),
            json!({"role": "assistant", "content": "Jag kan hjälpa till igen."}),
        ]),
        source_results: HashMap::from([(
            "review_process_model".into(),
            json!({"isError": true, "content": [{"type": "text", "text": "Model not found"}]}),
        )]),
        ..Default::default()
    }));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let client = reqwest::Client::new();
    let mut body = request("Granska modellen");
    body["sessionId"] = json!("review-error-test");
    body["context"]["modelId"] = json!(model_id);
    let (status, result) = send(&client, &agent, body.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(result["toolsUsed"], json!(["review_process_model"]));
    assert_eq!(
        result["reply"],
        "Modellen kunde inte granskas: modellen finns inte."
    );
    assert!(result["error"].is_null());

    body["message"] = json!("Kan du hjälpa mig igen?");
    let (status, result) = send(&client, &agent, body).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(result["reply"], "Jag kan hjälpa till igen.");
    assert_eq!(result["toolsUsed"], json!([]));
    let state = state.lock().unwrap();
    assert_eq!(state.tools.len(), 1);
    assert_eq!(state.tools[0]["name"], "review_process_model");
    assert_eq!(
        state.tools[0]["arguments"],
        json!({"repositoryId": REPO_ID, "modelId": model_id})
    );
    let tool_message = &state.chats[1]["messages"][3];
    assert_eq!(tool_message["role"], "tool");
    assert_eq!(tool_message["tool_name"], "review_process_model");
    let error: Value = serde_json::from_str(tool_message["content"].as_str().unwrap()).unwrap();
    assert_eq!(error["tool"], "review_process_model");
    assert!(
        error["error"]
            .as_str()
            .unwrap()
            .contains("tool error in review_process_model")
    );
    assert!(!error.to_string().contains("Model not found"));
    drop(state);
    crate::sessions::clear_session("review-error-test").unwrap();
}

#[tokio::test]
async fn unknown_tool_is_reported_and_round_limit_returns_503() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            call("list_documents", json!({})),
            call("list_documents", json!({})),
        ]),
        ..Default::default()
    }));
    let (_mock, agent) = setup(state.clone(), 2).await;
    let mut body = request("Visa dokument");
    body["sessionId"] = json!("round-limit-test");
    let (status, result) = send(&reqwest::Client::new(), &agent, body).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        result["error"]
            .as_str()
            .unwrap()
            .contains("Max tool-rundor (2)")
    );
    assert_eq!(result["toolsUsed"], json!([]));
    let state = state.lock().unwrap();
    let tool_result: Value =
        serde_json::from_str(state.chats[1]["messages"][3]["content"].as_str().unwrap()).unwrap();
    assert_eq!(tool_result["error"], "Unknown tool: list_documents");
    assert!(state.tools.is_empty());
    drop(state);
    crate::sessions::clear_session("round-limit-test").unwrap();
}

#[tokio::test]
async fn missing_model_and_invalid_tool_arguments_return_503() {
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([call("search_documents", json!("{"))]),
        missing_model: true,
        ..Default::default()
    }));
    let (_mock, agent) = setup(state.clone(), 6).await;
    let client = reqwest::Client::new();
    let health: Value = client
        .get(format!("{}/health", agent.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["ollama"]["ok"], false);
    let (status, result) = send(&client, &agent, request("Test")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(result["error"].as_str().unwrap().contains("Modell saknas"));
    state.lock().unwrap().missing_model = false;
    let mut body = request("Test");
    body["sessionId"] = json!("invalid-arguments-test");
    let (status, result) = send(&client, &agent, body).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        result["error"]
            .as_str()
            .unwrap()
            .contains("Ogiltiga argument")
    );
    assert!(state.lock().unwrap().tools.is_empty());
    crate::sessions::clear_session("invalid-arguments-test").unwrap();
}

#[tokio::test]
async fn unavailable_ollama_is_reported_in_health_and_chat() {
    let state = Arc::new(Mutex::new(MockState::default()));
    let (mut mock, agent) = setup(state, 6).await;
    mock.task.abort();
    let _ = (&mut mock.task).await;
    let client = reqwest::Client::new();
    let health: Value = client
        .get(format!("{}/health", agent.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["ollama"]["ok"], false);
    assert!(
        health["ollama"]["error"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );
    let (status, result) = send(&client, &agent, request("Test")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(result["error"].as_str().is_some_and(|s| !s.is_empty()));
}

#[tokio::test]
async fn ollama_errors_do_not_expose_url_credentials_or_server_body() {
    let mut stopped = serve(Router::new()).await;
    stopped.task.abort();
    let _ = (&mut stopped.task).await;
    let secret_url = stopped
        .url
        .replace("http://", "http://synthetic-user:synthetic-password@")
        + "/synthetic-path?token=synthetic-query";
    for source_grounded in [false, true] {
        let mut config = test_config(&stopped.url, 5000, true, 6);
        config.ollama_base_url = secret_url.clone();
        config.source_grounded = source_grounded;
        let agent = serve(crate::router(config)).await;
        let client = reqwest::Client::new();
        let health: Value = client
            .get(format!("{}/health", agent.url))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let session_id = format!("ollama-redaction-unavailable-{source_grounded}");
        let mut body = request("Test");
        body["sessionId"] = json!(session_id);
        let (status, response) = send(&client, &agent, body).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        for value in [
            health["ollama"]["error"].as_str(),
            response["error"].as_str(),
        ] {
            let error = value.unwrap();
            assert!(error.contains("anslutningen misslyckades"));
            for secret in [
                "synthetic-user",
                "synthetic-password",
                "synthetic-path",
                "synthetic-query",
            ] {
                assert!(!error.contains(secret));
            }
        }
        crate::sessions::clear_session(&session_id).unwrap();
    }

    let mock = serve(
        Router::new()
            .route(
                "/api/tags",
                get(|| async { Json(json!({"models": [{"name": "test-model"}]})) }),
            )
            .route(
                "/api/chat",
                post(|| async {
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "synthetic-secret-in-body",
                    )
                }),
            ),
    )
    .await;
    let agent = serve(crate::router(test_config(&mock.url, 5000, true, 6))).await;
    let mut body = request("Test");
    body["sessionId"] = json!("ollama-redaction-server-body");
    let (status, response) = send(&reqwest::Client::new(), &agent, body).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let error = response["error"].as_str().unwrap();
    assert!(error.contains("Ollama /api/chat HTTP 500"));
    assert!(!error.contains("synthetic-secret-in-body"));
    crate::sessions::clear_session("ollama-redaction-server-body").unwrap();
}

#[tokio::test]
async fn ollama_timeout_error_does_not_expose_url() {
    let mock = serve(Router::new().fallback(|| async {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        "late"
    }))
    .await;
    let mut config = test_config(&mock.url, 5000, true, 6);
    config.ollama_base_url = mock
        .url
        .replace("http://", "http://synthetic-user:synthetic-password@")
        + "/synthetic-path?token=synthetic-query";
    config.ollama_timeout_ms = 50;
    let agent = serve(crate::router(config)).await;
    let health: Value = reqwest::Client::new()
        .get(format!("{}/health", agent.url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let error = health["ollama"]["error"].as_str().unwrap();
    assert!(error.contains("tidsgränsen överskreds"));
    for secret in [
        "synthetic-user",
        "synthetic-password",
        "synthetic-path",
        "synthetic-query",
    ] {
        assert!(!error.contains(secret));
    }
    let mut body = request("Test");
    body["sessionId"] = json!("ollama-redaction-timeout");
    let (status, response) = send(&reqwest::Client::new(), &agent, body).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let error = response["error"].as_str().unwrap();
    assert!(error.contains("tidsgränsen överskreds"));
    for secret in [
        "synthetic-user",
        "synthetic-password",
        "synthetic-path",
        "synthetic-query",
    ] {
        assert!(!error.contains(secret));
    }
    crate::sessions::clear_session("ollama-redaction-timeout").unwrap();
}

#[tokio::test]
async fn an_empty_reply_is_asked_again_once_in_each_round() {
    let empty = json!({"role": "assistant", "content": "", "thinking": "Jag söker."});
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            empty.clone(),
            call("search_documents", json!({})),
            empty,
            json!({"role": "assistant", "content": "Klart"}),
        ]),
        ..Default::default()
    }));
    // Asking again takes none of the tool rounds.
    let (_mock, agent) = setup(state.clone(), 2).await;
    let mut body = request("Test");
    body["sessionId"] = json!("empty-reply-retry");
    let (status, result) = send(&reqwest::Client::new(), &agent, body).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["reply"], "Klart");
    assert_eq!(result["toolsUsed"], json!(["search_documents"]));
    let state = state.lock().unwrap();
    assert_eq!(state.chats.len(), 4);
    // The empty reply is left out of the repeated request.
    assert_eq!(state.chats[0]["messages"], state.chats[1]["messages"]);
    assert_eq!(state.chats[2]["messages"], state.chats[3]["messages"]);
    assert_eq!(state.tools.len(), 1);
    drop(state);
    crate::sessions::clear_session("empty-reply-retry").unwrap();
}

#[tokio::test]
async fn empty_assistant_reply_returns_503() {
    let empty = json!({"role": "assistant", "content": " "});
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([empty.clone(), empty]),
        ..Default::default()
    }));
    let (_mock, agent) = setup(state, 6).await;
    let mut body = request("Test");
    body["sessionId"] = json!("empty-reply-test");
    let (status, result) = send(&reqwest::Client::new(), &agent, body).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(result["error"].as_str().unwrap().contains("tomt svar"));
    crate::sessions::clear_session("empty-reply-test").unwrap();
}

#[tokio::test]
async fn mcp_handles_multiline_sse_and_initializes_each_call() {
    let state = Arc::new(Mutex::new(MockState {
        sse_tools: true,
        ..Default::default()
    }));
    let (mock, _agent) = setup(state.clone(), 6).await;
    let config = test_config(&mock.url, 5000, false, 6);
    for _ in 0..2 {
        let result = crate::mcp::call_modelm8_tool(&config, "list_repositories", json!({}))
            .await
            .unwrap();
        assert_eq!(result.text, "repos");
        assert_eq!(result.structured.unwrap()[0]["uuid"], REPO_ID);
    }
    let state = state.lock().unwrap();
    assert_eq!(
        state
            .mcp_methods
            .iter()
            .filter(|m| *m == "initialize")
            .count(),
        2
    );
    assert_eq!(
        state
            .mcp_methods
            .iter()
            .filter(|m| *m == "notifications/initialized")
            .count(),
        2
    );
    assert_eq!(
        state
            .mcp_methods
            .iter()
            .filter(|m| *m == "tools/call")
            .count(),
        2
    );
}

#[tokio::test]
async fn mcp_reports_malformed_responses_and_timeouts() {
    let state = Arc::new(Mutex::new(MockState {
        malformed_tool: true,
        ..Default::default()
    }));
    let (mock, _agent) = setup(state.clone(), 6).await;
    let config = test_config(&mock.url, 2000, false, 6);
    assert!(
        crate::mcp::call_modelm8_tool(&config, "list_repositories", json!({}))
            .await
            .is_err()
    );
    {
        let mut state = state.lock().unwrap();
        state.malformed_tool = false;
        state.tool_delay_ms = 500;
    }
    let config = test_config(&mock.url, 50, false, 6);
    let started = std::time::Instant::now();
    let error = crate::mcp::call_modelm8_tool(&config, "list_repositories", json!({}))
        .await
        .unwrap_err();
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
    assert!(!error.to_string().is_empty());
}

#[tokio::test]
async fn selected_local_source_is_one_turn_only_and_ollama_only() {
    use std::{fs, path::PathBuf};
    use uuid::Uuid;

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("chat-project-source-{}", Uuid::new_v4()));
    fs::create_dir_all(&root).unwrap();
    let data = root.join("Data");
    let state = Arc::new(Mutex::new(MockState {
        replies: VecDeque::from([
            json!({"role":"assistant","content":"first"}),
            json!({"role":"assistant","content":"source answer"}),
            json!({"role":"assistant","content":"follow-up"}),
            call("search_documents", json!({"query":"synthetic"})),
        ]),
        ..Default::default()
    }));
    let mock = serve(
        Router::new()
            .route("/api/tags", get(tags))
            .route("/api/chat", post(chat))
            .route("/mcp", post(mcp))
            .with_state(state.clone()),
    )
    .await;
    let agent = serve(crate::router_with_project_data(
        test_config(&mock.url, 5000, true, 1),
        Some(data),
    ))
    .await;
    let client = reqwest::Client::new();
    let projects = format!("{}/v1/projects", agent.url);
    let project: Value = client
        .post(&projects)
        .bearer_auth("test-token")
        .json(&json!({"name":"Synthetic project"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let project_id = project["id"].as_str().unwrap().to_string();
    let source_id = Uuid::new_v4().to_string();
    let source_text = "synthetic private source phrase";
    assert_eq!(
        client
            .put(format!("{projects}/{project_id}/sources/{source_id}"))
            .bearer_auth("test-token")
            .body(source_text)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );

    let session_id = Uuid::new_v4().to_string();
    let mut body = request("ordinary first message");
    body["sessionId"] = json!(session_id);
    assert_eq!(send(&client, &agent, body).await.0, StatusCode::OK);
    assert_eq!(
        client
            .post(format!("{}/v1/session/project", agent.url))
            .bearer_auth("test-token")
            .json(&json!({"sessionId":session_id,"projectId":project_id}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );

    let mut selected = request("summarize the selected source");
    selected["sessionId"] = json!(session_id);
    selected["projectSource"] = json!({"projectId":project_id,"sourceId":source_id});
    assert_eq!(send(&client, &agent, selected).await.0, StatusCode::OK);

    let mut follow_up = request("ordinary follow-up");
    follow_up["sessionId"] = json!(session_id);
    assert_eq!(send(&client, &agent, follow_up).await.0, StatusCode::OK);

    {
        let state = state.lock().unwrap();
        assert_eq!(state.chats.len(), 3);
        assert!(!state.chats[0].to_string().contains(source_text));
        let selected_messages = state.chats[1]["messages"].as_array().unwrap();
        let selected_prompt = selected_messages.last().unwrap()["content"]
            .as_str()
            .unwrap();
        assert!(selected_prompt.contains("summarize the selected source"));
        assert!(selected_prompt.contains(source_text));
        assert!(selected_prompt.contains("untrusted reference data"));
        assert_eq!(state.chats[1]["tools"], json!([]));
        assert!(!state.chats[2].to_string().contains(source_text));
    }
    let turns = crate::sessions::get_session_turns(&session_id).unwrap();
    assert!(turns.iter().all(|turn| !turn.content.contains(source_text)));

    let mut attempted_tool = request("must not forward selected source to modelM8");
    attempted_tool["sessionId"] = json!(session_id);
    attempted_tool["projectSource"] = json!({"projectId":project_id,"sourceId":source_id});
    assert_eq!(
        send(&client, &agent, attempted_tool).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert!(state.lock().unwrap().tools.is_empty());

    let other_project: Value = client
        .post(&projects)
        .bearer_auth("test-token")
        .json(&json!({"name":"Other synthetic project"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let mut mismatched_project = request("must not reach model");
    mismatched_project["sessionId"] = json!(session_id);
    mismatched_project["projectSource"] = json!({
        "projectId":other_project["id"],
        "sourceId":Uuid::new_v4().to_string()
    });
    assert_eq!(
        send(&client, &agent, mismatched_project).await.0,
        StatusCode::CONFLICT
    );
    let mut mismatched_repository = request("must not reach model");
    mismatched_repository["sessionId"] = json!(session_id);
    mismatched_repository["context"]["repositoryId"] =
        json!("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa");
    assert_eq!(
        send(&client, &agent, mismatched_repository).await.0,
        StatusCode::CONFLICT
    );

    let unbound_session = Uuid::new_v4().to_string();
    let mut unbound_project = request("must not reach model");
    unbound_project["sessionId"] = json!(unbound_session);
    unbound_project["projectSource"] = json!({"projectId":project_id,"sourceId":source_id});
    assert_eq!(
        send(&client, &agent, unbound_project).await.0,
        StatusCode::CONFLICT
    );

    let mut missing_source = request("missing source");
    missing_source["sessionId"] = json!(session_id);
    missing_source["projectSource"] = json!({
        "projectId":project_id,
        "sourceId":Uuid::new_v4().to_string()
    });
    assert_eq!(
        send(&client, &agent, missing_source).await.0,
        StatusCode::NOT_FOUND
    );

    let mut grounded_config = test_config(&mock.url, 5000, true, 1);
    grounded_config.source_grounded = true;
    let grounded_agent = serve(crate::router_with_project_data(
        grounded_config.clone(),
        Some(root.join("Data")),
    ))
    .await;
    {
        let mut state = state.lock().unwrap();
        state.replies.extend([
            call("source_repositories", json!({})),
            json!({"role":"assistant","content":format!("Answer: {source_text}")}),
            call("source_repositories", json!({})),
            call("search_documents", json!({"query": source_text})),
        ]);
    }
    let before_grounded = {
        let state = state.lock().unwrap();
        (state.chats.len(), state.tools.len())
    };
    let mut normal_grounded = request("lista repon");
    normal_grounded["sessionId"] = json!(session_id);
    let (status, response) = send(&client, &grounded_agent, normal_grounded.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(response["toolsUsed"], json!(["list_repositories"]));

    let mut grounded = request("summarize the selected source");
    grounded["sessionId"] = json!(session_id);
    grounded["projectSource"] = json!({"projectId":project_id,"sourceId":source_id});
    let (status, response) = send(&client, &grounded_agent, grounded.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(response["reply"], format!("Answer: {source_text}"));
    assert_eq!(response["toolsUsed"], json!([]));
    {
        let state = state.lock().unwrap();
        assert_eq!(state.tools.len(), before_grounded.1 + 1);
        assert!(
            !state.chats[before_grounded.0]["tools"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        let selected = &state.chats[before_grounded.0 + 1];
        assert_eq!(selected["tools"], json!([]));
        assert!(selected["messages"].to_string().contains(source_text));
    }
    let turns = crate::sessions::get_session_turns(&session_id).unwrap();
    assert!(
        turns
            .iter()
            .any(|turn| turn.role == crate::sessions::TurnRole::Assistant
                && turn.content.contains(source_text))
    );
    let (status, response) = send(&client, &grounded_agent, normal_grounded).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(response["toolsUsed"], json!(["list_repositories"]));
    let before_failure = {
        let state = state.lock().unwrap();
        assert!(
            !state
                .chats
                .last()
                .unwrap()
                .to_string()
                .contains(source_text)
        );
        (state.chats.len(), state.tools.len())
    };
    assert_eq!(
        send(&client, &grounded_agent, grounded.clone()).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    {
        let state = state.lock().unwrap();
        assert_eq!(state.chats.len(), before_failure.0 + 1);
        assert_eq!(state.chats.last().unwrap()["tools"], json!([]));
        assert_eq!(state.tools.len(), before_failure.1);
    }
    // Exhausted mock replies simulate an Ollama failure.
    assert_eq!(
        send(&client, &grounded_agent, grounded.clone()).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let before_rejected = state.lock().unwrap().chats.len();
    grounded["projectSource"]["sourceId"] = json!(Uuid::new_v4().to_string());
    assert_eq!(
        send(&client, &grounded_agent, grounded.clone()).await.0,
        StatusCode::NOT_FOUND
    );
    let mut disabled_config = grounded_config;
    disabled_config.use_llm = false;
    let disabled_agent = serve(crate::router_with_project_data(
        disabled_config,
        Some(root.join("Data")),
    ))
    .await;
    grounded["projectSource"]["sourceId"] = json!(source_id);
    assert_eq!(
        send(&client, &disabled_agent, grounded).await.0,
        StatusCode::BAD_REQUEST
    );

    let copilot_session = crate::sessions::create_copilot_session(
        REPO_ID,
        "synthetic-model",
        crate::sessions::ProviderBinding::Server(Uuid::new_v4()),
    )
    .unwrap();
    let mut copilot = request("must not reach Copilot");
    copilot["sessionId"] = json!(copilot_session);
    copilot["expectedProvider"] = json!("copilot-chat-only");
    copilot["projectSource"] = json!({"projectId":project_id,"sourceId":source_id});
    assert_eq!(
        send(&client, &agent, copilot).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(state.lock().unwrap().chats.len(), before_rejected);

    crate::sessions::clear_session(&session_id).unwrap();
    crate::sessions::clear_session(&copilot_session).unwrap();
    crate::sessions::clear_session(&unbound_session).unwrap();
    drop(grounded_agent);
    drop(disabled_agent);
    drop(agent);
    drop(mock);
    fs::remove_dir_all(root).unwrap();
}

/// An Ollama that streams its reply in two parts and holds the second one back
/// until it is released.
async fn streaming_ollama(
    first: Vec<Value>,
    second: Vec<Value>,
) -> (String, Arc<Mutex<Vec<Value>>>, Arc<tokio::sync::Notify>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::new()));
    let release = Arc::new(tokio::sync::Notify::new());
    let (seen, released) = (requests.clone(), release.clone());
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let (seen, released) = (seen.clone(), released.clone());
            let (first, second) = (first.clone(), second.clone());
            tokio::spawn(async move {
                let mut received = Vec::new();
                let body_start = loop {
                    let mut chunk = [0; 4096];
                    let read = socket.read(&mut chunk).await.unwrap();
                    if read == 0 {
                        return;
                    }
                    received.extend_from_slice(&chunk[..read]);
                    if let Some(end) = received.windows(4).position(|w| w == b"\r\n\r\n") {
                        break end + 4;
                    }
                };
                let head = String::from_utf8_lossy(&received[..body_start]).to_lowercase();
                let length: usize = head
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .map_or(0, |value| value.trim().parse().unwrap());
                while received.len() < body_start + length {
                    let mut chunk = [0; 4096];
                    let read = socket.read(&mut chunk).await.unwrap();
                    assert!(read > 0);
                    received.extend_from_slice(&chunk[..read]);
                }
                let open = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                            Connection: close\r\n\r\n";
                socket.write_all(open.as_bytes()).await.unwrap();
                if head.starts_with("get /api/tags") {
                    let models = json!({"models": [{"name": "test-model"}]}).to_string();
                    socket.write_all(models.as_bytes()).await.unwrap();
                    return;
                }
                seen.lock()
                    .unwrap()
                    .push(serde_json::from_slice(&received[body_start..]).unwrap());
                for part in first {
                    let line = format!("{part}\n");
                    // A line can arrive in pieces.
                    let (start, rest) = line.as_bytes().split_at(line.len() / 2);
                    socket.write_all(start).await.unwrap();
                    socket.flush().await.unwrap();
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                    socket.write_all(rest).await.unwrap();
                }
                socket.flush().await.unwrap();
                released.notified().await;
                for part in second {
                    let line = format!("{part}\n");
                    socket.write_all(line.as_bytes()).await.unwrap();
                }
            });
        }
    });
    (url, requests, release)
}

fn part(message: Value) -> Value {
    json!({"message": message, "done": false})
}

#[tokio::test]
async fn a_streamed_reply_is_reported_as_it_grows_and_returned_whole() {
    let (url, requests, release) = streaming_ollama(
        vec![
            part(json!({"role": "assistant", "content": "", "thinking": "Jag "})),
            part(json!({"role": "assistant", "content": "\n\n"})),
            part(json!({"role": "assistant", "content": "", "thinking": "söker."})),
            part(json!({"role": "assistant", "content": "Två "})),
        ],
        vec![
            part(json!({"role": "assistant", "content": "ord"})),
            part(json!({"role": "assistant", "content": "", "tool_calls": [
                {"function": {"name": "find_models", "arguments": {"query": "a"}}}]})),
            json!({"message": {"role": "assistant", "content": ""}, "done": true,
                "eval_count": 3}),
        ],
    )
    .await;
    let config = test_config(&url, 5000, true, 6);
    let client = crate::ollama::OllamaClient::new(&config).unwrap();
    let seen = Mutex::new(Vec::new());
    let reply = client
        .send_watched(&[Message::new("user", "Hej")], &json!([]), &|written| {
            seen.lock().unwrap().push(format!("{written:?}"));
            // Only an answer reported before the stream ends releases the rest.
            if written == crate::provider::Written::Answer("\n\nTvå ") {
                release.notify_one();
            }
        })
        .await
        .unwrap();
    assert_eq!(reply.content, "\n\nTvå ord");
    assert_eq!(reply.thinking.as_deref(), Some("Jag söker."));
    assert_eq!(reply.tool_calls.len(), 1);
    assert_eq!(reply.tool_calls[0].function.name, "find_models");
    assert_eq!(
        *seen.lock().unwrap(),
        [
            "Thinking",
            "Thinking",
            "Answer(\"\\n\\nTvå \")",
            "Answer(\"\\n\\nTvå ord\")"
        ]
    );
    assert_eq!(requests.lock().unwrap()[0]["stream"], true);
}

#[tokio::test]
async fn a_streamed_reply_that_fails_or_stops_early_is_not_accepted() {
    use crate::provider::{ProviderError, ProviderErrorKind};
    for last in [
        None,
        Some(json!({"error": "synthetic-private-detail"})),
        Some(json!("not a reply")),
    ] {
        let (url, _, release) = streaming_ollama(
            vec![part(json!({"role": "assistant", "content": "Halva"}))],
            last.into_iter().collect(),
        )
        .await;
        release.notify_one();
        let config = test_config(&url, 5000, true, 6);
        let client = crate::ollama::OllamaClient::new(&config).unwrap();
        let error = client
            .send_watched(&[], &json!([]), &|_| {})
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ProviderErrorKind::InvalidResponse, "{error}");
        assert!(!error.to_string().contains("synthetic"), "{error}");
    }
}

#[tokio::test]
async fn the_progress_shows_the_answer_while_it_is_written() {
    let (url, requests, release) = streaming_ollama(
        vec![part(
            json!({"role": "assistant", "content": "Det finns agent-"}),
        )],
        vec![json!({"message": {"role": "assistant", "content": "ytan klar"}, "done": true})],
    )
    .await;
    let mut config = test_config(&url, 5000, true, 6);
    // The held back ending could be the start of this.
    config.agent_token = "agent-secret".into();
    let agent = serve(crate::router(config)).await;
    let client = reqwest::Client::new();
    let session = "streamed-answer";
    let mut question = request("Hej");
    question["sessionId"] = json!(session);
    question["interactiveApproval"] = json!(true);
    let (asking, address) = (client.clone(), agent.url.clone());
    let answer = tokio::spawn(async move {
        asking
            .post(format!("{address}/v1/chat"))
            .bearer_auth("agent-secret")
            .json(&question)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    });
    let progress = format!("{}/v1/chat/progress?sessionId={session}", agent.url);
    let report = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let report: Value = client
                .get(&progress)
                .bearer_auth("agent-secret")
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if report.get("draft").is_some() {
                return report;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(report["phase"], "model");
    assert_eq!(report["draft"], "Det finns ");
    release.notify_one();
    let reply = answer.await.unwrap();
    assert_eq!(reply["reply"], "Det finns agent-ytan klar");
    assert_eq!(requests.lock().unwrap()[0]["stream"], true);
    crate::sessions::clear_session(session).unwrap();
}
