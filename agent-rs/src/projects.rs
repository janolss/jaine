use axum::{
    body::Bytes,
    extract::{Path as ApiPath, Query, State, rejection::QueryRejection},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Json, Response},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use uuid::Uuid;

use crate::{AppState, auth_ok};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Definition {
    name: String,
    #[serde(default)]
    description: String,
}

impl Definition {
    fn valid(&self) -> bool {
        !self.name.trim().is_empty() && self.name.len() <= 256 && self.description.len() <= 8192
    }
}

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Project {
    version: u8,
    id: String,
    definition: Definition,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StoredProject {
    version: u8,
    id: String,
    definition: Definition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    idempotency_key: Option<String>,
}

impl StoredProject {
    fn valid(&self, id: Uuid) -> bool {
        self.version == 1
            && self.id == id.to_string()
            && self.definition.valid()
            && self.idempotency_key.as_deref().is_none_or(valid_key)
    }

    fn project(self) -> Project {
        Project {
            version: self.version,
            id: self.id,
            definition: self.definition,
        }
    }
}

fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 128
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
}

#[derive(Debug)]
enum CreateError {
    Storage,
    Conflict,
}

#[derive(Debug)]
enum GetError {
    Storage,
    Corrupt,
}

pub(crate) enum ProjectLookup {
    Found,
    NotFound,
    Corrupt,
    Unavailable,
}

pub(crate) fn lookup(data: &std::path::Path, id: Uuid) -> ProjectLookup {
    match disk::get(data, id) {
        Ok(Some(_)) => ProjectLookup::Found,
        Ok(None) => ProjectLookup::NotFound,
        Err(GetError::Corrupt) => ProjectLookup::Corrupt,
        Err(GetError::Storage) => ProjectLookup::Unavailable,
    }
}

/// Whether this platform can make project creation idempotent (it needs the private
/// project storage, which every supported OS has).
pub(crate) fn idempotency_supported() -> bool {
    true
}

const MAX_ARTIFACT_TEXT: usize = 512 * 1024;
pub(crate) const MAX_ARTIFACT_BODY_BYTES: usize = MAX_ARTIFACT_TEXT * 6 + 1024;
const MAX_ARTIFACT_RECORD: usize = MAX_ARTIFACT_TEXT * 6 + 4096;
const MAX_WORKSPACE_BYTES: u64 = 256 * 1024 * 1024;
pub(crate) const MAX_SOURCE_BYTES: usize = 4 * 1024 * 1024;
const MAX_SOURCE_RECORD: usize = MAX_SOURCE_BYTES * 6 + 1024;
const MAX_SOURCE_PAGE: usize = 100;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SourcePageQuery {
    after: Option<String>,
    limit: Option<usize>,
}

#[derive(Serialize)]
struct SourcePage {
    sources: Vec<String>,
    next_cursor: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Source {
    version: u8,
    project_id: String,
    source_id: String,
    sha256: String,
    text: String,
}

pub(crate) fn source_digest(text: &str) -> String {
    use std::fmt::Write as _;
    let mut digest = String::with_capacity(64);
    for byte in Sha256::digest(text.as_bytes()) {
        write!(&mut digest, "{byte:02x}").expect("writing to a string cannot fail");
    }
    digest
}

pub(crate) enum SourceDigestError {
    ProjectNotFound,
    Corrupt,
    Storage,
}

pub(crate) fn source_digest_for_run(
    data: &std::path::Path,
    project_id: Uuid,
    source_id: Uuid,
) -> Result<Option<String>, SourceDigestError> {
    match disk::source_get(data, project_id, source_id) {
        Ok(Some(source)) => Ok(Some(source.sha256)),
        Ok(None) => Ok(None),
        Err(ArtifactError::ProjectNotFound) => Err(SourceDigestError::ProjectNotFound),
        Err(ArtifactError::Corrupt) => Err(SourceDigestError::Corrupt),
        Err(ArtifactError::Storage | ArtifactError::Conflict | ArtifactError::Quota) => {
            Err(SourceDigestError::Storage)
        }
    }
}

pub(crate) fn artifact_revision_exists(
    data: &std::path::Path,
    project_id: Uuid,
    name: &str,
    revision: &str,
) -> Result<bool, String> {
    if !valid_artifact_name(name) || canonical_uuid(revision).is_none() {
        return Ok(false);
    }
    match disk::artifact_revision(data, project_id, name, revision) {
        Ok(Some(_)) => Ok(true),
        Ok(None) | Err(ArtifactError::ProjectNotFound) => Ok(false),
        Err(_) => Err("Artifact storage unavailable".into()),
    }
}

pub(crate) fn artifact_revision_text(
    data: &std::path::Path,
    project_id: Uuid,
    name: &str,
    revision: &str,
) -> Result<Option<String>, String> {
    if !valid_artifact_name(name) || canonical_uuid(revision).is_none() {
        return Ok(None);
    }
    match disk::artifact_revision(data, project_id, name, revision) {
        Ok(Some(artifact)) => Ok(Some(artifact.text)),
        Ok(None) | Err(ArtifactError::ProjectNotFound) => Ok(None),
        Err(_) => Err("Artifact storage unavailable".into()),
    }
}

/// The most tool results one run keeps. A run that builds a whole management system makes a few
/// thousand calls (every write, read-back and check is evidence), so the bound is generous but still a bound.
pub(crate) const MAX_RUN_TOOL_EVENTS: usize = 5000;

pub(crate) async fn store_run_tool_event(
    data: std::path::PathBuf,
    project_id: Uuid,
    run_id: Uuid,
    event_id: Uuid,
    text: String,
) -> Result<(), String> {
    if text.len() > MAX_ARTIFACT_TEXT {
        return Err("Model tool event exceeds the artifact size limit".into());
    }
    match tokio::task::spawn_blocking(move || {
        disk::tool_event_put(&data, project_id, run_id, event_id, &text)
    })
    .await
    {
        Ok(Ok(())) => Ok(()),
        Ok(Err(_)) | Err(_) => Err("Model tool event storage failed".into()),
    }
}

pub(crate) fn list_run_tool_event_texts(
    data: &std::path::Path,
    project_id: Uuid,
    run_id: Uuid,
) -> Result<Vec<(bool, String)>, String> {
    const MAX_EVENTS: usize = MAX_RUN_TOOL_EVENTS;
    let run_prefix = run_id.simple().to_string();
    let prefix = format!("IMS-TOOL-{}-", &run_prefix[..16]);
    let artifacts =
        disk::artifact_list(data, project_id).map_err(|_| "Artifact storage unavailable")?;
    let mut names = artifacts
        .into_iter()
        .filter(|artifact| artifact.name.starts_with(&prefix))
        .map(|artifact| artifact.name)
        .collect::<Vec<_>>();
    names.sort();
    if names.len() > MAX_EVENTS {
        return Err("Model tool event limit exceeded".into());
    }
    let legacy = names
        .into_iter()
        .map(|name| {
            disk::artifact_get(data, project_id, &name)
                .map_err(|_| "Artifact storage unavailable")?
                .map(|artifact| (false, artifact.text))
                .ok_or("Model tool event artifact is missing")
        })
        .collect::<Result<Vec<_>, _>>()?;
    let current = disk::tool_event_list(data, project_id, run_id)
        .map_err(|_| "Model tool event storage unavailable")?;
    Ok(legacy
        .into_iter()
        .chain(current.into_iter().map(|text| (true, text)))
        .collect())
}

pub(crate) fn ensure_tool_write_event_capacity(
    data: &std::path::Path,
    project_id: Uuid,
    run_id: Uuid,
) -> Result<(), String> {
    let events = disk::tool_event_list(data, project_id, run_id)
        .map_err(|_| "Model tool event storage unavailable")?;
    if events.len() > MAX_RUN_TOOL_EVENTS - 2 {
        return Err("Not enough space for both model write events".into());
    }
    Ok(())
}

fn source_result(result: Result<Option<Source>, ArtifactError>) -> Response {
    match result {
        Ok(Some(source)) => response(StatusCode::OK, json!(source)),
        Ok(None) => response(StatusCode::NOT_FOUND, json!({"error": "Source not found"})),
        Err(ArtifactError::ProjectNotFound) => {
            response(StatusCode::NOT_FOUND, json!({"error": "Project not found"}))
        }
        Err(ArtifactError::Conflict) => response(
            StatusCode::CONFLICT,
            json!({"error": "Source ID already contains different content"}),
        ),
        Err(ArtifactError::Quota) => response(
            StatusCode::INSUFFICIENT_STORAGE,
            json!({"error": "Project workspace storage quota exceeded"}),
        ),
        Err(ArtifactError::Corrupt) => response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Source or project data is corrupt"}),
        ),
        Err(ArtifactError::Storage) => response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Source storage failed; write outcome may be unknown"}),
        ),
    }
}

pub async fn list_source_page(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath(id): ApiPath<String>,
    query: Result<Query<SourcePageQuery>, QueryRejection>,
) -> Response {
    if !authorized(&headers, &state) {
        return response(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let Some(id) = canonical_uuid(&id) else {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid project ID"}),
        );
    };
    let Ok(Query(query)) = query else {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid source page query"}),
        );
    };
    let limit = query.limit.unwrap_or(50);
    if limit == 0
        || limit > MAX_SOURCE_PAGE
        || query
            .after
            .as_deref()
            .is_some_and(|s| canonical_uuid(s).is_none())
    {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid source page query"}),
        );
    }
    let Some(data) = state.project_data.clone() else {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage unavailable"}),
        );
    };
    match tokio::task::spawn_blocking(move || {
        disk::source_page(&data, id, query.after.as_deref(), limit)
    })
    .await
    {
        Ok(Ok(page)) => response(StatusCode::OK, json!(page)),
        Ok(Err(ArtifactError::ProjectNotFound)) => {
            response(StatusCode::NOT_FOUND, json!({"error": "Project not found"}))
        }
        Ok(Err(ArtifactError::Corrupt)) => response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Source or project data is corrupt"}),
        ),
        _ => response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Source storage failed"}),
        ),
    }
}

pub async fn get_source(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath((id, source_id)): ApiPath<(String, String)>,
) -> Response {
    if !authorized(&headers, &state) {
        return response(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let (Some(id), Some(source_id)) = (canonical_uuid(&id), canonical_uuid(&source_id)) else {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid project or source ID"}),
        );
    };
    let Some(data) = state.project_data.clone() else {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage unavailable"}),
        );
    };
    source_result(
        tokio::task::spawn_blocking(move || disk::source_get(&data, id, source_id))
            .await
            .unwrap_or(Err(ArtifactError::Storage)),
    )
}

pub(crate) async fn read_chat_source(
    data: std::path::PathBuf,
    project_id: Uuid,
    source_id: Uuid,
) -> Result<Option<String>, String> {
    match tokio::task::spawn_blocking(move || disk::source_get(&data, project_id, source_id)).await
    {
        Ok(Ok(Some(source))) => Ok(Some(source.text)),
        Ok(Ok(None)) | Ok(Err(ArtifactError::ProjectNotFound)) => Ok(None),
        Ok(Err(_)) | Err(_) => Err("Local project source storage unavailable".into()),
    }
}

