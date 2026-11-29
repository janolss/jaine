use axum::{
    body::Bytes,
    extract::{Path as ApiPath, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Json, Response},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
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

const MAX_ARTIFACT_TEXT: usize = 4096;
const MAX_ARTIFACT_REVISIONS: usize = 64;
const MAX_ARTIFACT_FILE: usize = 2 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Artifact {
    version: u8,
    project_id: String,
    name: String,
    revision: String,
    text: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ArtifactHistory {
    version: u8,
    revisions: Vec<Artifact>,
}

#[derive(Serialize)]
struct ArtifactSummary {
    name: String,
    revision: String,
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
    HistoryFull,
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
        Ok(Some(artifact)) => response(StatusCode::OK, json!(artifact)),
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
        Err(ArtifactError::HistoryFull) => response(
            StatusCode::INSUFFICIENT_STORAGE,
            json!({"error": "Artifact history limit reached; no write performed"}),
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
    match tokio::task::spawn_blocking(move || disk::artifact_history(&data, id, &name)).await {
        Ok(Ok(Some(history))) => response(
            StatusCode::OK,
            json!({"revisions": history.iter().map(|a| &a.revision).collect::<Vec<_>>()}),
        ),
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
        tokio::task::spawn_blocking(move || {
            disk::artifact_history(&data, id, &name).map(|history| {
                history.and_then(|items| items.into_iter().find(|item| item.revision == revision))
            })
        })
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

#[cfg(unix)]
mod disk {
    use super::*;
    use crate::session_disk::{
        create_parents, no_extended_acl, open_private, private, private_dir,
    };
    use std::fs::{self, File, OpenOptions};
    use std::io::{Read, Write};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::path::{Path, PathBuf};

    const MAX_FILE: u64 = 64 * 1024;

    struct Store {
        dir: PathBuf,
        _lock: File,
    }

    fn recovery_file(path: &Path) -> Result<(File, fs::Metadata), ()> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .map_err(|_| ())?;
        let metadata = file.metadata().map_err(|_| ())?;
        if !metadata.is_file()
            || metadata.uid() != unsafe { libc::geteuid() }
            || metadata.mode() & 0o077 != 0
            || !(1..=2).contains(&metadata.nlink())
            || !no_extended_acl(&file)
        {
            return Err(());
        }
        Ok((file, metadata))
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
            let (mut file, metadata) = recovery_file(&entry.path())?;
            if metadata.nlink() == 2 {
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
                let (_, target) = recovery_file(&dir.join(format!("{id}.json")))?;
                if target.nlink() != 2
                    || target.dev() != metadata.dev()
                    || target.ino() != metadata.ino()
                {
                    return Err(());
                }
            }
            fs::remove_file(entry.path()).map_err(|_| ())?;
            File::open(dir)
                .and_then(|dir| dir.sync_all())
                .map_err(|_| ())?;
        }
        File::open(dir)
            .and_then(|dir| dir.sync_all())
            .map_err(|_| ())
    }

    #[cfg(all(test, unix))]
    mod tests {
        use super::*;
        use std::{fs, path::PathBuf, process::Command};

        #[test]
        fn child() {
            let Some(data) = std::env::var_os("JAINE_PROJECT_TEST_DATA") else {
                return;
            };
            let data = PathBuf::from(data);
            match std::env::var("JAINE_PROJECT_TEST_MODE").unwrap().as_str() {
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
        fn interrupted_artifact_update_is_atomic_and_recoverable() {
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join(format!("artifact-crash-{}", Uuid::new_v4()));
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
            let initial = disk::artifact_put(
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
            // Start from a version-1 artifact to exercise interrupted migration.
            let path = artifact_file(&data.join("workspace").join(id.to_string()), "state");
            for (stage, expected) in [
                ("before_rename", "before"),
                ("after_rename", "after"),
                ("after_sync", "after"),
            ] {
                fs::write(&path, serde_json::to_vec(&initial).unwrap()).unwrap();
                let result = Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "projects::disk::tests::child", "--nocapture"])
                    .env("JAINE_PROJECT_TEST_DATA", &data)
                    .env("JAINE_PROJECT_TEST_MODE", "write-artifact")
                    .env("JAINE_PROJECT_TEST_ID", id.to_string())
                    .env("JAINE_ARTIFACT_TEST_REVISION", &initial.revision)
                    .env("JAINE_ARTIFACT_TEST_CRASH", stage)
                    .output()
                    .unwrap();
                assert_eq!(result.status.code(), Some(79));
                let listed = disk::artifact_list(&data, id).unwrap();
                assert_eq!(listed.len(), 1);
                assert_eq!(listed[0].name, "state");
                let recovered = disk::artifact_get(&data, id, "state").unwrap().unwrap();
                assert_eq!(recovered.text, expected);
                assert_eq!(listed[0].revision, recovered.revision);
                let history = disk::artifact_history(&data, id, "state").unwrap().unwrap();
                assert_eq!(history.len(), if stage == "before_rename" { 1 } else { 2 });
                assert_eq!(history[0].revision, initial.revision);
                assert_eq!(history.last().unwrap().revision, recovered.revision);
                assert_eq!(
                    recovered.revision == initial.revision,
                    stage == "before_rename"
                );
                assert!(
                    fs::read_dir(data.join("workspace").join(id.to_string()))
                        .unwrap()
                        .all(|entry| !entry
                            .unwrap()
                            .file_name()
                            .to_string_lossy()
                            .ends_with(".new"))
                );
            }
            for stage in ["before_rename", "after_rename"] {
                fs::write(&path, serde_json::to_vec(&initial).unwrap()).unwrap();
                let second = disk::artifact_put(
                    &data,
                    id,
                    "state",
                    ArtifactUpdate {
                        revision: initial.revision.clone(),
                        text: "middle".into(),
                    },
                )
                .unwrap()
                .unwrap();
                let result = Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "projects::disk::tests::child", "--nocapture"])
                    .env("JAINE_PROJECT_TEST_DATA", &data)
                    .env("JAINE_PROJECT_TEST_MODE", "write-artifact")
                    .env("JAINE_PROJECT_TEST_ID", id.to_string())
                    .env("JAINE_ARTIFACT_TEST_REVISION", &second.revision)
                    .env("JAINE_ARTIFACT_TEST_CRASH", stage)
                    .output()
                    .unwrap();
                assert_eq!(result.status.code(), Some(79));
                let history = disk::artifact_history(&data, id, "state").unwrap().unwrap();
                assert_eq!(history.len(), if stage == "before_rename" { 2 } else { 3 });
                assert_eq!(history[0].revision, initial.revision);
                assert_eq!(history[1].revision, second.revision);
                assert_eq!(
                    history.last().unwrap().text,
                    if stage == "before_rename" {
                        "middle"
                    } else {
                        "after"
                    }
                );
            }
            fs::write(&path, serde_json::to_vec(&initial).unwrap()).unwrap();
            let result = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "projects::disk::tests::child", "--nocapture"])
                .env("JAINE_PROJECT_TEST_DATA", &data)
                .env("JAINE_PROJECT_TEST_MODE", "write-artifact-fail")
                .env("JAINE_PROJECT_TEST_ID", id.to_string())
                .env("JAINE_ARTIFACT_TEST_REVISION", &initial.revision)
                .env("JAINE_ARTIFACT_TEST_FAIL_SYNC", "1")
                .output()
                .unwrap();
            assert!(result.status.success());
            let history = disk::artifact_history(&data, id, "state").unwrap().unwrap();
            assert_eq!(history.len(), 2);
            assert_eq!(history[0].revision, initial.revision);
            assert_eq!(history[1].text, "after");
            fs::remove_dir_all(root).unwrap();
        }

        #[test]
        fn history_preserves_legacy_rejects_full_and_corrupt_data() {
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join(format!("artifact-history-{}", Uuid::new_v4()));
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
            let initial = disk::artifact_put(
                &data,
                id,
                "state",
                ArtifactUpdate {
                    revision: "new".into(),
                    text: "legacy".into(),
                },
            )
            .unwrap()
            .unwrap();
            let path = artifact_file(&data.join("workspace").join(id.to_string()), "state");
            fs::write(&path, serde_json::to_vec(&initial).unwrap()).unwrap();
            assert_eq!(
                disk::artifact_history(&data, id, "state").unwrap().unwrap()[0].text,
                "legacy"
            );
            let mut revision = initial.revision.clone();
            for _ in 1..MAX_ARTIFACT_REVISIONS {
                revision = disk::artifact_put(
                    &data,
                    id,
                    "state",
                    ArtifactUpdate {
                        revision,
                        text: "\0".repeat(MAX_ARTIFACT_TEXT),
                    },
                )
                .unwrap()
                .unwrap()
                .revision;
            }
            let history = disk::artifact_history(&data, id, "state").unwrap().unwrap();
            assert_eq!(history.len(), MAX_ARTIFACT_REVISIONS);
            assert_eq!(history[0].revision, initial.revision);
            // Version-1 readers must reject the new file rather than overwrite history.
            assert!(serde_json::from_slice::<Artifact>(&fs::read(&path).unwrap()).is_err());
            assert!(matches!(
                disk::artifact_put(
                    &data,
                    id,
                    "state",
                    ArtifactUpdate {
                        revision: initial.revision.clone(),
                        text: "stale".into(),
                    }
                ),
                Err(ArtifactError::Conflict)
            ));
            let original = fs::read(&path).unwrap();
            assert!(matches!(
                disk::artifact_put(
                    &data,
                    id,
                    "state",
                    ArtifactUpdate {
                        revision,
                        text: "full".into(),
                    }
                ),
                Err(ArtifactError::HistoryFull)
            ));
            assert_eq!(fs::read(&path).unwrap(), original);
            let mut invalid: serde_json::Value = serde_json::from_slice(&original).unwrap();
            invalid["revisions"][1]["revision"] = invalid["revisions"][0]["revision"].clone();
            fs::write(&path, serde_json::to_vec(&invalid).unwrap()).unwrap();
            let corrupt = fs::read(&path).unwrap();
            assert!(matches!(
                disk::artifact_history(&data, id, "state"),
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
            assert_eq!(fs::read(&path).unwrap(), corrupt);
            fs::remove_dir_all(root).unwrap();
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
            use std::os::unix::fs::MetadataExt;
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
            assert_eq!(fs::metadata(&temp).unwrap().nlink(), 1);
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
            let temp_meta = fs::metadata(temp).unwrap();
            let target_meta = fs::metadata(target).unwrap();
            assert_eq!(temp_meta.nlink(), 2);
            assert_eq!(
                (temp_meta.dev(), temp_meta.ino()),
                (target_meta.dev(), target_meta.ino())
            );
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
            assert_eq!(fs::metadata(target).unwrap().nlink(), 1);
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
            use std::os::unix::fs::{PermissionsExt, symlink};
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
            symlink(&outside, &tmp).unwrap();
            assert!(disk::get(&data, id).is_err());
            assert!(disk::list(&data).is_err());
            assert!(fs::symlink_metadata(&tmp).unwrap().file_type().is_symlink());
            assert_eq!(fs::read(&outside).unwrap(), b"sentinel");
            fs::remove_file(&tmp).unwrap();

            fs::write(&tmp, b"stale").unwrap();
            fs::set_permissions(&tmp, fs::Permissions::from_mode(0o644)).unwrap();
            assert!(disk::get(&data, id).is_err());
            assert_eq!(fs::read(&tmp).unwrap(), b"stale");
            fs::remove_file(&tmp).unwrap();

            fs::set_permissions(&outside, fs::Permissions::from_mode(0o600)).unwrap();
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
            symlink(&outside, &target).unwrap();
            assert!(disk::get(&data, id).is_err());
            assert!(tmp.exists());
            assert!(
                fs::symlink_metadata(&target)
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
            assert_eq!(
                fs::read(&outside).unwrap(),
                serde_json::to_vec(&forged).unwrap()
            );
            fs::remove_file(&target).unwrap();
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
            loop {
                if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) } == 0 {
                    break;
                }
                if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                    return Err(());
                }
            }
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
        (|| {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&tmp)
                .map_err(|_| ())?;
            if !private(&file.metadata().map_err(|_| ())?, false) || !no_extended_acl(&file) {
                return Err(());
            }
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
            File::open(&store.dir)
                .and_then(|dir| dir.sync_all())
                .map_err(|_| ())?;
            #[cfg(test)]
            crash_at("after_sync");
            Ok(project.project())
        })()
        .map_err(|_| CreateError::Storage)
    }

    #[cfg(test)]
    fn crash_at(stage: &str) {
        if std::env::var("JAINE_PROJECT_TEST_CRASH").as_deref() == Ok(stage) {
            unsafe { libc::_exit(79) }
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
                File::open(&dir)
                    .and_then(|f| f.sync_all())
                    .map_err(|_| ArtifactError::Storage)?;
            }
        }
        File::open(&dir)
            .and_then(|f| f.sync_all())
            .map_err(|_| ArtifactError::Storage)?;
        Ok(dir)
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

    fn read_history(
        dir: &Path,
        id: Uuid,
        name: &str,
    ) -> Result<Option<Vec<Artifact>>, ArtifactError> {
        let path = artifact_file(dir, name);
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(ArtifactError::Storage),
            Ok(_) => {}
        }
        let mut file = open_private(&path, false).map_err(|_| ArtifactError::Storage)?;
        if file.metadata().map_err(|_| ArtifactError::Storage)?.len() > MAX_ARTIFACT_FILE as u64 {
            return Err(ArtifactError::Corrupt);
        }
        let mut bytes = Vec::new();
        Read::by_ref(&mut file)
            .take(MAX_ARTIFACT_FILE as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| ArtifactError::Storage)?;
        if bytes.len() > MAX_ARTIFACT_FILE {
            return Err(ArtifactError::Corrupt);
        }
        let value: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|_| ArtifactError::Corrupt)?;
        let revisions = match value.get("version").and_then(|v| v.as_u64()) {
            Some(1) if bytes.len() <= 32 * 1024 => vec![
                serde_json::from_slice::<Artifact>(&bytes).map_err(|_| ArtifactError::Corrupt)?,
            ],
            Some(2) => {
                serde_json::from_slice::<ArtifactHistory>(&bytes)
                    .map_err(|_| ArtifactError::Corrupt)?
                    .revisions
            }
            _ => return Err(ArtifactError::Corrupt),
        };
        let mut seen = std::collections::HashSet::new();
        if revisions.is_empty()
            || revisions.len() > MAX_ARTIFACT_REVISIONS
            || revisions.iter().any(|artifact| {
                artifact.version != 1
                    || artifact.project_id != id.to_string()
                    || artifact.name != name
                    || canonical_uuid(&artifact.revision).is_none()
                    || artifact.text.len() > MAX_ARTIFACT_TEXT
                    || !seen.insert(&artifact.revision)
            })
        {
            return Err(ArtifactError::Corrupt);
        }
        Ok(Some(revisions))
    }

    pub(super) fn artifact_get(
        data: &Path,
        id: Uuid,
        name: &str,
    ) -> Result<Option<Artifact>, ArtifactError> {
        let store = Store::open(data).map_err(|_| ArtifactError::Storage)?;
        let dir = artifact_dir(data, &store, id)?;
        Ok(read_history(&dir, id, name)?.and_then(|mut history| history.pop()))
    }

    pub(super) fn artifact_history(
        data: &Path,
        id: Uuid,
        name: &str,
    ) -> Result<Option<Vec<Artifact>>, ArtifactError> {
        let store = Store::open(data).map_err(|_| ArtifactError::Storage)?;
        let dir = artifact_dir(data, &store, id)?;
        read_history(&dir, id, name)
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
            let artifact = read_history(&dir, id, &name)?
                .and_then(|mut history| history.pop())
                .ok_or(ArtifactError::Storage)?;
            artifacts.push(ArtifactSummary {
                name,
                revision: artifact.revision,
            });
        }
        artifacts.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        Ok(artifacts)
    }

    pub(super) fn artifact_put(
        data: &Path,
        id: Uuid,
        name: &str,
        update: ArtifactUpdate,
    ) -> Result<Option<Artifact>, ArtifactError> {
        let store = Store::open(data).map_err(|_| ArtifactError::Storage)?;
        let dir = artifact_dir(data, &store, id)?;
        let mut history = read_history(&dir, id, name)?.unwrap_or_default();
        let matches = match history.last() {
            Some(existing) => update.revision == existing.revision,
            None => update.revision == "new",
        };
        if !matches {
            return Err(ArtifactError::Conflict);
        }
        if history.len() >= MAX_ARTIFACT_REVISIONS {
            return Err(ArtifactError::HistoryFull);
        }
        let revision = loop {
            let revision = Uuid::new_v4().to_string();
            if history.iter().all(|item| item.revision != revision) {
                break revision;
            }
        };
        let artifact = Artifact {
            version: 1,
            project_id: id.to_string(),
            name: name.to_owned(),
            revision,
            text: update.text,
        };
        history.push(artifact.clone());
        let bytes = serde_json::to_vec(&ArtifactHistory {
            version: 2,
            revisions: history,
        })
        .map_err(|_| ArtifactError::Storage)?;
        if bytes.len() > MAX_ARTIFACT_FILE {
            return Err(ArtifactError::Storage);
        }
        let tmp = dir.join(format!(".{}.new", Uuid::new_v4()));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&tmp)
            .map_err(|_| ArtifactError::Storage)?;
        if !private(&file.metadata().map_err(|_| ArtifactError::Storage)?, false)
            || !no_extended_acl(&file)
        {
            return Err(ArtifactError::Storage);
        }
        file.write_all(&bytes)
            .and_then(|_| file.sync_all())
            .map_err(|_| ArtifactError::Storage)?;
        #[cfg(test)]
        if std::env::var("JAINE_ARTIFACT_TEST_CRASH").as_deref() == Ok("before_rename") {
            unsafe { libc::_exit(79) }
        }
        fs::rename(&tmp, artifact_file(&dir, name)).map_err(|_| ArtifactError::Storage)?;
        #[cfg(test)]
        if std::env::var("JAINE_ARTIFACT_TEST_CRASH").as_deref() == Ok("after_rename") {
            unsafe { libc::_exit(79) }
        }
        #[cfg(test)]
        if std::env::var("JAINE_ARTIFACT_TEST_FAIL_SYNC").as_deref() == Ok("1") {
            return Err(ArtifactError::Storage);
        }
        File::open(&dir)
            .and_then(|f| f.sync_all())
            .map_err(|_| ArtifactError::Storage)?;
        #[cfg(test)]
        if std::env::var("JAINE_ARTIFACT_TEST_CRASH").as_deref() == Ok("after_sync") {
            unsafe { libc::_exit(79) }
        }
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

