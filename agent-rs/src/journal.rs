//! A durable record of the user's decisions about changes to 2c8.
//!
//! One JSON object per line in a private file. Argument content is not stored, only
//! its digest and the identifiers of the objects the call points at.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub(crate) const FILE_NAME: &str = "approvals.jsonl";

#[derive(Debug, Clone)]
pub(crate) struct Journal(Target);

#[derive(Debug, Clone)]
enum Target {
    /// The user data directory. Without one nothing can be recorded.
    Directory(Option<PathBuf>),
    #[cfg(test)]
    Discard,
}

impl Journal {
    pub fn in_directory(data: Option<PathBuf>) -> Self {
        Self(Target::Directory(data))
    }

    #[cfg(test)]
    pub fn discard() -> Self {
        Self(Target::Discard)
    }

    /// Appends one entry and returns once it is on disk. On failure the file is
    /// left as it was, as far as the file system allows.
    pub async fn append(&self, mut entry: Map<String, Value>) -> Result<(), String> {
        let data = match &self.0 {
            Target::Directory(data) => data.clone().ok_or("no user data directory")?,
            #[cfg(test)]
            Target::Discard => return Ok(()),
        };
        let seconds = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| "system clock is before 1970")?
            .as_secs();
        entry.insert("version".into(), 1.into());
        entry.insert("time".into(), seconds.into());
        let mut line = Value::Object(entry).to_string();
        line.push('\n');
        // Syncing a file can take long enough to stall other requests.
        tokio::task::spawn_blocking(move || {
            let path = data.join(FILE_NAME);
            write_line(&data, &path, line.as_bytes())
                .map_err(|error| format!("approval journal {}: {error}", path.display()))
        })
        .await
        .map_err(|_| "the approval journal writer stopped")?
    }
}

fn write_line(data: &Path, path: &Path, line: &[u8]) -> Result<(), String> {
    use crate::platform::private_fs::{
        LockMode, create_parents, lock_exclusive, open_private_append, private_dir, sync_dir,
    };
    use std::io::{Read, Seek, SeekFrom, Write};

    let parent = data.parent().ok_or("invalid user data directory")?;
    create_parents(parent)?;
    private_dir(data)?;
    let file = open_private_append(path)?;
    // Held until the file is closed, so several agents can share the journal.
    let lock = lock_exclusive(file, LockMode::Wait)?;
    let mut file = lock.file();
    let length = file
        .metadata()
        .map_err(|_| "cannot inspect the file")?
        .len();
    let mut bytes = Vec::with_capacity(line.len() + 1);
    if length > 0 {
        let mut last = [0];
        file.seek(SeekFrom::Start(length - 1))
            .and_then(|_| file.read_exact(&mut last))
            .map_err(|_| "cannot read the file")?;
        // An interrupted earlier write must not swallow this entry.
        if last != *b"\n" {
            bytes.push(b'\n');
        }
    }
    bytes.extend_from_slice(line);
    let written = file
        .write_all(&bytes)
        .and_then(|()| file.sync_data())
        .and_then(|()| {
            // A new file also needs its directory entry on disk.
            if length == 0 { sync_dir(data) } else { Ok(()) }
        });
    if written.is_err() {
        // An entry that may not last must not stay and claim an approval.
        let _ = file.set_len(length).and_then(|()| file.sync_data());
        return Err("cannot write the file".into());
    }
    Ok(())
}