pub async fn put_source(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath((id, source_id)): ApiPath<(String, String)>,
    body: Bytes,
) -> Response {
    if !authorized(&headers, &state) {
        return response(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let (Some(id), Some(source_id)) = (canonical_uuid(&id), canonical_uuid(&source_id)) else {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid project or source ID"}),
        );
    };
    let text = match std::str::from_utf8(&body) {
        Ok(text) if text.len() <= MAX_SOURCE_BYTES => text.to_owned(),
        _ => {
            return response(
                StatusCode::BAD_REQUEST,
                json!({"error": "Source must be UTF-8"}),
            );
        }
    };
    let Some(data) = state.project_data.clone() else {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage unavailable"}),
        );
    };
    source_result(
        tokio::task::spawn_blocking(move || disk::source_put(&data, id, source_id, text))
            .await
            .unwrap_or(Err(ArtifactError::Storage)),
    )
}
const MAX_HISTORY_PAGE: usize = 100;
const MAX_ARTIFACT_PAGE: usize = 100;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Artifact {
    version: u8,
    project_id: String,
    name: String,
    revision: String,
    text: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    sha256: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ArtifactHead {
    version: u8,
    project_id: String,
    name: String,
    record_id: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RevisionRecord {
    version: u8,
    record_id: String,
    sequence: u64,
    previous: Option<String>,
    artifact: Artifact,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HistoryQuery {
    before: Option<String>,
    limit: Option<usize>,
}

#[derive(Serialize)]
struct HistoryPage {
    revisions: Vec<String>,
    next_cursor: Option<String>,
}

#[derive(Serialize)]
struct ArtifactSummary {
    name: String,
    revision: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ArtifactListQuery {
    after: Option<String>,
    limit: Option<usize>,
}

#[derive(Serialize)]
struct ArtifactListPage {
    artifacts: Vec<ArtifactSummary>,
    next_cursor: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ArtifactUpdate {
    revision: String,
    text: String,
}

#[derive(Debug)]
enum ArtifactError {
    Storage,
    Corrupt,
    ProjectNotFound,
    Conflict,
    Quota,
}

fn valid_artifact_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

fn canonical_uuid(value: &str) -> Option<Uuid> {
    Uuid::parse_str(value)
        .ok()
        .filter(|id| id.to_string() == value)
}

fn artifact_result(result: Result<Option<Artifact>, ArtifactError>) -> Response {
    match result {
        Ok(Some(mut artifact)) => {
            if artifact.sha256.is_empty() {
                artifact.sha256 = source_digest(&artifact.text);
            }
            response(StatusCode::OK, json!(artifact))
        }
        Ok(None) => response(
            StatusCode::NOT_FOUND,
            json!({"error": "Artifact not found"}),
        ),
        Err(ArtifactError::ProjectNotFound) => {
            response(StatusCode::NOT_FOUND, json!({"error": "Project not found"}))
        }
        Err(ArtifactError::Conflict) => response(
            StatusCode::CONFLICT,
            json!({"error": "Artifact revision conflict"}),
        ),
        Err(ArtifactError::Quota) => response(
            StatusCode::INSUFFICIENT_STORAGE,
            json!({"error": "Project workspace storage quota exceeded"}),
        ),
        Err(ArtifactError::Corrupt) => response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Artifact or project data is corrupt"}),
        ),
        Err(ArtifactError::Storage) => response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Artifact storage failed; write outcome may be unknown"}),
        ),
    }
}

pub async fn list_artifact_history(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath((id, name)): ApiPath<(String, String)>,
    query: Result<Query<HistoryQuery>, QueryRejection>,
) -> Response {
    if !authorized(&headers, &state) {
        return response(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let Some(id) = artifact_path(&id, &name) else {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid project ID or artifact name"}),
        );
    };
    let Ok(Query(query)) = query else {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid history query"}),
        );
    };
    let limit = query.limit.unwrap_or(50);
    if limit == 0
        || limit > MAX_HISTORY_PAGE
        || query
            .before
            .as_deref()
            .is_some_and(|v| canonical_uuid(v).is_none())
    {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid history query"}),
        );
    }
    let Some(data) = state.project_data.clone() else {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage unavailable"}),
        );
    };
    match tokio::task::spawn_blocking(move || {
        disk::artifact_history(&data, id, &name, query.before.as_deref(), limit)
    })
    .await
    {
        Ok(Ok(Some(history))) => response(StatusCode::OK, json!(history)),
        Ok(Ok(None)) => artifact_result(Ok(None)),
        Ok(Err(error)) => artifact_result(Err(error)),
        Err(_) => artifact_result(Err(ArtifactError::Storage)),
    }
}

pub async fn get_artifact_revision(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath((id, name, revision)): ApiPath<(String, String, String)>,
) -> Response {
    if !authorized(&headers, &state) {
        return response(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let Some(id) = artifact_path(&id, &name).filter(|_| canonical_uuid(&revision).is_some()) else {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid project ID, artifact name or revision"}),
        );
    };
    let Some(data) = state.project_data.clone() else {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage unavailable"}),
        );
    };
    artifact_result(
        tokio::task::spawn_blocking(move || disk::artifact_revision(&data, id, &name, &revision))
            .await
            .unwrap_or(Err(ArtifactError::Storage)),
    )
}

fn artifact_path(id: &str, name: &str) -> Option<Uuid> {
    canonical_uuid(id).filter(|_| valid_artifact_name(name))
}

pub async fn list_artifacts(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath(id): ApiPath<String>,
) -> Response {
    if !authorized(&headers, &state) {
        return response(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let Some(id) = canonical_uuid(&id) else {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid project ID"}),
        );
    };
    let Some(data) = state.project_data.clone() else {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage unavailable"}),
        );
    };
    match tokio::task::spawn_blocking(move || disk::artifact_list(&data, id)).await {
        Ok(Ok(artifacts)) => response(StatusCode::OK, json!({"artifacts": artifacts})),
        Ok(Err(ArtifactError::ProjectNotFound)) => {
            response(StatusCode::NOT_FOUND, json!({"error": "Project not found"}))
        }
        Ok(Err(ArtifactError::Corrupt)) => response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Artifact or project data is corrupt"}),
        ),
        _ => response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Artifact storage failed"}),
        ),
    }
}

pub async fn list_artifact_page(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath(id): ApiPath<String>,
    query: Result<Query<ArtifactListQuery>, QueryRejection>,
) -> Response {
    if !authorized(&headers, &state) {
        return response(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let Some(id) = canonical_uuid(&id) else {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid project ID"}),
        );
    };
    let Ok(Query(query)) = query else {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid artifact page query"}),
        );
    };
    let limit = query.limit.unwrap_or(50);
    if limit == 0
        || limit > MAX_ARTIFACT_PAGE
        || query
            .after
            .as_deref()
            .is_some_and(|s| !valid_artifact_name(s))
    {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid artifact page query"}),
        );
    }
    let Some(data) = state.project_data.clone() else {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage unavailable"}),
        );
    };
    match tokio::task::spawn_blocking(move || {
        disk::artifact_page(&data, id, query.after.as_deref(), limit)
    })
    .await
    {
        Ok(Ok(page)) => response(StatusCode::OK, json!(page)),
        Ok(Err(ArtifactError::ProjectNotFound)) => {
            response(StatusCode::NOT_FOUND, json!({"error": "Project not found"}))
        }
        Ok(Err(ArtifactError::Corrupt)) => response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Artifact or project data is corrupt"}),
        ),
        _ => response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Artifact storage failed"}),
        ),
    }
}

pub async fn get_artifact(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath((id, name)): ApiPath<(String, String)>,
) -> Response {
    if !authorized(&headers, &state) {
        return response(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let Some(id) = artifact_path(&id, &name) else {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid project ID or artifact name"}),
        );
    };
    let Some(data) = state.project_data.clone() else {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage unavailable"}),
        );
    };
    artifact_result(
        tokio::task::spawn_blocking(move || disk::artifact_get(&data, id, &name))
            .await
            .unwrap_or(Err(ArtifactError::Storage)),
    )
}

pub async fn put_artifact(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath((id, name)): ApiPath<(String, String)>,
    body: Bytes,
) -> Response {
    if !authorized(&headers, &state) {
        return response(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let Some(id) = artifact_path(&id, &name) else {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid project ID or artifact name"}),
        );
    };
    if name.starts_with("IMS-TOOL-") {
        return response(
            StatusCode::FORBIDDEN,
            json!({"error": "Model tool event artifacts are server-managed"}),
        );
    }
    let update: ArtifactUpdate = match serde_json::from_slice::<ArtifactUpdate>(&body) {
        Ok(update)
            if update.text.len() <= MAX_ARTIFACT_TEXT
                && (update.revision == "new" || canonical_uuid(&update.revision).is_some()) =>
        {
            update
        }
        _ => {
            return response(
                StatusCode::BAD_REQUEST,
                json!({"error": "Invalid artifact update"}),
            );
        }
    };
    let Some(data) = state.project_data.clone() else {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage unavailable"}),
        );
    };
    artifact_result(
        tokio::task::spawn_blocking(move || disk::artifact_put(&data, id, &name, update))
            .await
            .unwrap_or(Err(ArtifactError::Storage)),
    )
}

/// Stores a source the agent produced itself (e.g. extracted folder text) and returns its
/// SHA-256. Same idempotence rules as `put_source`.
pub(crate) fn store_generated_source(
    data: &std::path::Path,
    project_id: Uuid,
    source_id: Uuid,
    text: String,
) -> Result<String, &'static str> {
    if text.len() > MAX_SOURCE_BYTES {
        return Err("Källan är för stor");
    }
    match disk::source_put(data, project_id, source_id, text) {
        Ok(Some(source)) => Ok(source.sha256),
        Ok(None) | Err(ArtifactError::ProjectNotFound) => Err("Projektet finns inte"),
        Err(ArtifactError::Quota) => Err("Projektets lagringsutrymme är fullt"),
        Err(ArtifactError::Conflict) => Err("Källan finns redan med annat innehåll"),
        Err(_) => Err("Lagringen misslyckades"),
    }
}

/// Reads the current text of a project artifact for server-side jobs.
pub(crate) async fn read_artifact_text(
    data: std::path::PathBuf,
    project_id: Uuid,
    name: String,
) -> Result<Option<String>, String> {
    if !valid_artifact_name(&name) {
        return Err("Ogiltigt artefaktnamn".into());
    }
    match tokio::task::spawn_blocking(move || disk::artifact_get(&data, project_id, &name)).await {
        Ok(Ok(artifact)) => Ok(artifact.map(|artifact| artifact.text)),
        Ok(Err(ArtifactError::ProjectNotFound)) => Ok(None),
        _ => Err("Projektlagringen är inte tillgänglig".into()),
    }
}

/// Writes a new revision of a project artifact for server-side jobs.
pub(crate) async fn write_artifact_text(
    data: std::path::PathBuf,
    project_id: Uuid,
    name: String,
    text: String,
) -> Result<(), String> {
    if !valid_artifact_name(&name) || name.starts_with("IMS-TOOL-") || text.len() > MAX_ARTIFACT_TEXT {
        return Err("Ogiltig artefakt".into());
    }
    tokio::task::spawn_blocking(move || {
        for _ in 0..2 {
            let revision = match disk::artifact_get(&data, project_id, &name) {
                Ok(Some(current)) => current.revision,
                Ok(None) => "new".to_owned(),
                Err(_) => return Err("Projektlagringen är inte tillgänglig".to_owned()),
            };
            match disk::artifact_put(&data, project_id, &name, ArtifactUpdate { revision, text: text.clone() }) {
                Ok(_) => return Ok(()),
                Err(ArtifactError::Conflict) => continue,
                Err(_) => return Err("Artefakten kunde inte sparas".to_owned()),
            }
        }
        Err("Artefakten ändrades samtidigt".to_owned())
    })
    .await
    .unwrap_or(Err("Sparandet avbröts".to_owned()))
}

fn response(status: StatusCode, value: serde_json::Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(value)).into_response()
}

fn authorized(headers: &HeaderMap, state: &AppState) -> bool {
    auth_ok(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
        &state.config.agent_token,
    )
}

pub async fn create(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !authorized(&headers, &state) {
        return response(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let mut keys = headers.get_all("idempotency-key").iter();
    let key = match (keys.next(), keys.next()) {
        (None, _) => None,
        (Some(value), None) => match value.to_str() {
            Ok(value) if valid_key(value) => Some(value.to_owned()),
            _ => {
                return response(
                    StatusCode::BAD_REQUEST,
                    json!({"error": "Invalid idempotency key"}),
                );
            }
        },
        _ => {
            return response(
                StatusCode::BAD_REQUEST,
                json!({"error": "Invalid idempotency key"}),
            );
        }
    };
    let definition: Definition = match serde_json::from_slice(&body) {
        Ok(d) if Definition::valid(&d) => d,
        _ => {
            return response(
                StatusCode::BAD_REQUEST,
                json!({"error": "Invalid project definition"}),
            );
        }
    };
    let Some(data) = state.project_data.clone() else {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage unavailable"}),
        );
    };
    match tokio::task::spawn_blocking(move || disk::create(&data, definition, key)).await {
        Ok(Ok(project)) => response(StatusCode::CREATED, json!(project)),
        Ok(Err(CreateError::Conflict)) => response(
            StatusCode::CONFLICT,
            json!({"error": "Idempotency key already used for a different project definition"}),
        ),
        _ => response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage failed; creation outcome may be unknown"}),
        ),
    }
}

/// `DELETE /v1/projects/{id}`: removes a project with its sources, artifacts, runs and history.
pub async fn delete(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath(id): ApiPath<String>,
) -> Response {
    if !authorized(&headers, &state) {
        return response(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let id = match Uuid::parse_str(&id) {
        Ok(parsed) if parsed.to_string() == id => parsed,
        _ => return response(StatusCode::BAD_REQUEST, json!({"error": "Invalid project ID"})),
    };
    let Some(data) = state.project_data.clone() else {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage unavailable"}),
        );
    };
    if crate::analysis_job::project_has_active_job(id) {
        return response(
            StatusCode::CONFLICT,
            json!({"error": "Analysen pågår. Stoppa den innan projektet tas bort."}),
        );
    }
    // Serialises with workflow writes so no run is mid-update while the files disappear.
    let Ok(_lock) = crate::ims_workflow::lock_workflow_operation(data.clone(), &id.to_string()).await
    else {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage unavailable"}),
        );
    };
    match tokio::task::spawn_blocking(move || disk::delete(&data, id)).await {
        Ok(Ok(true)) => response(StatusCode::OK, json!({"deleted": true})),
        Ok(Ok(false)) => response(StatusCode::NOT_FOUND, json!({"error": "Project not found"})),
        Ok(Err(GetError::Corrupt)) => response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project data is corrupt"}),
        ),
        _ => response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage unavailable"}),
        ),
    }
}

pub async fn get(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath(id): ApiPath<String>,
) -> Response {
    if !authorized(&headers, &state) {
        return response(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let id = match Uuid::parse_str(&id) {
        Ok(parsed) if parsed.to_string() == id => parsed,
        _ => {
            return response(
                StatusCode::BAD_REQUEST,
                json!({"error": "Invalid project ID"}),
            );
        }
    };
    let Some(data) = state.project_data.clone() else {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage unavailable"}),
        );
    };
    match tokio::task::spawn_blocking(move || disk::get(&data, id)).await {
        Ok(Ok(Some(project))) => response(StatusCode::OK, json!(project)),
        Ok(Ok(None)) => response(StatusCode::NOT_FOUND, json!({"error": "Project not found"})),
        Ok(Err(GetError::Corrupt)) => response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project data is corrupt"}),
        ),
        _ => response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage failed"}),
        ),
    }
}

pub async fn list(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if !authorized(&headers, &state) {
        return response(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let Some(data) = state.project_data.clone() else {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage unavailable"}),
        );
    };
    match tokio::task::spawn_blocking(move || disk::list(&data)).await {
        Ok(Ok(projects)) => response(StatusCode::OK, json!({"projects": projects})),
        Ok(Err(GetError::Corrupt)) => response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project data is corrupt"}),
        ),
        _ => response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage failed"}),
        ),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ProjectPageQuery {
    after: Option<String>,
    limit: Option<usize>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProjectPage {
    projects: Vec<Project>,
    next_cursor: Option<String>,
}

pub async fn list_page(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    query: Result<Query<ProjectPageQuery>, QueryRejection>,
) -> Response {
    if !authorized(&headers, &state) {
        return response(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let Ok(Query(query)) = query else {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid project page query"}),
        );
    };
    let limit = query.limit.unwrap_or(50);
    if limit == 0
        || limit > 100
        || query
            .after
            .as_deref()
            .is_some_and(|id| canonical_uuid(id).is_none())
    {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid project page query"}),
        );
    }
    let Some(data) = state.project_data.clone() else {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage unavailable"}),
        );
    };
    match tokio::task::spawn_blocking(move || disk::list_page(&data, query.after.as_deref(), limit))
        .await
    {
        Ok(Ok(page)) => response(StatusCode::OK, json!(page)),
        Ok(Err(GetError::Corrupt)) => response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project data is corrupt"}),
        ),
        _ => response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage failed"}),
        ),
    }
}

