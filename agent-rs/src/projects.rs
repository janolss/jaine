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

#[derive(Debug)]
enum GetError {
    Storage,
    Corrupt,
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
    match tokio::task::spawn_blocking(move || disk::create(&data, definition)).await {
        Ok(Ok(project)) => response(StatusCode::CREATED, json!(project)),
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
                let project: Project = serde_json::from_slice(&bytes).map_err(|_| ())?;
                let id = Uuid::parse_str(&project.id).map_err(|_| ())?;
                if id.to_string() != project.id
                    || project.version != 1
                    || !project.definition.valid()
                {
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
                _ => panic!("unknown mode"),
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

    pub(super) fn create(data: &Path, definition: Definition) -> Result<Project, ()> {
        let store = Store::open(data)?;
        let id = Uuid::new_v4();
        let project = Project {
            version: 1,
            id: id.to_string(),
            definition,
        };
        let bytes = serde_json::to_vec(&project).map_err(|_| ())?;
        if bytes.len() as u64 > MAX_FILE {
            return Err(());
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
            File::open(&store.dir)
                .and_then(|dir| dir.sync_all())
                .map_err(|_| ())?;
            Ok(project)
        })()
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
        read_project(&path, id).map(Some)
    }

    fn read_project(path: &Path, id: Uuid) -> Result<Project, GetError> {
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
        let project: Project = serde_json::from_slice(&bytes).map_err(|_| GetError::Corrupt)?;
        if project.version != 1 || project.id != id.to_string() || !project.definition.valid() {
            return Err(GetError::Corrupt);
        }
        Ok(project)
    }

    pub(super) fn list(data: &Path) -> Result<Vec<Project>, GetError> {
        let store = Store::open(data).map_err(|_| GetError::Storage)?;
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
        projects.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        Ok(projects)
    }
}

#[cfg(not(unix))]
mod disk {
    use super::*;
    use std::path::Path;
    pub(super) fn create(_: &Path, _: Definition) -> Result<Project, ()> {
        Err(())
    }
    pub(super) fn get(_: &Path, _: Uuid) -> Result<Option<Project>, GetError> {
        Err(GetError::Storage)
    }
    pub(super) fn list(_: &Path) -> Result<Vec<Project>, GetError> {
        Err(GetError::Storage)
    }
}