/// SHA-256 of the arguments as compact JSON with every object's keys sorted, so
/// equal arguments get the same digest whatever order the model sent them in.
pub(crate) fn digest(arguments: &Value) -> String {
    Sha256::digest(sorted(arguments).to_string().as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn sorted(value: &Value) -> Value {
    match value {
        Value::Object(entries) => {
            let ordered: BTreeMap<_, _> = entries.iter().collect();
            Value::Object(
                ordered
                    .into_iter()
                    .map(|(name, value)| (name.clone(), sorted(value)))
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

/// The UUIDs found under `...Id`, `...Ids` and `reuseHints`, at any depth except
/// inside `body`, listed per argument name. Free text is never copied.
pub(crate) fn targets(arguments: &Value) -> Map<String, Value> {
    let mut found = BTreeMap::new();
    collect_targets(arguments, &mut found);
    found
        .into_iter()
        .map(|(name, ids)| (name, ids.into_iter().collect::<Vec<_>>().into()))
        .collect()
}

fn collect_targets(value: &Value, found: &mut BTreeMap<String, BTreeSet<String>>) {
    match value {
        Value::Object(entries) => {
            for (name, value) in entries {
                if name == "body" {
                    continue;
                }
                let values: Vec<&Value> = if name.ends_with("Id") {
                    vec![value]
                } else if name.ends_with("Ids") {
                    value.as_array().into_iter().flatten().collect()
                } else if name == "reuseHints" {
                    // Maps a title to a symbol identifier.
                    value
                        .as_object()
                        .into_iter()
                        .flat_map(|hints| hints.values())
                        .collect()
                } else {
                    vec![]
                };
                for id in values.into_iter().filter_map(Value::as_str) {
                    if Uuid::parse_str(id).is_ok() {
                        found.entry(name.clone()).or_default().insert(id.into());
                    }
                }
                collect_targets(value, found);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| collect_targets(item, found)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Directory(PathBuf);

    impl Directory {
        fn new() -> Self {
            let path = std::env::temp_dir()
                .canonicalize()
                .unwrap()
                .join(format!("jaine-journal-{}", Uuid::new_v4()));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn entry(tool: &str) -> Map<String, Value> {
        Map::from_iter([("tool".to_string(), json!(tool))])
    }

    #[tokio::test]
    #[cfg_attr(windows, ignore = "W-A: needs the Windows private_fs implementation")]
    async fn entries_are_appended_to_a_private_file() {
        let root = Directory::new();
        let data = root.0.join("Data");
        let journal = Journal::in_directory(Some(data.clone()));
        journal.append(entry("first")).await.unwrap();
        journal.append(entry("second")).await.unwrap();
        let file = data.join(FILE_NAME);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        assert!(crate::platform::private_fs::is_private_file(
            &std::fs::File::open(&file).unwrap()
        ));
        let lines: Vec<Value> = std::fs::read_to_string(&file)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1]["tool"], "second");
        assert_eq!(lines[1]["version"], 1);
        assert!(lines[1]["time"].as_u64().unwrap() > 1_700_000_000);
    }

    #[tokio::test]
    #[cfg_attr(windows, ignore = "W-A: needs the Windows private_fs implementation")]
    async fn an_interrupted_write_does_not_swallow_the_next_entry() {
        let root = Directory::new();
        let data = root.0.join("Data");
        let journal = Journal::in_directory(Some(data.clone()));
        journal.append(entry("first")).await.unwrap();
        let file = data.join(FILE_NAME);
        let mut text = std::fs::read_to_string(&file).unwrap();
        text.push_str("{\"tool\":\"cut");
        std::fs::write(&file, text).unwrap();
        journal.append(entry("second")).await.unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        let last: Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
        assert_eq!(last["tool"], "second");
        assert_eq!(text.lines().count(), 3);
    }

    #[tokio::test]
    #[cfg_attr(windows, ignore = "W-A: needs the Windows private_fs implementation")]
    async fn an_unsafe_or_missing_location_is_refused() {
        assert!(
            Journal::in_directory(None)
                .append(entry("x"))
                .await
                .is_err()
        );
        let root = Directory::new();
        let data = root.0.join("Data");
        let journal = Journal::in_directory(Some(data.clone()));
        journal.append(entry("x")).await.unwrap();
        let file = data.join(FILE_NAME);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        #[cfg(windows)]
        {
            // Unrun: grants "Everyone" read access, which a private file must not have.
            let status = std::process::Command::new("icacls")
                .arg(&file)
                .args(["/grant", "*S-1-1-0:(R)"])
                .status()
                .unwrap();
            assert!(status.success());
        }
        let error = journal.append(entry("x")).await.unwrap_err();
        assert!(error.contains(FILE_NAME), "{error}");
        std::fs::remove_file(&file).unwrap();
        let elsewhere = root.0.join("elsewhere");
        std::fs::write(&elsewhere, "").unwrap();
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&elsewhere, &file).is_ok();
        // Unrun: creating symbolic links on Windows needs a privilege that may be missing.
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_file(&elsewhere, &file).is_ok();
        if linked {
            assert!(journal.append(entry("x")).await.is_err());
        }
        assert_eq!(std::fs::read_to_string(elsewhere).unwrap(), "");
    }

    #[test]
    fn the_digest_ignores_key_order() {
        let first: Value = serde_json::from_str(r#"{"a":1,"b":{"c":2,"d":3}}"#).unwrap();
        let second: Value = serde_json::from_str(r#"{"b":{"d":3,"c":2},"a":1}"#).unwrap();
        assert_eq!(digest(&first), digest(&second));
        assert_eq!(digest(&first).len(), 64);
        assert_ne!(digest(&first), digest(&json!({})));
    }

    #[test]
    fn only_identifiers_are_copied_from_the_arguments() {
        let id = "11111111-1111-4111-8111-111111111111";
        let other = "22222222-2222-4222-8222-222222222222";
        let arguments = json!({
            "repositoryId": id, "detailModelIds": [id], "modelId": "secret text",
            "symbolIds": [id, "free text"], "title": id, "body": {"modelId": id},
            "items": [{"symbolId": other}, {"symbolId": id}, {"symbolId": other}],
            "proposal": {"reuseHints": {"private title": other}},
        });
        assert_eq!(
            Value::Object(targets(&arguments)),
            json!({
                "repositoryId": [id], "detailModelIds": [id], "symbolIds": [id],
                "symbolId": [id, other], "reuseHints": [other],
            })
        );
    }
}
