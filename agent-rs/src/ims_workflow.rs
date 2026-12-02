use axum::{
    body::Bytes,
    extract::{Path as ApiPath, Query, State, rejection::QueryRejection},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Json, Response},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, sync::Arc};
use uuid::Uuid;

use crate::{AppState, auth_ok, projects};

const MAX_SOURCE_REFS: usize = 64;
const MAX_RUN_PAGE: usize = 100;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum WorkflowPhase {
    G0,
    G1,
    Handoff,
    G2,
    Pilot,
    Expansion,
    L0,
    #[serde(rename = "q4_q5")]
    Q4Q5,
    Acceptance,
}

fn valid_artifact_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphanumeric())
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || b".-_".contains(&byte))
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum WorkflowStatus {
    InProgress,
    WaitingForUser,
    NeedsCorrection,
    Blocked,
    Complete,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum WorkflowGate {
    G0,
    G1,
    G2,
    G3,
    Q4,
    Q5,
    Delivery,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum DecisionActor {
    Consultant,
    BusinessSpecialist,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum DecisionOutcome {
    Accepted,
    Rejected,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct GateEvidenceRef {
    gate: WorkflowGate,
    artifact_name: String,
    artifact_revision: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct GateDecision {
    id: String,
    gate: WorkflowGate,
    actor: DecisionActor,
    outcome: DecisionOutcome,
    decided_at_ms: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct GeneratedModelRef {
    repository_id: String,
    model_id: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SourceSnapshot {
    source_id: String,
    sha256: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RunRecord {
    version: u8,
    id: String,
    project_id: String,
    created_at_ms: u64,
    plan: SourceSnapshot,
    source_baseline: Vec<SourceSnapshot>,
    baseline_sha256: String,
    target_repository_id: Option<String>,
    phase: WorkflowPhase,
    status: WorkflowStatus,
    gate_evidence: Vec<GateEvidenceRef>,
    decisions: Vec<GateDecision>,
    generated_models: Vec<GeneratedModelRef>,
}

impl RunRecord {
    fn new(
        project_id: Uuid,
        run_id: Uuid,
        plan: SourceSnapshot,
        mut source_baseline: Vec<SourceSnapshot>,
        target_repository_id: Option<String>,
    ) -> Result<Self, RunError> {
        source_baseline.sort_by(|left, right| left.source_id.cmp(&right.source_id));
        let baseline_sha256 = baseline_digest(&plan, &source_baseline)?;
        let created_at_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| RunError::Storage)?
            .as_millis()
            .try_into()
            .map_err(|_| RunError::Storage)?;
        Ok(Self {
            version: 1,
            id: run_id.to_string(),
            project_id: project_id.to_string(),
            created_at_ms,
            plan,
            source_baseline,
            baseline_sha256,
            target_repository_id,
            phase: WorkflowPhase::G0,
            status: WorkflowStatus::InProgress,
            gate_evidence: Vec::new(),
            decisions: Vec::new(),
            generated_models: Vec::new(),
        })
    }

    fn valid(&self, project_id: Uuid, run_id: Uuid) -> bool {
        let mut ids = BTreeSet::new();
        let references_valid = self
            .source_baseline
            .iter()
            .all(|source| valid_source_snapshot(source) && ids.insert(source.source_id.clone()));
        self.version == 1
            && self.id == run_id.to_string()
            && self.project_id == project_id.to_string()
            && self.created_at_ms > 0
            && valid_source_snapshot(&self.plan)
            && ids.insert(self.plan.source_id.clone())
            && references_valid
            && self.source_baseline.len() <= MAX_SOURCE_REFS
            && self
                .source_baseline
                .windows(2)
                .all(|pair| pair[0].source_id < pair[1].source_id)
            && self
                .target_repository_id
                .as_deref()
                .is_none_or(|value| canonical_uuid(value).is_some())
            && self.gate_evidence.len() <= 64
            && self.gate_evidence.iter().all(|evidence| {
                valid_artifact_name(&evidence.artifact_name)
                    && canonical_uuid(&evidence.artifact_revision).is_some()
            })
            && self.decisions.len() <= 64
            && self.decisions.iter().all(|decision| {
                canonical_uuid(&decision.id).is_some() && decision.decided_at_ms > 0
            })
            && self.generated_models.len() <= 128
            && self.generated_models.iter().all(|model| {
                canonical_uuid(&model.repository_id).is_some()
                    && canonical_uuid(&model.model_id).is_some()
                    && self
                        .target_repository_id
                        .as_deref()
                        .is_none_or(|repository| repository == model.repository_id)
            })
            && baseline_digest(&self.plan, &self.source_baseline)
                .is_ok_and(|digest| digest == self.baseline_sha256)
    }

    fn same_request(&self, other: &Self) -> bool {
        self.id == other.id
            && self.project_id == other.project_id
            && self.plan == other.plan
            && self.source_baseline == other.source_baseline
            && self.baseline_sha256 == other.baseline_sha256
            && self.target_repository_id == other.target_repository_id
    }

    fn summary(&self) -> RunSummary {
        RunSummary {
            id: self.id.clone(),
            project_id: self.project_id.clone(),
            created_at_ms: self.created_at_ms,
            plan_source_id: self.plan.source_id.clone(),
            source_count: self.source_baseline.len(),
            baseline_sha256: self.baseline_sha256.clone(),
            target_repository_id: self.target_repository_id.clone(),
            phase: self.phase.clone(),
            status: self.status.clone(),
        }
    }
}

fn valid_source_snapshot(source: &SourceSnapshot) -> bool {
    canonical_uuid(&source.source_id).is_some()
        && source.sha256.len() == 64
        && source.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
        && source.sha256.bytes().all(|byte| !byte.is_ascii_uppercase())
}

fn baseline_digest(
    plan: &SourceSnapshot,
    source_baseline: &[SourceSnapshot],
) -> Result<String, RunError> {
    let bytes = serde_json::to_vec(&(plan, source_baseline)).map_err(|_| RunError::Storage)?;
    let mut digest = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        use std::fmt::Write as _;
        write!(&mut digest, "{byte:02x}").map_err(|_| RunError::Storage)?;
    }
    Ok(digest)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct CreateRun {
    run_id: String,
    plan_source_id: String,
    #[serde(default)]
    source_ids: Vec<String>,
    target_repository_id: Option<String>,
}

impl CreateRun {
    fn valid(&self) -> bool {
        canonical_uuid(&self.run_id).is_some()
            && canonical_uuid(&self.plan_source_id).is_some()
            && self.source_ids.len() <= MAX_SOURCE_REFS
            && self
                .source_ids
                .iter()
                .all(|source_id| canonical_uuid(source_id).is_some())
            && self.source_ids.iter().collect::<BTreeSet<_>>().len() == self.source_ids.len()
            && !self.source_ids.contains(&self.plan_source_id)
            && self
                .target_repository_id
                .as_deref()
                .is_none_or(|id| canonical_uuid(id).is_some())
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RunPageQuery {
    after: Option<String>,
    limit: Option<usize>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RunSummary {
    id: String,
    project_id: String,
    created_at_ms: u64,
    plan_source_id: String,
    source_count: usize,
    baseline_sha256: String,
    target_repository_id: Option<String>,
    phase: WorkflowPhase,
    status: WorkflowStatus,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RunPage {
    runs: Vec<RunSummary>,
    next_cursor: Option<String>,
}

#[derive(Debug)]
enum RunError {
    ProjectNotFound,
    SourceNotFound,
    Conflict,
    Limit,
    Corrupt,
    Storage,
}

fn canonical_uuid(value: &str) -> Option<Uuid> {
    Uuid::parse_str(value)
        .ok()
        .filter(|id| id.to_string() == value)
}

fn authorized(headers: &HeaderMap, state: &AppState) -> bool {
    auth_ok(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok()),
        &state.config.agent_token,
    )
}

fn response(status: StatusCode, value: serde_json::Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(value)).into_response()
}

fn project_error(project: projects::ProjectLookup) -> Result<(), RunError> {
    match project {
        projects::ProjectLookup::Found => Ok(()),
        projects::ProjectLookup::NotFound => Err(RunError::ProjectNotFound),
        projects::ProjectLookup::Corrupt => Err(RunError::Corrupt),
        projects::ProjectLookup::Unavailable => Err(RunError::Storage),
    }
}

fn run_error(error: RunError) -> Response {
    match error {
        RunError::ProjectNotFound => {
            response(StatusCode::NOT_FOUND, json!({"error": "Project not found"}))
        }
        RunError::SourceNotFound => response(
            StatusCode::NOT_FOUND,
            json!({"error": "Run baseline contains a missing source"}),
        ),
        RunError::Conflict => response(
            StatusCode::CONFLICT,
            json!({"error": "Run ID already exists with a different baseline"}),
        ),
        RunError::Limit => response(
            StatusCode::CONFLICT,
            json!({"error": "Project run limit reached"}),
        ),
        RunError::Corrupt => response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Run or project data is corrupt"}),
        ),
        RunError::Storage => response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Run storage failed; write outcome may be unknown"}),
        ),
    }
}

pub async fn create_run(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath(project_id): ApiPath<String>,
    body: Bytes,
) -> Response {
    if !authorized(&headers, &state) {
        return response(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let Some(project_id) = canonical_uuid(&project_id) else {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid project ID"}),
        );
    };
    let body: CreateRun = match serde_json::from_slice::<CreateRun>(&body) {
        Ok(body) if body.valid() => body,
        _ => return response(StatusCode::BAD_REQUEST, json!({"error": "Invalid run"})),
    };
    let Some(data) = state.project_data.clone() else {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage unavailable"}),
        );
    };
    let outcome = tokio::task::spawn_blocking(move || {
        project_error(projects::lookup(&data, project_id))?;
        let plan_id = canonical_uuid(&body.plan_source_id).ok_or(RunError::Storage)?;
        let plan_hash = projects::source_digest_for_run(&data, project_id, plan_id)
            .map_err(source_error)?
            .ok_or(RunError::SourceNotFound)?;
        let plan = SourceSnapshot {
            source_id: plan_id.to_string(),
            sha256: plan_hash,
        };
        let mut source_baseline = Vec::with_capacity(body.source_ids.len());
        for source_id in &body.source_ids {
            let source_id = canonical_uuid(source_id).ok_or(RunError::Storage)?;
            let sha256 = projects::source_digest_for_run(&data, project_id, source_id)
                .map_err(source_error)?
                .ok_or(RunError::SourceNotFound)?;
            source_baseline.push(SourceSnapshot {
                source_id: source_id.to_string(),
                sha256,
            });
        }
        let run_id = canonical_uuid(&body.run_id).ok_or(RunError::Storage)?;
        let run = RunRecord::new(
            project_id,
            run_id,
            plan,
            source_baseline,
            body.target_repository_id,
        )?;
        disk::create(&data, project_id, run)
    })
    .await;
    match outcome {
        Ok(Ok((run, created))) => response(
            if created {
                StatusCode::CREATED
            } else {
                StatusCode::OK
            },
            json!(run),
        ),
        Ok(Err(error)) => run_error(error),
        Err(_) => run_error(RunError::Storage),
    }
}

fn source_error(error: projects::SourceDigestError) -> RunError {
    match error {
        projects::SourceDigestError::ProjectNotFound => RunError::ProjectNotFound,
        projects::SourceDigestError::Corrupt => RunError::Corrupt,
        projects::SourceDigestError::Storage => RunError::Storage,
    }
}

pub async fn list_runs(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath(project_id): ApiPath<String>,
    query: Result<Query<RunPageQuery>, QueryRejection>,
) -> Response {
    if !authorized(&headers, &state) {
        return response(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let Some(project_id) = canonical_uuid(&project_id) else {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid project ID"}),
        );
    };
    let Ok(Query(query)) = query else {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid run page query"}),
        );
    };
    let limit = query.limit.unwrap_or(50);
    if limit == 0
        || limit > MAX_RUN_PAGE
        || query
            .after
            .as_deref()
            .is_some_and(|id| canonical_uuid(id).is_none())
    {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid run page query"}),
        );
    }
    let Some(data) = state.project_data.clone() else {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage unavailable"}),
        );
    };
    let outcome = tokio::task::spawn_blocking(move || {
        project_error(projects::lookup(&data, project_id))?;
        disk::list(&data, project_id, query.after.as_deref(), limit)
    })
    .await;
    match outcome {
        Ok(Ok(page)) => response(StatusCode::OK, json!(page)),
        Ok(Err(error)) => run_error(error),
        Err(_) => run_error(RunError::Storage),
    }
}

pub async fn get_run(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath((project_id, run_id)): ApiPath<(String, String)>,
) -> Response {
    if !authorized(&headers, &state) {
        return response(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let (Some(project_id), Some(run_id)) = (canonical_uuid(&project_id), canonical_uuid(&run_id))
    else {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid project or run ID"}),
        );
    };
    let Some(data) = state.project_data.clone() else {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage unavailable"}),
        );
    };
    let outcome = tokio::task::spawn_blocking(move || {
        project_error(projects::lookup(&data, project_id))?;
        disk::get(&data, project_id, run_id)
    })
    .await;
    match outcome {
        Ok(Ok(Some(run))) => response(StatusCode::OK, json!(run)),
        Ok(Ok(None)) => response(StatusCode::NOT_FOUND, json!({"error": "Run not found"})),
        Ok(Err(error)) => run_error(error),
        Err(_) => run_error(RunError::Storage),
    }
}

#[cfg(unix)]
mod disk {
    use super::*;
    use crate::session_disk::{
        create_parents, no_extended_acl, open_private, private, private_dir,
    };
    use std::{
        fs::{self, File, OpenOptions},
        io::{Read, Write},
        os::{
            fd::AsRawFd,
            unix::fs::{MetadataExt, OpenOptionsExt},
        },
        path::{Path, PathBuf},
    };

    const MAX_RUN_BYTES: u64 = 64 * 1024;
    const MAX_RUNS_PER_PROJECT: usize = 1000;

    struct Store {
        dir: PathBuf,
        _lock: File,
    }

    impl Store {
        fn open(data: &Path, project_id: Uuid, create: bool) -> Result<Option<Self>, RunError> {
            let root = data.join("ims-workflows");
            let dir = root.join(project_id.to_string());
            if create {
                create_parents(data.parent().ok_or(RunError::Storage)?)
                    .map_err(|_| RunError::Storage)?;
                private_dir(data).map_err(|_| RunError::Storage)?;
                private_dir(&root).map_err(|_| RunError::Storage)?;
                private_dir(&dir).map_err(|_| RunError::Storage)?;
            } else {
                for path in [data, root.as_path(), dir.as_path()] {
                    if !checked_private_dir(path)? {
                        return Ok(None);
                    }
                }
            }
            let lock = open_private(&dir.join("lock"), create).map_err(|_| RunError::Storage)?;
            loop {
                if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) } == 0 {
                    break;
                }
                if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                    return Err(RunError::Storage);
                }
            }
            let store = Self { dir, _lock: lock };
            store.recover(project_id)?;
            Ok(Some(store))
        }

        fn recover(&self, project_id: Uuid) -> Result<(), RunError> {
            for entry in fs::read_dir(&self.dir).map_err(|_| RunError::Storage)? {
                let entry = entry.map_err(|_| RunError::Storage)?;
                let name = entry.file_name();
                let name = name.to_str().ok_or(RunError::Corrupt)?;
                if name == "lock" {
                    continue;
                }
                if let Some(raw_id) = name.strip_prefix('.').and_then(|s| s.strip_suffix(".new")) {
                    let Some(run_id) = canonical_uuid(raw_id) else {
                        return Err(RunError::Corrupt);
                    };
                    recover_temporary(&entry.path(), &self.dir.join(format!("{run_id}.json")))?;
                } else if let Some(raw_id) = name.strip_suffix(".json") {
                    let Some(run_id) = canonical_uuid(raw_id) else {
                        return Err(RunError::Corrupt);
                    };
                    read_run(&self.dir, project_id, run_id)?.ok_or(RunError::Corrupt)?;
                } else {
                    return Err(RunError::Corrupt);
                }
            }
            File::open(&self.dir)
                .and_then(|dir| dir.sync_all())
                .map_err(|_| RunError::Storage)
        }
    }

    fn checked_private_dir(path: &Path) -> Result<bool, RunError> {
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(_) => return Err(RunError::Storage),
        };
        if !private(&metadata, true) {
            return Err(RunError::Storage);
        }
        let dir = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
            .open(path)
            .map_err(|_| RunError::Storage)?;
        if !no_extended_acl(&dir) {
            return Err(RunError::Storage);
        }
        Ok(true)
    }

    fn recover_temporary(path: &Path, target: &Path) -> Result<(), RunError> {
        let mut file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .map_err(|_| RunError::Storage)?;
        let metadata = file.metadata().map_err(|_| RunError::Storage)?;
        if !metadata.is_file()
            || metadata.uid() != unsafe { libc::geteuid() }
            || metadata.mode() & 0o077 != 0
            || !(1..=2).contains(&metadata.nlink())
            || !no_extended_acl(&file)
        {
            return Err(RunError::Storage);
        }
        if metadata.nlink() == 2 {
            let target_file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(target)
                .map_err(|_| RunError::Storage)?;
            let target_metadata = target_file.metadata().map_err(|_| RunError::Storage)?;
            if target_metadata.nlink() != 2
                || target_metadata.dev() != metadata.dev()
                || target_metadata.ino() != metadata.ino()
            {
                return Err(RunError::Storage);
            }
            let mut bytes = Vec::new();
            Read::by_ref(&mut file)
                .take(MAX_RUN_BYTES + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| RunError::Storage)?;
            if bytes.len() as u64 > MAX_RUN_BYTES {
                return Err(RunError::Corrupt);
            }
            serde_json::from_slice::<RunRecord>(&bytes).map_err(|_| RunError::Corrupt)?;
        }
        fs::remove_file(path).map_err(|_| RunError::Storage)?;
        File::open(path.parent().ok_or(RunError::Storage)?)
            .and_then(|dir| dir.sync_all())
            .map_err(|_| RunError::Storage)
    }

    fn read_run(dir: &Path, project_id: Uuid, run_id: Uuid) -> Result<Option<RunRecord>, RunError> {
        let path = dir.join(format!("{run_id}.json"));
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(RunError::Storage),
            Ok(_) => {}
        }
        let mut file = open_private(&path, false).map_err(|_| RunError::Storage)?;
        if file.metadata().map_err(|_| RunError::Storage)?.len() > MAX_RUN_BYTES {
            return Err(RunError::Corrupt);
        }
        let mut bytes = Vec::new();
        Read::by_ref(&mut file)
            .take(MAX_RUN_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| RunError::Storage)?;
        if bytes.len() as u64 > MAX_RUN_BYTES {
            return Err(RunError::Corrupt);
        }
        let run: RunRecord = serde_json::from_slice(&bytes).map_err(|_| RunError::Corrupt)?;
        if !run.valid(project_id, run_id) {
            return Err(RunError::Corrupt);
        }
        Ok(Some(run))
    }

    pub(super) fn create(
        data: &Path,
        project_id: Uuid,
        run: RunRecord,
    ) -> Result<(RunRecord, bool), RunError> {
        let store = Store::open(data, project_id, true)?.ok_or(RunError::Storage)?;
        if let Some(existing) = read_run(
            &store.dir,
            project_id,
            Uuid::parse_str(&run.id).map_err(|_| RunError::Storage)?,
        )? {
            return if existing.same_request(&run) {
                Ok((existing, false))
            } else {
                Err(RunError::Conflict)
            };
        }
        let mut run_count = 0;
        for entry in fs::read_dir(&store.dir).map_err(|_| RunError::Storage)? {
            let entry = entry.map_err(|_| RunError::Storage)?;
            if entry.file_name() != "lock" {
                run_count += 1;
            }
        }
        if run_count >= MAX_RUNS_PER_PROJECT {
            return Err(RunError::Limit);
        }
        let bytes = serde_json::to_vec(&run).map_err(|_| RunError::Storage)?;
        if bytes.len() as u64 > MAX_RUN_BYTES {
            return Err(RunError::Limit);
        }
        let run_id = Uuid::parse_str(&run.id).map_err(|_| RunError::Storage)?;
        let temporary = store.dir.join(format!(".{run_id}.new"));
        let target = store.dir.join(format!("{run_id}.json"));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&temporary)
            .map_err(|_| RunError::Storage)?;
        if !private(&file.metadata().map_err(|_| RunError::Storage)?, false)
            || !no_extended_acl(&file)
        {
            return Err(RunError::Storage);
        }
        file.write_all(&bytes)
            .and_then(|_| file.sync_all())
            .map_err(|_| RunError::Storage)?;
        fs::hard_link(&temporary, &target).map_err(|_| RunError::Storage)?;
        fs::remove_file(&temporary).map_err(|_| RunError::Storage)?;
        File::open(&store.dir)
            .and_then(|dir| dir.sync_all())
            .map_err(|_| RunError::Storage)?;
        Ok((run, true))
    }

    pub(super) fn list(
        data: &Path,
        project_id: Uuid,
        after: Option<&str>,
        limit: usize,
    ) -> Result<RunPage, RunError> {
        let Some(store) = Store::open(data, project_id, false)? else {
            return Ok(RunPage {
                runs: Vec::new(),
                next_cursor: None,
            });
        };
        let mut ids = BTreeSet::new();
        for entry in fs::read_dir(&store.dir).map_err(|_| RunError::Storage)? {
            let entry = entry.map_err(|_| RunError::Storage)?;
            let name = entry.file_name();
            let name = name.to_str().ok_or(RunError::Corrupt)?;
            if name == "lock" {
                continue;
            }
            let Some(raw_id) = name.strip_suffix(".json") else {
                return Err(RunError::Corrupt);
            };
            let Some(id) = canonical_uuid(raw_id) else {
                return Err(RunError::Corrupt);
            };
            if after.is_none_or(|cursor| id.to_string().as_str() > cursor) {
                ids.insert(id);
                if ids.len() > limit + 1 {
                    ids.pop_last();
                }
            }
        }
        let more = ids.len() > limit;
        if more {
            ids.pop_last();
        }
        let mut runs = Vec::with_capacity(ids.len());
        for id in ids {
            let run = read_run(&store.dir, project_id, id)?.ok_or(RunError::Corrupt)?;
            runs.push(run.summary());
        }
        let next_cursor = if more {
            runs.last().map(|run| run.id.clone())
        } else {
            None
        };
        Ok(RunPage { runs, next_cursor })
    }

    pub(super) fn get(
        data: &Path,
        project_id: Uuid,
        run_id: Uuid,
    ) -> Result<Option<RunRecord>, RunError> {
        let Some(store) = Store::open(data, project_id, false)? else {
            return Ok(None);
        };
        read_run(&store.dir, project_id, run_id)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{fs, path::PathBuf};

        fn temp() -> (PathBuf, PathBuf, Uuid, RunRecord) {
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join(format!("ims-runs-{}", Uuid::new_v4()));
            fs::create_dir_all(&root).unwrap();
            let data = root.join("Data");
            let project_id = Uuid::new_v4();
            let plan = SourceSnapshot {
                source_id: Uuid::new_v4().to_string(),
                sha256: "a".repeat(64),
            };
            let run = RunRecord::new(project_id, Uuid::new_v4(), plan, Vec::new(), None).unwrap();
            (root, data, project_id, run)
        }

        #[test]
        fn run_identity_is_idempotent_and_read_only() {
            let (root, data, project_id, run) = temp();
            let run_id = Uuid::parse_str(&run.id).unwrap();
            let (created, first) = create(&data, project_id, run.clone()).unwrap();
            assert!(first);
            assert_eq!(created, run);
            let (existing, second) = create(&data, project_id, run.clone()).unwrap();
            assert!(!second);
            assert_eq!(existing, run);
            assert_eq!(get(&data, project_id, run_id).unwrap(), Some(run.clone()));
            assert_eq!(get(&data, project_id, run_id).unwrap(), Some(run));
            fs::remove_dir_all(root).unwrap();
        }

        #[test]
        fn corrupt_run_and_wrong_project_fail_closed() {
            let (root, data, project_id, run) = temp();
            let run_id = Uuid::parse_str(&run.id).unwrap();
            create(&data, project_id, run).unwrap();
            let wrong_project = Uuid::new_v4();
            assert_eq!(get(&data, wrong_project, run_id).unwrap(), None);
            fs::write(
                data.join("ims-workflows")
                    .join(project_id.to_string())
                    .join(format!("{run_id}.json")),
                b"not-json",
            )
            .unwrap();
            assert!(matches!(
                get(&data, project_id, run_id),
                Err(RunError::Corrupt)
            ));
            fs::remove_dir_all(root).unwrap();
        }
    }
}

#[cfg(not(unix))]
mod disk {
    use super::*;
    use std::path::Path;

    pub(super) fn create(_: &Path, _: Uuid, _: RunRecord) -> Result<(RunRecord, bool), RunError> {
        Err(RunError::Storage)
    }

    pub(super) fn list(_: &Path, _: Uuid, _: Option<&str>, _: usize) -> Result<RunPage, RunError> {
        Err(RunError::Storage)
    }

    pub(super) fn get(_: &Path, _: Uuid, _: Uuid) -> Result<Option<RunRecord>, RunError> {
        Err(RunError::Storage)
    }
}
