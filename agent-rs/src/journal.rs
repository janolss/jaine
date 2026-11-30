//! A durable record of the user's decisions about changes to 2c8.
//!
//! One JSON object per line in a private file. Argument content is not stored, only
//! its digest and the identifiers of the objects the call points at.

use std::path::PathBuf;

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

    /// Appends one entry and waits until it is on disk.
    pub fn append(&self, mut entry: Map<String, Value>) -> Result<(), String> {
        let data = match &self.0 {
            Target::Directory(data) => data.as_deref().ok_or("no user data directory")?,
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
        write_line(data, line.as_bytes())
    }
}

#[cfg(unix)]
fn write_line(data: &std::path::Path, line: &[u8]) -> Result<(), String> {
    use std::io::Write;

    let parent = data.parent().ok_or("invalid user data directory")?;
    crate::session_disk::create_parents(parent)?;
    crate::session_disk::private_dir(data)?;
    let mut file = crate::session_disk::open_private_append(&data.join(FILE_NAME))?;
    // A single write keeps lines whole when several agents share the file.
    file.write_all(line)
        .and_then(|()| file.sync_data())
        .map_err(|_| "cannot write the approval journal".into())
}

#[cfg(not(unix))]
fn write_line(_: &std::path::Path, _: &[u8]) -> Result<(), String> {
    Err("the approval journal is not supported on this platform".into())
}

/// Identifies the exact arguments without storing them.
pub(crate) fn digest(arguments: &Value) -> String {
    Sha256::digest(arguments.to_string().as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The `...Id` and `...Ids` arguments that are UUIDs. Free text is never copied.
pub(crate) fn targets(arguments: &Value) -> Map<String, Value> {
    let is_uuid = |value: &Value| {
        value
            .as_str()
            .is_some_and(|text| Uuid::parse_str(text).is_ok())
    };
    arguments
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(name, value)| {
            (name.ends_with("Id") && is_uuid(value))
                || (name.ends_with("Ids")
                    && value
                        .as_array()
                        .is_some_and(|items| items.iter().all(is_uuid)))
        })
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use serde_json::json;
    use std::os::unix::fs::PermissionsExt;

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

    #[test]
    fn entries_are_appended_to_a_private_file() {
        let root = Directory::new();
        let data = root.0.join("Data");
        let journal = Journal::in_directory(Some(data.clone()));
        journal.append(entry("first")).unwrap();
        journal.append(entry("second")).unwrap();
        let file = data.join(FILE_NAME);
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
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

    #[test]
    fn an_unsafe_or_missing_location_is_refused() {
        assert!(Journal::in_directory(None).append(entry("x")).is_err());
        let root = Directory::new();
        let data = root.0.join("Data");
        let journal = Journal::in_directory(Some(data.clone()));
        journal.append(entry("x")).unwrap();
        let file = data.join(FILE_NAME);
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(journal.append(entry("x")).is_err());
        std::fs::remove_file(&file).unwrap();
        let elsewhere = root.0.join("elsewhere");
        std::fs::write(&elsewhere, "").unwrap();
        std::os::unix::fs::symlink(&elsewhere, &file).unwrap();
        assert!(journal.append(entry("x")).is_err());
        assert_eq!(std::fs::read_to_string(elsewhere).unwrap(), "");
    }

    #[test]
    fn only_identifiers_are_copied_from_the_arguments() {
        let id = "11111111-1111-4111-8111-111111111111";
        let arguments = json!({
            "repositoryId": id, "detailModelIds": [id], "modelId": "secret text",
            "symbolIds": [id, "free text"], "title": id, "body": {"modelId": id},
        });
        assert_eq!(
            Value::Object(targets(&arguments)),
            json!({"repositoryId": id, "detailModelIds": [id]})
        );
        assert_eq!(digest(&arguments).len(), 64);
        assert_ne!(digest(&arguments), digest(&json!({})));
    }
}