#[cfg(not(unix))]
mod disk {
    use super::*;
    use std::path::Path;
    pub(super) fn create(
        _: &Path,
        _: Definition,
        _: Option<String>,
    ) -> Result<Project, CreateError> {
        Err(CreateError::Storage)
    }
    pub(super) fn get(_: &Path, _: Uuid) -> Result<Option<Project>, GetError> {
        Err(GetError::Storage)
    }
    pub(super) fn list(_: &Path) -> Result<Vec<Project>, GetError> {
        Err(GetError::Storage)
    }
    pub(super) fn artifact_get(
        _: &Path,
        _: Uuid,
        _: &str,
    ) -> Result<Option<Artifact>, ArtifactError> {
        Err(ArtifactError::Storage)
    }
    pub(super) fn artifact_list(_: &Path, _: Uuid) -> Result<Vec<ArtifactSummary>, ArtifactError> {
        Err(ArtifactError::Storage)
    }
    pub(super) fn artifact_history(
        _: &Path,
        _: Uuid,
        _: &str,
    ) -> Result<Option<Vec<Artifact>>, ArtifactError> {
        Err(ArtifactError::Storage)
    }
    pub(super) fn artifact_put(
        _: &Path,
        _: Uuid,
        _: &str,
        _: ArtifactUpdate,
    ) -> Result<Option<Artifact>, ArtifactError> {
        Err(ArtifactError::Storage)
    }
}