mod disk {
    use super::*;
    use crate::platform::private_fs::{
        FileLock, LockMode, create_new_private, create_parents, existing_private_dir,
        file_identity, is_private_file, link_count, lock_exclusive, open_private, private_dir,
        rename_replace, sync_dir,
    };
    use std::fs::{self, File};
    use std::io::{Read, Write};
    use std::path::{Path, PathBuf};

    const MAX_FILE: u64 = 64 * 1024;

    struct Store {
        dir: PathBuf,
        _lock: FileLock,
    }

    /// Opens a project file for recovery. A link count of 1 or 2 is expected because publication
    /// hard-links the temporary file; a file with one link must be private. The caller checks
    /// the privacy of a two-link file after the extra link is gone.
    fn recovery_file(path: &Path) -> Result<(File, u64), ()> {
        if !fs::symlink_metadata(path).map_err(|_| ())?.is_file() {
            return Err(());
        }
        let file = File::open(path).map_err(|_| ())?;
        let links = link_count(&file).map_err(|_| ())?;
        if !(1..=2).contains(&links) || (links == 1 && !is_private_file(&file)) {
            return Err(());
        }
        Ok((file, links))
    }

    fn recover(dir: &Path) -> Result<(), ()> {
        for entry in fs::read_dir(dir).map_err(|_| ())? {
            let entry = entry.map_err(|_| ())?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let Some(raw_id) = name.strip_prefix('.').and_then(|s| s.strip_suffix(".new")) else {
                continue;
            };
            if !Uuid::parse_str(raw_id).is_ok_and(|id| id.to_string() == raw_id) {
                continue;
            }
            let (mut file, links) = recovery_file(&entry.path())?;
            let mut published = None;
            if links == 2 {
                let mut bytes = Vec::new();
                Read::by_ref(&mut file)
                    .take(MAX_FILE + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|_| ())?;
                if bytes.len() as u64 > MAX_FILE {
                    return Err(());
                }
                let project: StoredProject = serde_json::from_slice(&bytes).map_err(|_| ())?;
                let id = Uuid::parse_str(&project.id).map_err(|_| ())?;
                if id.to_string() != project.id || !project.valid(id) {
                    return Err(());
                }
                let target_path = dir.join(format!("{id}.json"));
                let (target, target_links) = recovery_file(&target_path)?;
                if target_links != 2
                    || file_identity(&target).map_err(|_| ())?
                        != file_identity(&file).map_err(|_| ())?
                {
                    return Err(());
                }
                published = Some(target_path);
            }
            drop(file);
            fs::remove_file(entry.path()).map_err(|_| ())?;
            if let Some(target) = published {
                // Now that the file has one link again the full privacy check applies.
                open_private(&target, false).map_err(|_| ())?;
            }
            sync_dir(dir).map_err(|_| ())?;
        }
        sync_dir(dir).map_err(|_| ())
    }

    #[cfg(test)]
    #[allow(clippy::items_after_test_module)]
    mod tests {
        use super::*;
        use std::{fs, path::PathBuf, process::Command};

        /// Creates something that links out of the private directory: a symbolic link on
        /// Unix, a directory junction on Windows (`mklink /J`; unrun, see the report).
        fn link_outside(root: &Path, outside: &Path, link: &Path) {
            #[cfg(unix)]
            {
                let _ = root;
                std::os::unix::fs::symlink(outside, link).unwrap();
            }
            #[cfg(windows)]
            {
                let _ = outside;
                let dir = root.join("outside-dir");
                fs::create_dir_all(&dir).unwrap();
                let status = Command::new("cmd")
                    .args(["/C", "mklink", "/J"])
                    .arg(link)
                    .arg(&dir)
                    .status()
                    .unwrap();
                assert!(status.success());
            }
        }

        fn remove_link(link: &Path) {
            #[cfg(unix)]
            fs::remove_file(link).unwrap();
            #[cfg(windows)]
            fs::remove_dir(link).unwrap();
        }

        /// Gives other users read access (mode 0o644 on Unix; `icacls` on Windows, unrun).
        fn widen_access(path: &Path) {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(path, fs::Permissions::from_mode(0o644)).unwrap();
            }
            #[cfg(windows)]
            {
                let status = Command::new("icacls")
                    .arg(path)
                    .args(["/grant", "*S-1-1-0:(R)"])
                    .status()
                    .unwrap();
                assert!(status.success());
            }
        }

        /// Something that exists and is not a regular file (a symbolic link or junction here).
        fn is_link(path: &Path) -> bool {
            fs::symlink_metadata(path).is_ok_and(|m| !m.is_file())
        }

        fn links(path: &Path) -> u64 {
            link_count(&File::open(path).unwrap()).unwrap()
        }

        fn identity(path: &Path) -> (u64, u64) {
            file_identity(&File::open(path).unwrap()).unwrap()
        }

        #[test]
        fn child() {
            let Some(data) = std::env::var_os("JAINE_PROJECT_TEST_DATA") else {
                return;
            };
            let data = PathBuf::from(data);
            match std::env::var("JAINE_PROJECT_TEST_MODE").unwrap().as_str() {
                "write-source" => {
                    let id =
                        Uuid::parse_str(&std::env::var("JAINE_PROJECT_TEST_ID").unwrap()).unwrap();
                    let source_id =
                        Uuid::parse_str(&std::env::var("JAINE_SOURCE_TEST_ID").unwrap()).unwrap();
                    disk::source_put(&data, id, source_id, "synthetic source".repeat(500)).unwrap();
                }
                "write-source-fail" => {
                    let id =
                        Uuid::parse_str(&std::env::var("JAINE_PROJECT_TEST_ID").unwrap()).unwrap();
                    let source_id =
                        Uuid::parse_str(&std::env::var("JAINE_SOURCE_TEST_ID").unwrap()).unwrap();
                    assert!(matches!(
                        disk::source_put(&data, id, source_id, "synthetic source".repeat(500)),
                        Err(ArtifactError::Storage)
                    ));
                }
                "race-source" => {
                    let id =
                        Uuid::parse_str(&std::env::var("JAINE_PROJECT_TEST_ID").unwrap()).unwrap();
                    let source_id =
                        Uuid::parse_str(&std::env::var("JAINE_SOURCE_TEST_ID").unwrap()).unwrap();
                    let text = std::env::var("JAINE_SOURCE_TEST_TEXT").unwrap();
                    match disk::source_put(&data, id, source_id, text) {
                        Ok(Some(_)) => println!("SOURCE_WIN"),
                        Err(ArtifactError::Conflict) => println!("SOURCE_CONFLICT"),
                        other => panic!("unexpected source result: {other:?}"),
                    }
                }
                "write" => {
                    let project = disk::create(
                        &data,
                        Definition {
                            name: "Synthetic".into(),
                            description: "restart".into(),
                        },
                        None,
                    )
                    .unwrap();
                    println!("PROJECT_ID={}", project.id);
                }

                "write-keyed" => {
                    let project = disk::create(
                        &data,
                        Definition {
                            name: "Synthetic".into(),
                            description: "restart".into(),
                        },
                        Some("synthetic-key".into()),
                    )
                    .unwrap();
                    println!("PROJECT_ID={}", project.id);
                }
                "read" => {
                    let id =
                        Uuid::parse_str(&std::env::var("JAINE_PROJECT_TEST_ID").unwrap()).unwrap();
                    let project = disk::get(&data, id).unwrap().unwrap();
                    assert_eq!(project.definition.name, "Synthetic");
                    assert_eq!(project.definition.description, "restart");
                }
                "write-artifact" => {
                    let id =
                        Uuid::parse_str(&std::env::var("JAINE_PROJECT_TEST_ID").unwrap()).unwrap();
                    disk::artifact_put(
                        &data,
                        id,
                        "state",
                        ArtifactUpdate {
                            revision: std::env::var("JAINE_ARTIFACT_TEST_REVISION").unwrap(),
                            text: "after".into(),
                        },
                    )
                    .unwrap();
                }
                "write-artifact-fail" => {
                    let id =
                        Uuid::parse_str(&std::env::var("JAINE_PROJECT_TEST_ID").unwrap()).unwrap();
                    assert!(matches!(
                        disk::artifact_put(
                            &data,
                            id,
                            "state",
                            ArtifactUpdate {
                                revision: std::env::var("JAINE_ARTIFACT_TEST_REVISION").unwrap(),
                                text: "after".into(),
                            }
                        ),
                        Err(ArtifactError::Storage)
                    ));
                }
                _ => panic!("unknown mode"),
            }
        }

