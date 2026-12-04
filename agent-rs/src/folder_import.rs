//! `POST /v1/projects/{id}/ims/folder-import`: the user names a folder, the agent reads
//! every document in it, stores the text as baseline sources and drafts the IMS plan.
//! The client then starts a run from the returned plan and source IDs.

use axum::{
    body::Bytes,
    extract::{Path as ApiPath, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Json, Response},
};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;
use uuid::Uuid;

use crate::{AppState, auth_ok, folder_extract as fe, projects};

/// Leaves room for the plan and the inventory within a run's 64 source references.
const MAX_BUNDLES: usize = 60;
const MAX_BUNDLE_BYTES: usize = 3 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FolderImport {
    path: String,
}

fn reply(status: StatusCode, value: serde_json::Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(value)).into_response()
}

pub async fn folder_import(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath(project_id): ApiPath<String>,
    body: Bytes,
) -> Response {
    let authorized = auth_ok(
        headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()),
        &state.config.agent_token,
    );
    if !authorized {
        return reply(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let Ok(project_id) = Uuid::parse_str(&project_id) else {
        return reply(StatusCode::BAD_REQUEST, json!({"error": "Invalid project ID"}));
    };
    let Ok(request) = serde_json::from_slice::<FolderImport>(&body) else {
        return reply(StatusCode::BAD_REQUEST, json!({"error": "Ange en mapp (path)"}));
    };
    let Some(data) = state.project_data.clone() else {
        return reply(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage unavailable"}),
        );
    };
    let outcome = tokio::task::spawn_blocking(move || import(&data, project_id, &request.path)).await;
    match outcome {
        Ok(Ok(value)) => reply(StatusCode::CREATED, value),
        Ok(Err(message)) => reply(StatusCode::BAD_REQUEST, json!({"error": message})),
        Err(_) => reply(StatusCode::INTERNAL_SERVER_ERROR, json!({"error": "Importen avbröts"})),
    }
}

fn import(
    data: &std::path::Path,
    project_id: Uuid,
    path: &str,
) -> Result<serde_json::Value, String> {
    let root = fe::resolve_folder(path)?;
    let files = fe::scan(&root)?;
    if files.iter().all(|file| file.text.trim().is_empty()) {
        return Err("Mappen innehåller inga läsbara dokument".into());
    }
    let parameters = fe::derive_parameters(&root, &files);
    let root_name = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();

    let mut stored = Vec::new();
    let mut store = |name: String, kind: &str, text: String| -> Result<Uuid, String> {
        let id = Uuid::new_v4();
        let size = text.len();
        let sha256 = projects::store_generated_source(data, project_id, id, text)
            .map_err(str::to_owned)?;
        stored.push(json!({"sourceId": id.to_string(), "name": name, "kind": kind, "sha256": sha256, "size": size}));
        Ok(id)
    };
    let plan_id = store(
        "Plan (genererad av JAIne).md".into(),
        "plan",
        fe::plan_markdown(&parameters, &files),
    )?;
    let mut source_ids = vec![store(
        "Inventering.md".into(),
        "source",
        fe::inventory_markdown(&root_name, &files),
    )?];
    let bundles = fe::bundle(&files, MAX_BUNDLES, MAX_BUNDLE_BYTES);
    let mut source_of = std::collections::BTreeMap::new();
    for bundle in bundles {
        let id = store(format!("{}.md", bundle.name), "source", bundle.text)?;
        for file in bundle.files {
            source_of.insert(file, id.to_string());
        }
        source_ids.push(id);
    }
    let g1_draft = fe::g1_draft(&parameters, &files, &source_of);
    let unread: Vec<_> = files
        .iter()
        .filter(|file| file.text.trim().is_empty())
        .map(|file| json!({"file": file.rel, "reason": fe::status_text(&file.status)}))
        .collect();
    Ok(json!({
        "planSourceId": plan_id.to_string(),
        "sourceIds": source_ids.iter().map(Uuid::to_string).collect::<Vec<_>>(),
        "sources": stored,
        "parameters": parameters,
        "unread": unread,
        "g1Draft": g1_draft,
    }))
}