        #[test]
        fn source_recovers_at_publication_stages() {
            for stage in [
                "after_create",
                "after_write",
                "before_rename",
                "after_rename",
                "after_sync",
            ] {
                let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("target")
                    .join(format!("source-crash-{}", Uuid::new_v4()));
                fs::create_dir_all(&root).unwrap();
                let data = root.join("Data");
                let project = disk::create(
                    &data,
                    Definition {
                        name: "Synthetic".into(),
                        description: String::new(),
                    },
                    None,
                )
                .unwrap();
                let id = Uuid::parse_str(&project.id).unwrap();
                let source_id = Uuid::new_v4();
                let child = Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "projects::disk::tests::child", "--nocapture"])
                    .env("JAINE_PROJECT_TEST_DATA", &data)
                    .env("JAINE_PROJECT_TEST_MODE", "write-source")
                    .env("JAINE_PROJECT_TEST_ID", id.to_string())
                    .env("JAINE_SOURCE_TEST_ID", source_id.to_string())
                    .env("JAINE_SOURCE_TEST_CRASH", stage)
                    .output()
                    .unwrap();
                assert_eq!(child.status.code(), Some(79));
                let found = disk::source_get(&data, id, source_id).unwrap();
                assert_eq!(
                    found.is_some(),
                    matches!(stage, "after_rename" | "after_sync")
                );
                let source = disk::source_put(&data, id, source_id, "synthetic source".repeat(500))
                    .unwrap()
                    .unwrap();
                assert_eq!(source.text, "synthetic source".repeat(500));
                assert_eq!(
                    disk::source_get(&data, id, source_id)
                        .unwrap()
                        .unwrap()
                        .sha256,
                    source.sha256
                );
                fs::remove_dir_all(root).unwrap();
            }
        }

        #[test]
        fn source_sync_failures_are_recoverable_without_overwrite() {
            for stage in ["file", "directory"] {
                let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("target")
                    .join(format!("source-fail-{}", Uuid::new_v4()));
                fs::create_dir_all(&root).unwrap();
                let data = root.join("Data");
                let project = disk::create(
                    &data,
                    Definition {
                        name: "Synthetic".into(),
                        description: String::new(),
                    },
                    None,
                )
                .unwrap();
                let id = Uuid::parse_str(&project.id).unwrap();
                let source_id = Uuid::new_v4();
                let child = Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "projects::disk::tests::child", "--nocapture"])
                    .env("JAINE_PROJECT_TEST_DATA", &data)
                    .env("JAINE_PROJECT_TEST_MODE", "write-source-fail")
                    .env("JAINE_PROJECT_TEST_ID", id.to_string())
                    .env("JAINE_SOURCE_TEST_ID", source_id.to_string())
                    .env("JAINE_SOURCE_TEST_FAIL_SYNC", stage)
                    .output()
                    .unwrap();
                assert!(child.status.success(), "{child:?}");
                let found = disk::source_get(&data, id, source_id).unwrap();
                assert_eq!(found.is_some(), stage == "directory");
                let result = disk::source_put(&data, id, source_id, "synthetic source".repeat(500))
                    .unwrap()
                    .unwrap();
                assert_eq!(result.text, "synthetic source".repeat(500));
                assert!(matches!(
                    disk::source_put(&data, id, source_id, "other".into()),
                    Err(ArtifactError::Conflict)
                ));
                fs::remove_dir_all(root).unwrap();
            }
        }

        #[test]
        fn source_parent_sync_failures_prevent_publication_even_on_retry() {
            for stage in ["data-parent", "data", "source-root"] {
                let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("target")
                    .join(format!("source-parent-sync-{}", Uuid::new_v4()));
                fs::create_dir_all(&root).unwrap();
                let data = root.join("Data");
                let project = disk::create(
                    &data,
                    Definition {
                        name: "Synthetic".into(),
                        description: String::new(),
                    },
                    None,
                )
                .unwrap();
                let id = Uuid::parse_str(&project.id).unwrap();
                let source_id = Uuid::new_v4();
                let source_dir = data.join("workspace-sources").join(id.to_string());
                for _ in 0..2 {
                    let child = Command::new(std::env::current_exe().unwrap())
                        .args(["--exact", "projects::disk::tests::child", "--nocapture"])
                        .env("JAINE_PROJECT_TEST_DATA", &data)
                        .env("JAINE_PROJECT_TEST_MODE", "write-source-fail")
                        .env("JAINE_PROJECT_TEST_ID", id.to_string())
                        .env("JAINE_SOURCE_TEST_ID", source_id.to_string())
                        .env("JAINE_SOURCE_TEST_FAIL_SYNC", stage)
                        .output()
                        .unwrap();
                    assert!(child.status.success(), "{child:?}");
                    assert!(source_dir.is_dir());
                    assert!(!source_dir.join(format!("{source_id}.json")).exists());
                }
                assert!(disk::source_get(&data, id, source_id).unwrap().is_none());
                let saved = disk::source_put(&data, id, source_id, "synthetic source".repeat(500))
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    disk::source_get(&data, id, source_id)
                        .unwrap()
                        .unwrap()
                        .text,
                    saved.text
                );
                fs::remove_dir_all(root).unwrap();
            }
        }

        #[test]
        fn source_concurrency_across_processes() {
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join(format!("source-race-{}", Uuid::new_v4()));
            fs::create_dir_all(&root).unwrap();
            let data = root.join("Data");
            let project = disk::create(
                &data,
                Definition {
                    name: "Synthetic".into(),
                    description: String::new(),
                },
                None,
            )
            .unwrap();
            let id = Uuid::parse_str(&project.id).unwrap();
            let source_id = Uuid::new_v4();
            let mut children = Vec::new();
            for i in 0..8 {
                children.push(
                    Command::new(std::env::current_exe().unwrap())
                        .args(["--exact", "projects::disk::tests::child", "--nocapture"])
                        .env("JAINE_PROJECT_TEST_DATA", &data)
                        .env("JAINE_PROJECT_TEST_MODE", "race-source")
                        .env("JAINE_PROJECT_TEST_ID", id.to_string())
                        .env("JAINE_SOURCE_TEST_ID", source_id.to_string())
                        .env("JAINE_SOURCE_TEST_TEXT", format!("content-{i}"))
                        .stdout(std::process::Stdio::piped())
                        .spawn()
                        .unwrap(),
                );
            }
            let mut wins = 0;
            let mut conflicts = 0;
            for child in children {
                let result = child.wait_with_output().unwrap();
                assert!(result.status.success(), "{result:?}");
                let out = String::from_utf8(result.stdout).unwrap();
                wins += usize::from(out.contains("SOURCE_WIN"));
                conflicts += usize::from(out.contains("SOURCE_CONFLICT"));
            }
            assert_eq!((wins, conflicts), (1, 7));
            assert!(
                disk::source_get(&data, id, source_id)
                    .unwrap()
                    .unwrap()
                    .text
                    .starts_with("content-")
            );
            fs::remove_dir_all(root).unwrap();
        }

        fn fixture() -> (PathBuf, PathBuf, Uuid, Artifact) {
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join(format!("artifact-history-{}", Uuid::new_v4()));
            fs::create_dir_all(&root).unwrap();
            let data = root.join("Data");
            let project = disk::create(
                &data,
                Definition {
                    name: "Synthetic".into(),
                    description: String::new(),
                },
                None,
            )
            .unwrap();
            let id = Uuid::parse_str(&project.id).unwrap();
            let artifact = disk::artifact_put(
                &data,
                id,
                "state",
                ArtifactUpdate {
                    revision: "new".into(),
                    text: "before".into(),
                },
            )
            .unwrap()
            .unwrap();
            (root, data, id, artifact)
        }

        #[test]
        fn gate_evidence_must_reference_a_stored_artifact_revision() {
            let (root, data, id, artifact) = fixture();
            assert!(
                super::super::artifact_revision_exists(
                    &data,
                    id,
                    &artifact.name,
                    &artifact.revision
                )
                .unwrap()
            );
            assert!(
                !super::super::artifact_revision_exists(
                    &data,
                    id,
                    &artifact.name,
                    &Uuid::new_v4().to_string()
                )
                .unwrap()
            );
            assert!(
                !super::super::artifact_revision_exists(&data, id, "../state", &artifact.revision)
                    .unwrap()
            );
            fs::remove_dir_all(root).unwrap();
        }

        #[test]
        fn tool_events_keep_legacy_artifacts_separate_from_server_storage() {
            let (root, data, id, _) = fixture();
            let run_id = Uuid::new_v4();
            let event_id = Uuid::new_v4();
            let name = format!(
                "IMS-TOOL-{}-{}.json",
                &run_id.simple().to_string()[..16],
                event_id.simple()
            );
            disk::artifact_put(
                &data,
                id,
                &name,
                ArtifactUpdate {
                    revision: "new".into(),
                    text: "legacy".into(),
                },
            )
            .unwrap();
            disk::tool_event_put(&data, id, run_id, event_id, "server").unwrap();
            let events = super::super::list_run_tool_event_texts(&data, id, run_id).unwrap();
            assert_eq!(
                events,
                vec![(false, "legacy".into()), (true, "server".into())]
            );
            assert!(
                disk::tool_event_list(&data, id, Uuid::new_v4())
                    .unwrap()
                    .is_empty()
            );
            assert!(disk::tool_event_put(&data, id, run_id, event_id, "replacement").is_err());
            assert_eq!(
                disk::tool_event_list(&data, id, run_id).unwrap(),
                vec!["server"]
            );
            fs::remove_dir_all(root).unwrap();
        }

        #[test]
        fn workspace_quota_rejects_source_and_artifact_writes_without_publishing() {
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join(format!("workspace-quota-{}", Uuid::new_v4()));
            let data = root.join("Data");
            let project = disk::create(
                &data,
                Definition {
                    name: "Synthetic".into(),
                    description: String::new(),
                },
                None,
            )
            .unwrap();
            let id = Uuid::parse_str(&project.id).unwrap();
            let history_dir = history_dir(&data, id, "state", true).unwrap();
            let existing =
                open_private(&history_dir.join(format!("{}.json", Uuid::new_v4())), true).unwrap();
            existing.set_len(MAX_WORKSPACE_BYTES).unwrap();
            drop(existing);

            assert!(matches!(
                disk::source_put(&data, id, Uuid::new_v4(), "new source".into()),
                Err(ArtifactError::Quota)
            ));
            assert!(matches!(
                disk::artifact_put(
                    &data,
                    id,
                    "state",
                    ArtifactUpdate {
                        revision: "new".into(),
                        text: "new artifact".into(),
                    }
                ),
                Err(ArtifactError::Quota)
            ));
            assert!(
                disk::source_page(&data, id, None, 100)
                    .unwrap()
                    .sources
                    .is_empty()
            );
            assert!(disk::artifact_list(&data, id).unwrap().is_empty());
            assert_eq!(
                super::super::source_result(Err(ArtifactError::Quota)).status(),
                StatusCode::INSUFFICIENT_STORAGE
            );
            assert_eq!(
                super::super::artifact_result(Err(ArtifactError::Quota)).status(),
                StatusCode::INSUFFICIENT_STORAGE
            );
            fs::remove_dir_all(root).unwrap();
        }

        #[test]
        fn interrupted_history_migration_and_append_are_atomic() {
            for legacy in [true, false] {
                for stage in [
                    "after_record_create",
                    "after_record_write",
                    "after_record_sync",
                    "after_record_dir_sync",
                    "before_rename",
                    "after_rename",
                    "after_sync",
                ] {
                    let (root, data, id, initial) = fixture();
                    let path = artifact_file(&data.join("workspace").join(id.to_string()), "state");
                    if legacy {
                        fs::write(&path, serde_json::to_vec(&initial).unwrap()).unwrap();
                    }

                    let result = Command::new(std::env::current_exe().unwrap())
                        .args(["--exact", "projects::disk::tests::child", "--nocapture"])
                        .env("JAINE_PROJECT_TEST_DATA", &data)
                        .env("JAINE_PROJECT_TEST_MODE", "write-artifact")
                        .env("JAINE_PROJECT_TEST_ID", id.to_string())
                        .env("JAINE_ARTIFACT_TEST_REVISION", &initial.revision)
                        .env("JAINE_ARTIFACT_TEST_CRASH", stage)
                        .output()
                        .unwrap();
                    assert_eq!(
                        result.status.code(),
                        Some(79),
                        "{stage}: {}",
                        String::from_utf8_lossy(&result.stderr)
                    );
                    let recovered = disk::artifact_get(&data, id, "state").unwrap().unwrap();
                    let published = matches!(stage, "after_rename" | "after_sync");
                    assert_eq!(
                        recovered.text,
                        if published { "after" } else { "before" },
                        "{stage}"
                    );
                    let history = disk::artifact_history(&data, id, "state", None, 100)
                        .unwrap()
                        .unwrap();
                    assert_eq!(
                        history.revisions.len(),
                        if published { 2 } else { 1 },
                        "{stage}"
                    );
                    assert_eq!(history.revisions.last().unwrap(), &initial.revision);
                    assert_eq!(history.revisions[0], recovered.revision);
                    let listed = disk::artifact_list(&data, id).unwrap();
                    assert_eq!(listed[0].revision, recovered.revision);
                    // A retry after a pre-publication interruption must not use partial records.
                    if !published {
                        let next = disk::artifact_put(
                            &data,
                            id,
                            "state",
                            ArtifactUpdate {
                                revision: initial.revision.clone(),
                                text: "retry".into(),
                            },
                        )
                        .unwrap()
                        .unwrap();
                        assert_eq!(
                            disk::artifact_history(&data, id, "state", None, 100)
                                .unwrap()
                                .unwrap()
                                .revisions,
                            vec![next.revision, initial.revision.clone()]
                        );
                    }
                    fs::remove_dir_all(root).unwrap();
                }
            }
        }

        #[test]
        fn sync_failure_reports_unknown_outcome() {
            for stage in ["record", "head"] {
                let (root, data, id, initial) = fixture();
                let result = Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "projects::disk::tests::child", "--nocapture"])
                    .env("JAINE_PROJECT_TEST_DATA", &data)
                    .env("JAINE_PROJECT_TEST_MODE", "write-artifact-fail")
                    .env("JAINE_PROJECT_TEST_ID", id.to_string())
                    .env("JAINE_ARTIFACT_TEST_REVISION", &initial.revision)
                    .env("JAINE_ARTIFACT_TEST_FAIL_SYNC", stage)
                    .output()
                    .unwrap();
                assert!(result.status.success());
                let history = disk::artifact_history(&data, id, "state", None, 100)
                    .unwrap()
                    .unwrap();
                assert_eq!(history.revisions.len(), if stage == "head" { 2 } else { 1 });
                assert_eq!(history.revisions.last().unwrap(), &initial.revision);
                assert_eq!(
                    disk::artifact_get(&data, id, "state")
                        .unwrap()
                        .unwrap()
                        .text,
                    if stage == "head" { "after" } else { "before" }
                );
                fs::remove_dir_all(root).unwrap();
            }
        }

        #[test]
        fn version_one_migration_preserves_data_and_rejects_corruption() {
            let (root, data, id, mut initial) = fixture();
            initial.version = 1;
            initial.sha256.clear();
            let path = artifact_file(&data.join("workspace").join(id.to_string()), "state");
            let original = serde_json::to_vec(&initial).unwrap();
            fs::write(&path, &original).unwrap();
            let mut unknown: serde_json::Value = serde_json::from_slice(&original).unwrap();
            unknown["version"] = serde_json::json!(4);
            let invalid = serde_json::to_vec(&unknown).unwrap();
            fs::write(&path, &invalid).unwrap();
            assert!(matches!(
                disk::artifact_put(
                    &data,
                    id,
                    "state",
                    ArtifactUpdate {
                        revision: initial.revision.clone(),
                        text: "x".into(),
                    }
                ),
                Err(ArtifactError::Corrupt)
            ));
            assert_eq!(fs::read(&path).unwrap(), invalid);
            fs::write(&path, &original).unwrap();
            assert_eq!(
                disk::artifact_get(&data, id, "state")
                    .unwrap()
                    .unwrap()
                    .text,
                initial.text
            );
            assert_eq!(
                disk::artifact_history(&data, id, "state", None, 100)
                    .unwrap()
                    .unwrap()
                    .revisions,
                vec![initial.revision.clone()]
            );
            assert_eq!(fs::read(&path).unwrap(), original);
            let updated = disk::artifact_put(
                &data,
                id,
                "state",
                ArtifactUpdate {
                    revision: initial.revision.clone(),
                    text: "after".into(),
                },
            )
            .unwrap()
            .unwrap();
            let page = disk::artifact_history(&data, id, "state", None, 100)
                .unwrap()
                .unwrap();
            assert_eq!(page.revisions, vec![updated.revision, initial.revision]);
            assert!(serde_json::from_slice::<Artifact>(&fs::read(&path).unwrap()).is_err());
            let head: ArtifactHead = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            let hdir = history_dir(&data, id, "state", false).unwrap();
            let record_path = hdir.join(format!("{}.json", head.record_id));
            fs::write(&record_path, b"broken").unwrap();
            assert!(matches!(
                disk::artifact_get(&data, id, "state"),
                Err(ArtifactError::Corrupt)
            ));
            assert!(matches!(
                disk::artifact_put(
                    &data,
                    id,
                    "state",
                    ArtifactUpdate {
                        revision: "new".into(),
                        text: "x".into(),
                    }
                ),
                Err(ArtifactError::Corrupt)
            ));
            assert_eq!(fs::read(&record_path).unwrap(), b"broken");
            fs::remove_dir_all(root).unwrap();
        }

        #[test]
        fn interrupted_version_one_migration_preserves_original_revision() {
            let (root, data, id, initial) = fixture();
            let path = artifact_file(&data.join("workspace").join(id.to_string()), "state");
            let original = serde_json::to_vec(&initial).unwrap();
            fs::write(&path, &original).unwrap();
            let result = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "projects::disk::tests::child", "--nocapture"])
                .env("JAINE_PROJECT_TEST_DATA", &data)
                .env("JAINE_PROJECT_TEST_MODE", "write-artifact")
                .env("JAINE_PROJECT_TEST_ID", id.to_string())
                .env("JAINE_ARTIFACT_TEST_REVISION", &initial.revision)
                .env("JAINE_ARTIFACT_TEST_CRASH", "after_record_sync")
                .env("JAINE_ARTIFACT_TEST_CRASH_COUNT", "2")
                .output()
                .unwrap();
            assert_eq!(
                result.status.code(),
                Some(79),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            assert_eq!(fs::read(&path).unwrap(), original);
            assert_eq!(
                disk::artifact_history(&data, id, "state", None, 100)
                    .unwrap()
                    .unwrap()
                    .revisions,
                vec![initial.revision.clone()]
            );
            let updated = disk::artifact_put(
                &data,
                id,
                "state",
                ArtifactUpdate {
                    revision: initial.revision.clone(),
                    text: "retry".into(),
                },
            )
            .unwrap()
            .unwrap();
            assert_eq!(
                disk::artifact_history(&data, id, "state", None, 100)
                    .unwrap()
                    .unwrap()
                    .revisions,
                vec![updated.revision, initial.revision]
            );
            fs::remove_dir_all(root).unwrap();
        }

        #[test]
        fn unreachable_records_never_become_history_and_unsafe_files_are_not_followed() {
            let (root, data, id, first) = fixture();
            let hdir = history_dir(&data, id, "state", false).unwrap();
            let mut hidden = first.clone();
            hidden.revision = Uuid::new_v4().to_string();
            hidden.text = "unpublished".into();
            let (orphan, orphan_bytes) = prepare_record(hidden.clone(), None).unwrap();
            write_record(&hdir, &orphan, &orphan_bytes).unwrap();
            let orphan_path = hdir.join(format!("{}.json", orphan.record_id));
            let orphan_bytes = fs::read(&orphan_path).unwrap();
            assert!(
                disk::artifact_revision(&data, id, "state", &hidden.revision)
                    .unwrap()
                    .is_none()
            );
            assert!(
                disk::artifact_history(&data, id, "state", Some(&hidden.revision), 10)
                    .unwrap()
                    .is_none()
            );
            assert_eq!(fs::read(&orphan_path).unwrap(), orphan_bytes);

            let second = disk::artifact_put(
                &data,
                id,
                "state",
                ArtifactUpdate {
                    revision: first.revision.clone(),
                    text: "second".into(),
                },
            )
            .unwrap()
            .unwrap();
            let head_path = artifact_file(&data.join("workspace").join(id.to_string()), "state");
            let head: ArtifactHead = serde_json::from_slice(&fs::read(head_path).unwrap()).unwrap();
            let latest = read_record(&hdir, id, "state", &head.record_id).unwrap();
            let previous_path = hdir.join(format!("{}.json", latest.previous.unwrap()));
            let original = fs::read(&previous_path).unwrap();
            let outside = root.join("outside");
            fs::write(&outside, b"sentinel").unwrap();
            fs::remove_file(&previous_path).unwrap();
            link_outside(&root, &outside, &previous_path);
            assert!(matches!(
                disk::artifact_get(&data, id, "state"),
                Err(ArtifactError::Storage)
            ));
            assert!(matches!(
                disk::artifact_put(
                    &data,
                    id,
                    "state",
                    ArtifactUpdate {
                        revision: second.revision,
                        text: "x".into(),
                    }
                ),
                Err(ArtifactError::Storage)
            ));
            assert_eq!(fs::read(&outside).unwrap(), b"sentinel");
            assert!(is_link(&previous_path));
            remove_link(&previous_path);
            fs::write(&previous_path, original).unwrap();
            widen_access(&previous_path);
            assert!(matches!(
                disk::artifact_history(&data, id, "state", None, 10),
                Err(ArtifactError::Storage)
            ));
            assert_eq!(fs::read(&orphan_path).unwrap(), orphan_bytes);
            fs::remove_dir_all(root).unwrap();
        }
        #[test]
        fn interrupted_initial_publication_is_recoverable() {
            for stage in [
                "after_record_create",
                "after_record_sync",
                "before_rename",
                "after_rename",
            ] {
                let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("target")
                    .join(format!("artifact-create-crash-{}", Uuid::new_v4()));
                fs::create_dir_all(&root).unwrap();
                let data = root.join("Data");
                let id = Uuid::parse_str(
                    &disk::create(
                        &data,
                        Definition {
                            name: "Synthetic".into(),
                            description: String::new(),
                        },
                        None,
                    )
                    .unwrap()
                    .id,
                )
                .unwrap();
                let result = Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "projects::disk::tests::child", "--nocapture"])
                    .env("JAINE_PROJECT_TEST_DATA", &data)
                    .env("JAINE_PROJECT_TEST_MODE", "write-artifact")
                    .env("JAINE_PROJECT_TEST_ID", id.to_string())
                    .env("JAINE_ARTIFACT_TEST_REVISION", "new")
                    .env("JAINE_ARTIFACT_TEST_CRASH", stage)
                    .output()
                    .unwrap();
                assert_eq!(result.status.code(), Some(79));
                let current = disk::artifact_get(&data, id, "state").unwrap();
                assert_eq!(current.is_some(), stage == "after_rename");
                if current.is_none() {
                    let created = disk::artifact_put(
                        &data,
                        id,
                        "state",
                        ArtifactUpdate {
                            revision: "new".into(),
                            text: "retry".into(),
                        },
                    )
                    .unwrap()
                    .unwrap();
                    assert_eq!(
                        disk::artifact_history(&data, id, "state", None, 10)
                            .unwrap()
                            .unwrap()
                            .revisions,
                        vec![created.revision]
                    );
                }
                fs::remove_dir_all(root).unwrap();
            }
        }

        #[test]
        fn survives_process_restart() {
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join(format!("project-restart-{}", Uuid::new_v4()));
            fs::create_dir_all(&root).unwrap();
            let run = |mode: &str, id: &str| {
                Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "projects::disk::tests::child", "--nocapture"])
                    .env("JAINE_PROJECT_TEST_DATA", root.join("Data"))
                    .env("JAINE_PROJECT_TEST_MODE", mode)
                    .env("JAINE_PROJECT_TEST_ID", id)
                    .output()
                    .unwrap()
            };
            let written = run("write", "");
            assert!(written.status.success(), "{written:?}");
            let output = String::from_utf8(written.stdout).unwrap();
            let id = output
                .split("PROJECT_ID=")
                .nth(1)
                .unwrap()
                .split_whitespace()
                .next()
                .unwrap();
            let read = run("read", id);
            assert!(read.status.success(), "{read:?}");
            fs::remove_dir_all(root).unwrap();
        }

        #[test]
        fn interrupted_create_recovers_both_link_states_after_process_exit() {
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join(format!("project-crash-{}", Uuid::new_v4()));
            fs::create_dir_all(&root).unwrap();
            let data = root.join("Data");
            let dir = data.join("projects");
            let baseline = disk::create(
                &data,
                Definition {
                    name: "Baseline".into(),
                    description: String::new(),
                },
                None,
            )
            .unwrap();
            let child = |stage: &str| {
                Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "projects::disk::tests::child", "--nocapture"])
                    .env("JAINE_PROJECT_TEST_DATA", &data)
                    .env("JAINE_PROJECT_TEST_MODE", "write")
                    .env("JAINE_PROJECT_TEST_CRASH", stage)
                    .output()
                    .unwrap()
            };
            let files = || {
                fs::read_dir(&dir)
                    .unwrap()
                    .map(|e| e.unwrap().path())
                    .collect::<Vec<_>>()
            };
            let before = child("before_link");
            assert_eq!(before.status.code(), Some(79));
            let temp = files()
                .into_iter()
                .find(|p| p.extension().is_some_and(|x| x == "new"))
                .unwrap();
            assert_eq!(links(&temp), 1);
            let baseline_id = Uuid::parse_str(&baseline.id).unwrap();
            let listed = disk::list(&data).unwrap();
            assert_eq!(listed.len(), 1);
            assert_eq!(listed[0], baseline);
            assert!(!temp.exists());

            let after = child("after_link");
            assert_eq!(after.status.code(), Some(79));
            let entries = files();
            let temp = entries
                .iter()
                .find(|p| p.extension().is_some_and(|x| x == "new"))
                .unwrap();
            let target = entries
                .iter()
                .find(|p| {
                    p.extension().is_some_and(|x| x == "json")
                        && p.file_stem().unwrap() != baseline.id.as_str()
                })
                .unwrap();
            assert_eq!(links(temp), 2);
            assert_eq!(identity(temp), identity(target));
            let id = target.file_stem().unwrap().to_str().unwrap();
            let listed = disk::list(&data).unwrap();
            assert_eq!(listed.len(), 2);
            assert!(listed.iter().any(|project| project.id == id));
            let restarted = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "projects::disk::tests::child", "--nocapture"])
                .env("JAINE_PROJECT_TEST_DATA", &data)
                .env("JAINE_PROJECT_TEST_MODE", "read")
                .env("JAINE_PROJECT_TEST_ID", id)
                .output()
                .unwrap();
            assert!(restarted.status.success(), "{restarted:?}");
            assert!(!temp.exists());
            assert_eq!(links(target), 1);
            assert_eq!(disk::get(&data, baseline_id).unwrap().unwrap(), baseline);
            fs::remove_dir_all(root).unwrap();
        }

        #[test]
        fn keyed_create_recovers_after_each_publication_stage() {
            for stage in ["before_link", "after_link", "after_unlink", "after_sync"] {
                let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("target")
                    .join(format!("project-key-crash-{}", Uuid::new_v4()));
                fs::create_dir_all(&root).unwrap();
                let data = root.join("Data");
                let run = |crash: Option<&str>| {
                    let mut cmd = Command::new(std::env::current_exe().unwrap());
                    cmd.args(["--exact", "projects::disk::tests::child", "--nocapture"])
                        .env("JAINE_PROJECT_TEST_DATA", &data)
                        .env("JAINE_PROJECT_TEST_MODE", "write-keyed");
                    if let Some(stage) = crash {
                        cmd.env("JAINE_PROJECT_TEST_CRASH", stage);
                    }
                    cmd.output().unwrap()
                };
                assert_eq!(run(Some(stage)).status.code(), Some(79));
                let published = fs::read_dir(data.join("projects"))
                    .unwrap()
                    .map(|entry| entry.unwrap().path())
                    .find(|path| path.extension().is_some_and(|ext| ext == "json"))
                    .map(|path| path.file_stem().unwrap().to_str().unwrap().to_owned());
                assert_eq!(published.is_some(), stage != "before_link");
                let retry = run(None);
                assert!(retry.status.success(), "{retry:?}");
                let again = run(None);
                assert!(again.status.success(), "{again:?}");
                let id = |out: &[u8]| {
                    String::from_utf8_lossy(out)
                        .split("PROJECT_ID=")
                        .nth(1)
                        .unwrap()
                        .split_whitespace()
                        .next()
                        .unwrap()
                        .to_owned()
                };
                assert_eq!(id(&retry.stdout), id(&again.stdout));
                if let Some(published) = published {
                    assert_eq!(published, id(&retry.stdout));
                }
                let projects = disk::list(&data).unwrap();
                assert_eq!(projects.len(), 1);
                assert_eq!(projects[0].id, id(&retry.stdout));
                fs::remove_dir_all(root).unwrap();
            }
        }

        #[test]
        fn keyed_create_serializes_across_processes() {
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join(format!("project-key-processes-{}", Uuid::new_v4()));
            fs::create_dir_all(&root).unwrap();
            let data = root.join("Data");
            let mut children = Vec::new();
            for _ in 0..8 {
                children.push(
                    Command::new(std::env::current_exe().unwrap())
                        .args(["--exact", "projects::disk::tests::child", "--nocapture"])
                        .env("JAINE_PROJECT_TEST_DATA", &data)
                        .env("JAINE_PROJECT_TEST_MODE", "write-keyed")
                        .stdout(std::process::Stdio::piped())
                        .spawn()
                        .unwrap(),
                );
            }
            let mut ids = Vec::new();
            for child in children {
                let result = child.wait_with_output().unwrap();
                assert!(result.status.success(), "{result:?}");
                let output = String::from_utf8(result.stdout).unwrap();
                ids.push(
                    output
                        .split("PROJECT_ID=")
                        .nth(1)
                        .unwrap()
                        .split_whitespace()
                        .next()
                        .unwrap()
                        .to_owned(),
                );
            }
            assert!(ids.iter().all(|id| id == &ids[0]));
            assert_eq!(disk::list(&data).unwrap().len(), 1);
            fs::remove_dir_all(root).unwrap();
        }

        #[test]
        fn unsafe_stale_entries_are_never_removed_or_followed() {
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join(format!("project-unsafe-{}", Uuid::new_v4()));
            fs::create_dir_all(&root).unwrap();
            let data = root.join("Data");
            let project = disk::create(
                &data,
                Definition {
                    name: "Existing".into(),
                    description: String::new(),
                },
                None,
            )
            .unwrap();
            let id = Uuid::parse_str(&project.id).unwrap();
            let tmp = data
                .join("projects")
                .join(format!(".{}.new", Uuid::new_v4()));
            let outside = root.join("outside");
            fs::write(&outside, b"sentinel").unwrap();
            link_outside(&root, &outside, &tmp);
            assert!(disk::get(&data, id).is_err());
            assert!(disk::list(&data).is_err());
            assert!(is_link(&tmp));
            assert_eq!(fs::read(&outside).unwrap(), b"sentinel");
            remove_link(&tmp);

            fs::write(&tmp, b"stale").unwrap();
            widen_access(&tmp);
            assert!(disk::get(&data, id).is_err());
            assert_eq!(fs::read(&tmp).unwrap(), b"stale");
            fs::remove_file(&tmp).unwrap();

            fs::hard_link(&outside, &tmp).unwrap();
            assert!(disk::get(&data, id).is_err());
            assert!(tmp.exists());
            assert_eq!(fs::read(&outside).unwrap(), b"sentinel");
            fs::remove_file(&tmp).unwrap();
            let forged_id = Uuid::new_v4();
            let forged = Project {
                version: 1,
                id: forged_id.to_string(),
                definition: Definition {
                    name: "Forged".into(),
                    description: String::new(),
                },
            };
            fs::write(&outside, serde_json::to_vec(&forged).unwrap()).unwrap();
            fs::hard_link(&outside, &tmp).unwrap();
            let target = data.join("projects").join(format!("{forged_id}.json"));
            link_outside(&root, &outside, &target);
            assert!(disk::get(&data, id).is_err());
            assert!(tmp.exists());
            assert!(is_link(&target));
            assert_eq!(
                fs::read(&outside).unwrap(),
                serde_json::to_vec(&forged).unwrap()
            );
            remove_link(&target);
            fs::remove_file(&tmp).unwrap();
            assert_eq!(disk::get(&data, id).unwrap().unwrap(), project);
            fs::remove_dir_all(root).unwrap();
        }
    }

    impl Store {
        fn open(data: &Path) -> Result<Self, ()> {
            create_parents(data.parent().ok_or(())?).map_err(|_| ())?;
            private_dir(data).map_err(|_| ())?;
            let dir = data.join("projects");
            private_dir(&dir).map_err(|_| ())?;
            let lock = open_private(&dir.join("lock"), true).map_err(|_| ())?;
            let lock = lock_exclusive(lock, LockMode::Wait).map_err(|_| ())?;
            recover(&dir)?;
            Ok(Self { dir, _lock: lock })
        }
    }

    pub(super) fn create(
        data: &Path,
        definition: Definition,
        key: Option<String>,
    ) -> Result<Project, CreateError> {
        let store = Store::open(data).map_err(|_| CreateError::Storage)?;
        if let Some(key) = &key {
            // Scan under the same lock as publication: a separate index could be lost in a crash.
            let mut found = None;
            for stored in read_all(&store).map_err(|_| CreateError::Storage)? {
                if stored.idempotency_key.as_ref() == Some(key) {
                    if found.is_some() {
                        return Err(CreateError::Storage);
                    }
                    found = Some(stored);
                }
            }
            if let Some(stored) = found {
                return if stored.definition == definition {
                    Ok(stored.project())
                } else {
                    Err(CreateError::Conflict)
                };
            }
        }
        let id = Uuid::new_v4();
        let project = StoredProject {
            version: 1,
            id: id.to_string(),
            definition,
            idempotency_key: key,
        };
        let bytes = serde_json::to_vec(&project).map_err(|_| CreateError::Storage)?;
        if bytes.len() as u64 > MAX_FILE {
            return Err(CreateError::Storage);
        }
        let tmp = store.dir.join(format!(".{}.new", Uuid::new_v4()));
        let target = store.dir.join(format!("{id}.json"));
        (|| -> Result<Project, ()> {
            let mut file = create_new_private(&tmp).map_err(|_| ())?;
            file.write_all(&bytes)
                .and_then(|_| file.sync_all())
                .map_err(|_| ())?;
            #[cfg(test)]
            crash_at("before_link");
            // A hard link publishes a complete file without ever replacing an existing project.
            fs::hard_link(&tmp, &target).map_err(|_| ())?;
            #[cfg(test)]
            crash_at("after_link");
            fs::remove_file(&tmp).map_err(|_| ())?;
            #[cfg(test)]
            crash_at("after_unlink");
            sync_dir(&store.dir).map_err(|_| ())?;
            #[cfg(test)]
            crash_at("after_sync");
            Ok(project.project())
        })()
        .map_err(|_| CreateError::Storage)
    }

    #[cfg(test)]
    fn crash_at(stage: &str) {
        if std::env::var("JAINE_PROJECT_TEST_CRASH").as_deref() == Ok(stage) {
            std::process::exit(79)
        }
    }

    pub(super) fn get(data: &Path, id: Uuid) -> Result<Option<Project>, GetError> {
        let store = Store::open(data).map_err(|_| GetError::Storage)?;
        let path = store.dir.join(format!("{id}.json"));
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(GetError::Storage),
            Ok(_) => {}
        }
        read_project(&path, id).map(|p| Some(p.project()))
    }

    /// Removes a project and everything stored for it. The project file goes first, so a
    /// crash part-way leaves only unreachable orphan directories, never a half-visible project.
    pub(super) fn delete(data: &Path, id: Uuid) -> Result<bool, GetError> {
        let store = Store::open(data).map_err(|_| GetError::Storage)?;
        let path = store.dir.join(format!("{id}.json"));
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(_) => return Err(GetError::Storage),
            Ok(_) => {}
        }
        read_project(&path, id)?;
        fs::remove_file(&path).map_err(|_| GetError::Storage)?;
        sync_dir(&store.dir).map_err(|_| GetError::Storage)?;
        for root in ["workspace-sources", "workspace", "workspace-history", "workspace-tool-events"] {
            let dir = data.join(root).join(id.to_string());
            match fs::symlink_metadata(&dir) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return Err(GetError::Storage),
                // A link is never followed: removing it only drops the link itself.
                Ok(meta) if meta.file_type().is_symlink() => {
                    fs::remove_file(&dir).map_err(|_| GetError::Storage)?;
                }
                Ok(_) => fs::remove_dir_all(&dir).map_err(|_| GetError::Storage)?,
            }
        }
        let _ = fs::remove_file(data.join("ims-operation-locks").join(format!("{id}.lock")));
        Ok(true)
    }

    fn read_project(path: &Path, id: Uuid) -> Result<StoredProject, GetError> {
        let mut file = open_private(path, false).map_err(|_| GetError::Storage)?;
        if file.metadata().map_err(|_| GetError::Storage)?.len() > MAX_FILE {
            return Err(GetError::Corrupt);
        }
        let mut bytes = Vec::new();
        Read::by_ref(&mut file)
            .take(MAX_FILE + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| GetError::Storage)?;
        if bytes.len() as u64 > MAX_FILE {
            return Err(GetError::Corrupt);
        }
        let project: StoredProject =
            serde_json::from_slice(&bytes).map_err(|_| GetError::Corrupt)?;
        if !project.valid(id) {
            return Err(GetError::Corrupt);
        }
        Ok(project)
    }

    fn artifact_dir(data: &Path, store: &Store, id: Uuid) -> Result<PathBuf, ArtifactError> {
        let project_path = store.dir.join(format!("{id}.json"));
        match fs::symlink_metadata(&project_path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(ArtifactError::ProjectNotFound);
            }
            Err(_) => return Err(ArtifactError::Storage),
            Ok(_) => {}
        }
        read_project(&project_path, id).map_err(|e| match e {
            GetError::Storage => ArtifactError::Storage,
            GetError::Corrupt => ArtifactError::Corrupt,
        })?;
        let root = data.join("workspace");
        private_dir(&root).map_err(|_| ArtifactError::Storage)?;
        let dir = root.join(id.to_string());
        private_dir(&dir).map_err(|_| ArtifactError::Storage)?;
        for parent in [
            data.parent().ok_or(ArtifactError::Storage)?,
            data,
            root.as_path(),
        ] {
            sync_dir(parent).map_err(|_| ArtifactError::Storage)?;
        }
        // Only our reserved temporary names are removed, after checking ownership, type,
        // link count and ACL. A partial write is never interpreted as an artifact.
        for entry in fs::read_dir(&dir).map_err(|_| ArtifactError::Storage)? {
            let entry = entry.map_err(|_| ArtifactError::Storage)?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                return Err(ArtifactError::Corrupt);
            };
            if let Some(raw) = name.strip_prefix('.').and_then(|n| n.strip_suffix(".new")) {
                if canonical_uuid(raw).is_none() {
                    return Err(ArtifactError::Corrupt);
                }
                open_private(&entry.path(), false).map_err(|_| ArtifactError::Storage)?;
                fs::remove_file(entry.path()).map_err(|_| ArtifactError::Storage)?;
                sync_dir(&dir).map_err(|_| ArtifactError::Storage)?;
            }
        }
        sync_dir(&dir).map_err(|_| ArtifactError::Storage)?;
        Ok(dir)
    }

    fn check_source_project(store: &Store, id: Uuid) -> Result<(), ArtifactError> {
        let project_path = store.dir.join(format!("{id}.json"));
        match fs::symlink_metadata(&project_path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(ArtifactError::ProjectNotFound);
            }
            Err(_) => return Err(ArtifactError::Storage),
            Ok(_) => {}
        }
        read_project(&project_path, id).map_err(|e| match e {
            GetError::Storage => ArtifactError::Storage,
            GetError::Corrupt => ArtifactError::Corrupt,
        })?;
        Ok(())
    }

    fn source_dir(data: &Path, store: &Store, id: Uuid) -> Result<PathBuf, ArtifactError> {
        check_source_project(store, id)?;
        let root = data.join("workspace-sources");
        private_dir(&root).map_err(|_| ArtifactError::Storage)?;
        let dir = root.join(id.to_string());
        private_dir(&dir).map_err(|_| ArtifactError::Storage)?;
        for (parent, _stage) in [
            (data.parent().ok_or(ArtifactError::Storage)?, "data-parent"),
            (data, "data"),
            (root.as_path(), "source-root"),
        ] {
            #[cfg(test)]
            if std::env::var("JAINE_SOURCE_TEST_FAIL_SYNC").as_deref() == Ok(_stage) {
                return Err(ArtifactError::Storage);
            }
            sync_dir(parent).map_err(|_| ArtifactError::Storage)?;
        }
        for entry in fs::read_dir(&dir).map_err(|_| ArtifactError::Storage)? {
            let entry = entry.map_err(|_| ArtifactError::Storage)?;
            let filename = entry.file_name();
            let filename = filename.to_str().ok_or(ArtifactError::Corrupt)?;
            if let Some(raw) = filename
                .strip_prefix('.')
                .and_then(|s| s.strip_suffix(".new"))
            {
                if canonical_uuid(raw).is_none() {
                    return Err(ArtifactError::Corrupt);
                }
                open_private(&entry.path(), false).map_err(|_| ArtifactError::Storage)?;
                fs::remove_file(entry.path()).map_err(|_| ArtifactError::Storage)?;
            } else if filename
                .strip_suffix(".json")
                .and_then(canonical_uuid)
                .is_none()
            {
                return Err(ArtifactError::Corrupt);
            }
        }
        sync_dir(&dir).map_err(|_| ArtifactError::Storage)?;
        Ok(dir)
    }

    fn workspace_path_bytes(path: &Path) -> Result<u64, ArtifactError> {
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(_) => return Err(ArtifactError::Storage),
        };
        if metadata.is_file() {
            let file = open_private(path, false).map_err(|_| ArtifactError::Storage)?;
            let metadata = file.metadata().map_err(|_| ArtifactError::Storage)?;
            if !is_private_file(&file) {
                return Err(ArtifactError::Storage);
            }
            return Ok(metadata.len());
        }
        if !metadata.is_dir() {
            return Err(ArtifactError::Storage);
        }
        if !existing_private_dir(path).map_err(|_| ArtifactError::Storage)? {
            return Err(ArtifactError::Storage);
        }
        fs::read_dir(path)
            .map_err(|_| ArtifactError::Storage)?
            .try_fold(0_u64, |total, entry| {
                let entry = entry.map_err(|_| ArtifactError::Storage)?;
                total
                    .checked_add(workspace_path_bytes(&entry.path())?)
                    .ok_or(ArtifactError::Storage)
            })
    }

    fn ensure_workspace_capacity(
        data: &Path,
        id: Uuid,
        additional_bytes: usize,
        replaced_bytes: u64,
    ) -> Result<(), ArtifactError> {
        let project_id = id.to_string();
        let mut used = 0_u64;
        for root_name in [
            "workspace-sources",
            "workspace",
            "workspace-history",
            "workspace-tool-events",
        ] {
            let root = data.join(root_name);
            private_dir(&root).map_err(|_| ArtifactError::Storage)?;
            let project = root.join(&project_id);
            private_dir(&project).map_err(|_| ArtifactError::Storage)?;
            used = used
                .checked_add(workspace_path_bytes(&project)?)
                .ok_or(ArtifactError::Storage)?;
        }
        let used_after_replace = used.saturating_sub(replaced_bytes);
        if used_after_replace
            .checked_add(additional_bytes as u64)
            .is_none_or(|total| total > MAX_WORKSPACE_BYTES)
        {
            return Err(ArtifactError::Quota);
        }
        Ok(())
    }

    fn tool_event_dir(
        data: &Path,
        store: &Store,
        id: Uuid,
        run_id: Uuid,
        create: bool,
    ) -> Result<Option<PathBuf>, ArtifactError> {
        check_source_project(store, id)?;
        let root = data.join("workspace-tool-events");
        let project = root.join(id.to_string());
        let run = project.join(run_id.to_string());
        for dir in [&root, &project, &run] {
            if create {
                private_dir(dir).map_err(|_| ArtifactError::Storage)?;
                sync_dir(dir.parent().ok_or(ArtifactError::Storage)?)
                    .map_err(|_| ArtifactError::Storage)?;
            } else if !existing_private_dir(dir).map_err(|_| ArtifactError::Storage)? {
                return Ok(None);
            }
        }
        Ok(Some(run))
    }

    fn tool_event_files(dir: &Path, cleanup: bool) -> Result<Vec<PathBuf>, ArtifactError> {
        let mut files = Vec::new();
        for entry in fs::read_dir(dir).map_err(|_| ArtifactError::Storage)? {
            let entry = entry.map_err(|_| ArtifactError::Storage)?;
            let name = entry.file_name();
            let name = name.to_str().ok_or(ArtifactError::Corrupt)?;
            if let Some(raw) = name.strip_prefix('.').and_then(|s| s.strip_suffix(".new")) {
                if canonical_uuid(raw).is_none() {
                    return Err(ArtifactError::Corrupt);
                }
                open_private(&entry.path(), false).map_err(|_| ArtifactError::Storage)?;
                if cleanup {
                    fs::remove_file(entry.path()).map_err(|_| ArtifactError::Storage)?;
                    sync_dir(dir).map_err(|_| ArtifactError::Storage)?;
                }
            } else {
                if name
                    .strip_suffix(".json")
                    .and_then(canonical_uuid)
                    .is_none()
                {
                    return Err(ArtifactError::Corrupt);
                }
                files.push(entry.path());
            }
        }
        if files.len() > super::MAX_RUN_TOOL_EVENTS {
            return Err(ArtifactError::Quota);
        }
        files.sort();
        Ok(files)
    }

    pub(super) fn tool_event_put(
        data: &Path,
        id: Uuid,
        run_id: Uuid,
        event_id: Uuid,
        text: &str,
    ) -> Result<(), ArtifactError> {
        let store = Store::open(data).map_err(|_| ArtifactError::Storage)?;
        let dir = tool_event_dir(data, &store, id, run_id, true)?.ok_or(ArtifactError::Storage)?;
        if tool_event_files(&dir, true)?.len() >= super::MAX_RUN_TOOL_EVENTS {
            return Err(ArtifactError::Quota);
        }
        let target = dir.join(format!("{event_id}.json"));
        match fs::symlink_metadata(&target) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Ok(_) => return Err(ArtifactError::Conflict),
            Err(_) => return Err(ArtifactError::Storage),
        }
        ensure_workspace_capacity(data, id, text.len(), 0)?;
        let tmp = dir.join(format!(".{}.new", Uuid::new_v4()));
        let mut file = create_new_private(&tmp).map_err(|_| ArtifactError::Storage)?;
        file.write_all(text.as_bytes())
            .and_then(|_| file.sync_all())
            .map_err(|_| ArtifactError::Storage)?;
        rename_replace(&tmp, &target).map_err(|_| ArtifactError::Storage)?;
        sync_dir(&dir).map_err(|_| ArtifactError::Storage)?;
        Ok(())
    }

    pub(super) fn tool_event_list(
        data: &Path,
        id: Uuid,
        run_id: Uuid,
    ) -> Result<Vec<String>, ArtifactError> {
        let store = Store::open(data).map_err(|_| ArtifactError::Storage)?;
        let Some(dir) = tool_event_dir(data, &store, id, run_id, false)? else {
            return Ok(Vec::new());
        };
        tool_event_files(&dir, false)?
            .into_iter()
            .map(|path| {
                let bytes = read_bounded(&path, MAX_ARTIFACT_TEXT)?;
                String::from_utf8(bytes).map_err(|_| ArtifactError::Corrupt)
            })
            .collect()
    }

    fn read_source(dir: &Path, id: Uuid, source_id: Uuid) -> Result<Option<Source>, ArtifactError> {
        let path = dir.join(format!("{source_id}.json"));
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(ArtifactError::Storage),
            Ok(_) => {}
        }
        let source: Source = serde_json::from_slice(&read_bounded(&path, MAX_SOURCE_RECORD)?)
            .map_err(|_| ArtifactError::Corrupt)?;
        if source.version != 1
            || source.project_id != id.to_string()
            || source.source_id != source_id.to_string()
            || source.text.len() > MAX_SOURCE_BYTES
            || source.sha256 != source_digest(&source.text)
        {
            return Err(ArtifactError::Corrupt);
        }
        Ok(Some(source))
    }

    fn existing_source_dir(path: &Path) -> Result<bool, ArtifactError> {
        existing_private_dir(path).map_err(|_| ArtifactError::Storage)
    }

    pub(super) fn source_page(
        data: &Path,
        id: Uuid,
        after: Option<&str>,
        limit: usize,
    ) -> Result<SourcePage, ArtifactError> {
        let store = Store::open(data).map_err(|_| ArtifactError::Storage)?;
        check_source_project(&store, id)?;
        let root = data.join("workspace-sources");
        let dir = root.join(id.to_string());
        if !existing_source_dir(&root)? || !existing_source_dir(&dir)? {
            return Ok(SourcePage {
                sources: Vec::new(),
                next_cursor: None,
            });
        }
        let mut ids = std::collections::BTreeSet::new();
        for entry in fs::read_dir(&dir).map_err(|_| ArtifactError::Storage)? {
            let entry = entry.map_err(|_| ArtifactError::Storage)?;
            let filename = entry.file_name();
            let name = filename.to_str().ok_or(ArtifactError::Corrupt)?;
            if let Some(raw) = name.strip_prefix('.').and_then(|s| s.strip_suffix(".new")) {
                if canonical_uuid(raw).is_none() {
                    return Err(ArtifactError::Corrupt);
                }
                open_private(&entry.path(), false).map_err(|_| ArtifactError::Storage)?;
                continue;
            }
            let source_id = name
                .strip_suffix(".json")
                .and_then(canonical_uuid)
                .ok_or(ArtifactError::Corrupt)?;
            read_source(&dir, id, source_id)?.ok_or(ArtifactError::Storage)?;
            let value = source_id.to_string();
            if after.is_none_or(|cursor| value.as_str() > cursor) {
                ids.insert(value);
                if ids.len() > limit + 1 {
                    ids.pop_last();
                }
            }
        }
        let more = ids.len() > limit;
        if more {
            ids.pop_last();
        }
        let sources: Vec<_> = ids.into_iter().collect();
        let next_cursor = if more { sources.last().cloned() } else { None };
        Ok(SourcePage {
            sources,
            next_cursor,
        })
    }

    pub(super) fn source_get(
        data: &Path,
        id: Uuid,
        source_id: Uuid,
    ) -> Result<Option<Source>, ArtifactError> {
        let store = Store::open(data).map_err(|_| ArtifactError::Storage)?;
        let dir = source_dir(data, &store, id)?;
        read_source(&dir, id, source_id)
    }

    pub(super) fn source_put(
        data: &Path,
        id: Uuid,
        source_id: Uuid,
        text: String,
    ) -> Result<Option<Source>, ArtifactError> {
        let store = Store::open(data).map_err(|_| ArtifactError::Storage)?;
        let dir = source_dir(data, &store, id)?;
        if let Some(existing) = read_source(&dir, id, source_id)? {
            return if existing.text == text {
                Ok(Some(existing))
            } else {
                Err(ArtifactError::Conflict)
            };
        }
        let source = Source {
            version: 1,
            project_id: id.to_string(),
            source_id: source_id.to_string(),
            sha256: source_digest(&text),
            text,
        };
        let bytes = serde_json::to_vec(&source).map_err(|_| ArtifactError::Storage)?;
        if bytes.len() > MAX_SOURCE_RECORD {
            return Err(ArtifactError::Storage);
        }
        ensure_workspace_capacity(data, id, bytes.len(), 0)?;
        let tmp = dir.join(format!(".{}.new", Uuid::new_v4()));
        let mut file = create_new_private(&tmp).map_err(|_| ArtifactError::Storage)?;
        #[cfg(test)]
        source_crash("after_create");
        file.write_all(&bytes).map_err(|_| ArtifactError::Storage)?;
        #[cfg(test)]
        source_crash("after_write");
        #[cfg(test)]
        if std::env::var("JAINE_SOURCE_TEST_FAIL_SYNC").as_deref() == Ok("file") {
            return Err(ArtifactError::Storage);
        }
        file.sync_all().map_err(|_| ArtifactError::Storage)?;
        #[cfg(test)]
        source_crash("before_rename");
        rename_replace(&tmp, &dir.join(format!("{source_id}.json")))
            .map_err(|_| ArtifactError::Storage)?;
        #[cfg(test)]
        source_crash("after_rename");
        #[cfg(test)]
        if std::env::var("JAINE_SOURCE_TEST_FAIL_SYNC").as_deref() == Ok("directory") {
            return Err(ArtifactError::Storage);
        }
        sync_dir(&dir).map_err(|_| ArtifactError::Storage)?;
        #[cfg(test)]
        source_crash("after_sync");
        Ok(Some(source))
    }

    #[cfg(test)]
    fn source_crash(stage: &str) {
        if std::env::var("JAINE_SOURCE_TEST_CRASH").as_deref() == Ok(stage) {
            std::process::exit(79)
        }
    }

    fn artifact_file(dir: &Path, name: &str) -> PathBuf {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut encoded = String::with_capacity(name.len() * 2 + 5);
        for byte in name.bytes() {
            encoded.push(HEX[(byte >> 4) as usize] as char);
            encoded.push(HEX[(byte & 15) as usize] as char);
        }
        encoded.push_str(".json");
        dir.join(encoded)
    }

    fn artifact_name(filename: &str) -> Option<String> {
        let hex = filename.strip_suffix(".json")?.as_bytes();
        if hex.is_empty() || hex.len() > 128 || hex.len() % 2 != 0 {
            return None;
        }
        let digit = |b: u8| match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            _ => None,
        };
        let bytes = hex
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| Some(digit(pair[0])? * 16 + digit(pair[1])?))
            .collect::<Option<Vec<_>>>()?;
        let name = String::from_utf8(bytes).ok()?;
        valid_artifact_name(&name).then_some(name)
    }

    enum LoadedHistory {
        Legacy(Artifact),
        Linked { dir: PathBuf, head: RevisionRecord },
    }

    fn valid_artifact(a: &Artifact, id: Uuid, name: &str) -> bool {
        let valid_hash = match a.version {
            1 => a.sha256.is_empty(),
            2 => a.sha256 == source_digest(&a.text),
            _ => false,
        };
        valid_hash
            && a.project_id == id.to_string()
            && a.name == name
            && canonical_uuid(&a.revision).is_some()
            && a.text.len() <= MAX_ARTIFACT_TEXT
    }

    fn read_bounded(path: &Path, limit: usize) -> Result<Vec<u8>, ArtifactError> {
        let mut file = open_private(path, false).map_err(|_| ArtifactError::Storage)?;
        if file.metadata().map_err(|_| ArtifactError::Storage)?.len() > limit as u64 {
            return Err(ArtifactError::Corrupt);
        }
        let mut bytes = Vec::new();
        Read::by_ref(&mut file)
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| ArtifactError::Storage)?;
        if bytes.len() > limit {
            return Err(ArtifactError::Corrupt);
        }
        Ok(bytes)
    }

    fn history_dir(
        data: &Path,
        id: Uuid,
        name: &str,
        create: bool,
    ) -> Result<PathBuf, ArtifactError> {
        let root = data.join("workspace-history");
        let project = root.join(id.to_string());
        let dir = project.join(artifact_file(Path::new(""), name));
        for path in [&root, &project, &dir] {
            if !create {
                match fs::symlink_metadata(path) {
                    Ok(_) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        return Err(ArtifactError::Corrupt);
                    }
                    Err(_) => return Err(ArtifactError::Storage),
                }
            }
            private_dir(path).map_err(|_| ArtifactError::Storage)?;
            sync_dir(path.parent().ok_or(ArtifactError::Storage)?)
                .map_err(|_| ArtifactError::Storage)?;
        }
        Ok(dir)
    }

    fn read_record(
        dir: &Path,
        id: Uuid,
        name: &str,
        record_id: &str,
    ) -> Result<RevisionRecord, ArtifactError> {
        if canonical_uuid(record_id).is_none() {
            return Err(ArtifactError::Corrupt);
        }
        let path = dir.join(format!("{record_id}.json"));
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(ArtifactError::Corrupt);
            }
            Err(_) => return Err(ArtifactError::Storage),
            Ok(_) => {}
        }
        let record: RevisionRecord =
            serde_json::from_slice(&read_bounded(&path, MAX_ARTIFACT_RECORD)?)
                .map_err(|_| ArtifactError::Corrupt)?;
        let valid_record_version = match record.version {
            3 => record.artifact.version == 1 && record.artifact.sha256.is_empty(),
            4 => record.artifact.version == 2,
            _ => false,
        };
        if !valid_record_version
            || record.record_id != record_id
            || !valid_artifact(&record.artifact, id, name)
            || record.sequence == 0
            || (record.sequence == 1) != record.previous.is_none()
            || record
                .previous
                .as_deref()
                .is_some_and(|p| canonical_uuid(p).is_none() || p == record_id)
        {
            return Err(ArtifactError::Corrupt);
        }
        Ok(record)
    }

    fn previous_record(
        dir: &Path,
        id: Uuid,
        name: &str,
        current: &RevisionRecord,
    ) -> Result<Option<RevisionRecord>, ArtifactError> {
        let Some(previous) = &current.previous else {
            return Ok(None);
        };
        let record = read_record(dir, id, name, previous)?;
        if record.sequence.checked_add(1) != Some(current.sequence)
            || record.artifact.revision == current.artifact.revision
        {
            return Err(ArtifactError::Corrupt);
        }
        Ok(Some(record))
    }

    fn load_history(
        data: &Path,
        dir: &Path,
        id: Uuid,
        name: &str,
    ) -> Result<Option<LoadedHistory>, ArtifactError> {
        let path = artifact_file(dir, name);
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(ArtifactError::Storage),
            Ok(_) => {}
        }
        let bytes = read_bounded(&path, MAX_ARTIFACT_RECORD)?;
        let value: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|_| ArtifactError::Corrupt)?;
        match value.get("version").and_then(|v| v.as_u64()) {
            Some(1) | Some(2) => {
                let artifact: Artifact =
                    serde_json::from_slice(&bytes).map_err(|_| ArtifactError::Corrupt)?;
                if !valid_artifact(&artifact, id, name) {
                    return Err(ArtifactError::Corrupt);
                }
                Ok(Some(LoadedHistory::Legacy(artifact)))
            }
            Some(3) => {
                let head: ArtifactHead =
                    serde_json::from_slice(&bytes).map_err(|_| ArtifactError::Corrupt)?;
                if head.project_id != id.to_string()
                    || head.name != name
                    || canonical_uuid(&head.record_id).is_none()
                {
                    return Err(ArtifactError::Corrupt);
                }
                let history_dir = history_dir(data, id, name, false)?;
                let record = read_record(&history_dir, id, name, &head.record_id)?;
                previous_record(&history_dir, id, name, &record)?;
                Ok(Some(LoadedHistory::Linked {
                    dir: history_dir,
                    head: record,
                }))
            }
            _ => Err(ArtifactError::Corrupt),
        }
    }

    fn current(history: &LoadedHistory) -> &Artifact {
        match history {
            LoadedHistory::Legacy(artifact) => artifact,
            LoadedHistory::Linked { head, .. } => &head.artifact,
        }
    }

    // Visit only records reachable from the published head.
    fn walk_history<F>(
        history: LoadedHistory,
        id: Uuid,
        name: &str,
        mut visit: F,
    ) -> Result<(), ArtifactError>
    where
        F: FnMut(Artifact) -> bool,
    {
        match history {
            LoadedHistory::Legacy(artifact) => {
                visit(artifact);
            }
            LoadedHistory::Linked { dir, mut head } => loop {
                if !visit(head.artifact.clone()) {
                    break;
                }
                match previous_record(&dir, id, name, &head)? {
                    Some(previous) => head = previous,
                    None => break,
                }
            },
        }
        Ok(())
    }

    pub(super) fn artifact_get(
        data: &Path,
        id: Uuid,
        name: &str,
    ) -> Result<Option<Artifact>, ArtifactError> {
        let store = Store::open(data).map_err(|_| ArtifactError::Storage)?;
        let dir = artifact_dir(data, &store, id)?;
        Ok(load_history(data, &dir, id, name)?.map(|h| current(&h).clone()))
    }

    pub(super) fn artifact_history(
        data: &Path,
        id: Uuid,
        name: &str,
        before: Option<&str>,
        limit: usize,
    ) -> Result<Option<HistoryPage>, ArtifactError> {
        let store = Store::open(data).map_err(|_| ArtifactError::Storage)?;
        let dir = artifact_dir(data, &store, id)?;
        let Some(history) = load_history(data, &dir, id, name)? else {
            return Ok(None);
        };
        let mut found = before.is_none();
        let mut revisions = Vec::with_capacity(limit);
        let mut more = false;
        walk_history(history, id, name, |item| {
            if !found {
                if before == Some(item.revision.as_str()) {
                    found = true;
                }
                return true;
            }
            if revisions.len() == limit {
                more = true;
                return false;
            }
            revisions.push(item.revision);
            true
        })?;
        if !found {
            return Ok(None);
        }
        let next_cursor = if more {
            revisions.last().cloned()
        } else {
            None
        };
        Ok(Some(HistoryPage {
            revisions,
            next_cursor,
        }))
    }

    pub(super) fn artifact_revision(
        data: &Path,
        id: Uuid,
        name: &str,
        revision: &str,
    ) -> Result<Option<Artifact>, ArtifactError> {
        let store = Store::open(data).map_err(|_| ArtifactError::Storage)?;
        let dir = artifact_dir(data, &store, id)?;
        let Some(history) = load_history(data, &dir, id, name)? else {
            return Ok(None);
        };
        let mut result = None;
        walk_history(history, id, name, |item| {
            if item.revision == revision {
                result = Some(item);
                false
            } else {
                true
            }
        })?;
        Ok(result)
    }

    pub(super) fn artifact_list(
        data: &Path,
        id: Uuid,
    ) -> Result<Vec<ArtifactSummary>, ArtifactError> {
        let store = Store::open(data).map_err(|_| ArtifactError::Storage)?;
        let dir = artifact_dir(data, &store, id)?;
        let mut artifacts = Vec::new();
        for entry in fs::read_dir(&dir).map_err(|_| ArtifactError::Storage)? {
            let entry = entry.map_err(|_| ArtifactError::Storage)?;
            let filename = entry.file_name();
            let name = artifact_name(filename.to_str().ok_or(ArtifactError::Corrupt)?)
                .ok_or(ArtifactError::Corrupt)?;
            let history = load_history(data, &dir, id, &name)?.ok_or(ArtifactError::Storage)?;
            artifacts.push(ArtifactSummary {
                name,
                revision: current(&history).revision.clone(),
            });
        }
        artifacts.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        Ok(artifacts)
    }

    pub(super) fn artifact_page(
        data: &Path,
        id: Uuid,
        after: Option<&str>,
        limit: usize,
    ) -> Result<ArtifactListPage, ArtifactError> {
        let store = Store::open(data).map_err(|_| ArtifactError::Storage)?;
        let dir = artifact_dir(data, &store, id)?;
        let mut names = std::collections::BTreeSet::new();
        for entry in fs::read_dir(&dir).map_err(|_| ArtifactError::Storage)? {
            let entry = entry.map_err(|_| ArtifactError::Storage)?;
            let filename = entry.file_name();
            let name = artifact_name(filename.to_str().ok_or(ArtifactError::Corrupt)?)
                .ok_or(ArtifactError::Corrupt)?;
            if after.is_none_or(|cursor| name.as_str() > cursor) {
                names.insert(name);
                if names.len() > limit + 1 {
                    names.pop_last();
                }
            }
        }
        let more = names.len() > limit;
        if more {
            names.pop_last();
        }
        let mut artifacts = Vec::with_capacity(names.len());
        for name in names {
            let history = load_history(data, &dir, id, &name)?.ok_or(ArtifactError::Storage)?;
            artifacts.push(ArtifactSummary {
                name,
                revision: current(&history).revision.clone(),
            });
        }
        let next_cursor = if more {
            artifacts.last().map(|a| a.name.clone())
        } else {
            None
        };
        Ok(ArtifactListPage {
            artifacts,
            next_cursor,
        })
    }

    fn prepare_record(
        mut artifact: Artifact,
        previous: Option<&RevisionRecord>,
    ) -> Result<(RevisionRecord, Vec<u8>), ArtifactError> {
        artifact.version = 2;
        artifact.sha256 = source_digest(&artifact.text);
        let sequence = match previous {
            Some(p) => p.sequence.checked_add(1).ok_or(ArtifactError::Storage)?,
            None => 1,
        };
        let record = RevisionRecord {
            version: 4,
            record_id: Uuid::new_v4().to_string(),
            sequence,
            previous: previous.map(|p| p.record_id.clone()),
            artifact,
        };
        let bytes = serde_json::to_vec(&record).map_err(|_| ArtifactError::Storage)?;
        if bytes.len() > MAX_ARTIFACT_RECORD {
            return Err(ArtifactError::Storage);
        }
        Ok((record, bytes))
    }

    fn write_record(
        dir: &Path,
        record: &RevisionRecord,
        bytes: &[u8],
    ) -> Result<(), ArtifactError> {
        let path = dir.join(format!("{}.json", record.record_id));
        let mut file = create_new_private(&path).map_err(|_| ArtifactError::Storage)?;
        #[cfg(test)]
        artifact_crash("after_record_create");
        file.write_all(bytes).map_err(|_| ArtifactError::Storage)?;
        #[cfg(test)]
        artifact_crash("after_record_write");
        #[cfg(test)]
        if std::env::var("JAINE_ARTIFACT_TEST_FAIL_SYNC").as_deref() == Ok("record") {
            return Err(ArtifactError::Storage);
        }
        file.sync_all().map_err(|_| ArtifactError::Storage)?;
        #[cfg(test)]
        artifact_crash("after_record_sync");
        sync_dir(dir).map_err(|_| ArtifactError::Storage)?;
        #[cfg(test)]
        artifact_crash("after_record_dir_sync");
        Ok(())
    }

    #[cfg(test)]
    fn artifact_crash(stage: &str) {
        static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        if std::env::var("JAINE_ARTIFACT_TEST_CRASH").as_deref() == Ok(stage) {
            let count = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            let target = std::env::var("JAINE_ARTIFACT_TEST_CRASH_COUNT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(1);
            if count == target {
                std::process::exit(79)
            }
        }
    }

    pub(super) fn artifact_put(
        data: &Path,
        id: Uuid,
        name: &str,
        update: ArtifactUpdate,
    ) -> Result<Option<Artifact>, ArtifactError> {
        let store = Store::open(data).map_err(|_| ArtifactError::Storage)?;
        let dir = artifact_dir(data, &store, id)?;
        let existing = load_history(data, &dir, id, name)?;
        if match &existing {
            Some(h) => update.revision != current(h).revision,
            None => update.revision != "new",
        } {
            return Err(ArtifactError::Conflict);
        }
        let head_path = artifact_file(&dir, name);
        let replaced_bytes = match fs::symlink_metadata(&head_path) {
            Ok(_) => open_private(&head_path, false)
                .map_err(|_| ArtifactError::Storage)?
                .metadata()
                .map_err(|_| ArtifactError::Storage)?
                .len(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
            Err(_) => return Err(ArtifactError::Storage),
        };
        let mut prepared = Vec::new();
        let previous = match existing {
            Some(LoadedHistory::Linked { head, .. }) => Some(head),
            Some(LoadedHistory::Legacy(artifact)) => {
                let (record, bytes) = prepare_record(artifact, None)?;
                prepared.push((record.clone(), bytes));
                Some(record)
            }
            None => None,
        };
        let sha256 = source_digest(&update.text);
        let artifact = Artifact {
            version: 2,
            project_id: id.to_string(),
            name: name.to_owned(),
            revision: Uuid::new_v4().to_string(),
            text: update.text,
            sha256,
        };
        let (record, record_bytes) = prepare_record(artifact.clone(), previous.as_ref())?;
        prepared.push((record.clone(), record_bytes));
        let head = ArtifactHead {
            version: 3,
            project_id: id.to_string(),
            name: name.to_owned(),
            record_id: record.record_id,
        };
        let head_bytes = serde_json::to_vec(&head).map_err(|_| ArtifactError::Storage)?;
        let additional_bytes = prepared
            .iter()
            .try_fold(head_bytes.len(), |total, (_, bytes)| {
                total.checked_add(bytes.len())
            })
            .ok_or(ArtifactError::Storage)?;
        ensure_workspace_capacity(data, id, additional_bytes, replaced_bytes)?;
        let history_dir = history_dir(data, id, name, true)?;
        for (record, bytes) in &prepared {
            write_record(&history_dir, record, bytes)?;
        }
        let tmp = dir.join(format!(".{}.new", Uuid::new_v4()));
        let mut file = create_new_private(&tmp).map_err(|_| ArtifactError::Storage)?;
        file.write_all(&head_bytes)
            .and_then(|_| file.sync_all())
            .map_err(|_| ArtifactError::Storage)?;
        #[cfg(test)]
        artifact_crash("before_rename");
        rename_replace(&tmp, &artifact_file(&dir, name)).map_err(|_| ArtifactError::Storage)?;
        #[cfg(test)]
        artifact_crash("after_rename");
        #[cfg(test)]
        if std::env::var("JAINE_ARTIFACT_TEST_FAIL_SYNC").as_deref() == Ok("head") {
            return Err(ArtifactError::Storage);
        }
        sync_dir(&dir).map_err(|_| ArtifactError::Storage)?;
        #[cfg(test)]
        artifact_crash("after_sync");
        Ok(Some(artifact))
    }

    pub(super) fn list(data: &Path) -> Result<Vec<Project>, GetError> {
        let store = Store::open(data).map_err(|_| GetError::Storage)?;
        let mut projects = read_all(&store)?
            .into_iter()
            .map(StoredProject::project)
            .collect::<Vec<_>>();
        projects.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        Ok(projects)
    }

    pub(super) fn list_page(
        data: &Path,
        after: Option<&str>,
        limit: usize,
    ) -> Result<ProjectPage, GetError> {
        let store = Store::open(data).map_err(|_| GetError::Storage)?;
        let mut ids = std::collections::BinaryHeap::new();
        for entry in fs::read_dir(&store.dir).map_err(|_| GetError::Storage)? {
            let entry = entry.map_err(|_| GetError::Storage)?;
            let name = entry.file_name();
            if name == "lock" {
                continue;
            }
            let name = name.to_str().ok_or(GetError::Corrupt)?;
            let raw_id = name.strip_suffix(".json").ok_or(GetError::Corrupt)?;
            let id = Uuid::parse_str(raw_id).map_err(|_| GetError::Corrupt)?;
            if id.to_string() != raw_id {
                return Err(GetError::Corrupt);
            }
            if after.is_some_and(|cursor| raw_id <= cursor) {
                continue;
            }
            ids.push(id.to_string());
            if ids.len() > limit + 1 {
                ids.pop();
            }
        }
        let mut ids = ids.into_sorted_vec();
        let more = ids.len() > limit;
        ids.truncate(limit);
        let next_cursor = more.then(|| ids.last().expect("nonzero page limit").clone());
        let projects = ids
            .into_iter()
            .map(|id| {
                let uuid = Uuid::parse_str(&id).map_err(|_| GetError::Corrupt)?;
                read_project(&store.dir.join(format!("{id}.json")), uuid)
                    .map(StoredProject::project)
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ProjectPage {
            projects,
            next_cursor,
        })
    }

    fn read_all(store: &Store) -> Result<Vec<StoredProject>, GetError> {
        let mut projects = Vec::new();
        let mut entries = fs::read_dir(&store.dir)
            .map_err(|_| GetError::Storage)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| GetError::Storage)?;
        entries.sort_unstable_by_key(|entry| entry.file_name());
        for entry in entries {
            let name = entry.file_name();
            if name == "lock" {
                continue;
            }
            let name = name.to_str().ok_or(GetError::Corrupt)?;
            let raw_id = name.strip_suffix(".json").ok_or(GetError::Corrupt)?;
            let id = Uuid::parse_str(raw_id).map_err(|_| GetError::Corrupt)?;
            if id.to_string() != raw_id {
                return Err(GetError::Corrupt);
            }
            projects.push(read_project(&entry.path(), id)?);
        }
        Ok(projects)
    }
}
