use std::collections::HashMap;

use crate::sessions::SessionRecord;

const MAX_FILE_SIZE: u64 = 64 * 1024 * 1024;

// The private-file functions live in the platform layer; the other modules keep using these
// names.
#[allow(unused_imports)]
pub(crate) use crate::platform::private_fs::{
    create_parents, no_acl_grants, no_extended_acl, open_private, open_private_append, private,
    private_dir, private_exists, read_private, replace_private,
};

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::platform::private_fs::{
    FileLock, LockMode, create_new_private, is_private_file, lock_exclusive, rename_replace,
    sync_dir,
};

/// The session store. The directory lock is held for as long as the value lives, so it is
/// released only when the last user (for example a worker thread) has dropped its `Arc`.
pub struct Disk {
    dir: PathBuf,
    _lock: FileLock,
    extended_history: bool,
}

impl Disk {
    #[cfg(test)]
    pub fn open(data: &Path) -> Result<(Self, HashMap<String, SessionRecord>), String> {
        Self::open_with(data, false, |_| {})
    }

    pub fn open_mode(
        data: &Path,
        extended_history: bool,
    ) -> Result<(Self, HashMap<String, SessionRecord>), String> {
        Self::open_with(data, extended_history, |_| {})
    }

    #[cfg(test)]
    pub(crate) fn open_with_lock_hook(
        data: &Path,
        hook: impl FnOnce(&File),
    ) -> Result<(Self, HashMap<String, SessionRecord>), String> {
        Self::open_with(data, false, hook)
    }

    fn open_with(
        data: &Path,
        extended_history: bool,
        hook: impl FnOnce(&File),
    ) -> Result<(Self, HashMap<String, SessionRecord>), String> {
        let parent = data.parent().ok_or("invalid data directory")?;
        create_parents(parent)?;
        private_dir(data)?;
        let dir = data.join("sessions");
        private_dir(&dir)?;
        let lock = open_private(&dir.join("lock"), true)?;
        let lock = lock_exclusive(lock, LockMode::TryOnce)
            .map_err(|_| "session store is already in use or cannot be locked")?;
        let disk = Self {
            dir,
            _lock: lock,
            extended_history,
        };
        hook(disk._lock.file());
        let path = disk.dir.join("sessions.json");
        let records = match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => HashMap::new(),
            Err(_) => return Err("cannot inspect session data".into()),
            Ok(_) => {
                let mut file = open_private(&path, false)?;
                if file
                    .metadata()
                    .map_err(|_| "cannot inspect session data")?
                    .len()
                    > MAX_FILE_SIZE
                {
                    return Err("session data exceeds size limit".into());
                }
                let mut bytes = Vec::new();
                Read::by_ref(&mut file)
                    .take(MAX_FILE_SIZE + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|_| "cannot read session data")?;
                if bytes.len() as u64 > MAX_FILE_SIZE {
                    return Err("session data exceeds size limit".into());
                }
                let snapshot: Snapshot =
                    serde_json::from_slice(&bytes).map_err(|_| "invalid session data")?;
                if snapshot.version != 1 || !snapshot.records.values().all(SessionRecord::valid) {
                    return Err("invalid session data".into());
                }
                if !extended_history
                    && (snapshot.extended_history
                        || snapshot
                            .records
                            .values()
                            .any(SessionRecord::has_archived_turns))
                {
                    return Err("extended session history exists; enable JAINE_EXTENDED_SESSION_HISTORY or preserve and move the store before starting".into());
                }
                snapshot.records
            }
        };
        for entry in fs::read_dir(&disk.dir).map_err(|_| "cannot inspect session directory")? {
            let entry = entry.map_err(|_| "cannot inspect session directory")?;
            let name = entry.file_name();
            if let Some(id) = name
                .to_str()
                .and_then(|s| s.strip_prefix('.'))
                .and_then(|s| s.strip_suffix(".new"))
                && uuid::Uuid::parse_str(id).is_ok()
            {
                let metadata = fs::symlink_metadata(entry.path())
                    .map_err(|_| "cannot inspect stale session data")?;
                // The file is closed again before it is removed.
                if metadata.file_type().is_symlink()
                    || !open_private(&entry.path(), false).is_ok_and(|file| is_private_file(&file))
                {
                    return Err("unsafe stale session data".into());
                }
                fs::remove_file(entry.path()).map_err(|_| "cannot remove stale session data")?;
            }
        }
        Ok((disk, records))
    }

    pub fn save(&self, records: &HashMap<String, SessionRecord>) -> Result<(), String> {
        let bytes = serde_json::to_vec(&SnapshotRef {
            version: 1,
            records,
            extended_history: self.extended_history,
        })
        .map_err(|_| "cannot encode session data")?;
        if bytes.len() as u64 > MAX_FILE_SIZE {
            return Err("session data exceeds size limit".into());
        }
        let tmp = self.dir.join(format!(".{}.new", uuid::Uuid::new_v4()));
        let result = (|| {
            let mut file = create_new_private(&tmp)?;
            file.write_all(&bytes)
                .and_then(|_| file.sync_all())
                .map_err(|_| "cannot write session data")?;
            rename_replace(&tmp, &self.dir.join("sessions.json"))
                .map_err(|_| "cannot replace session data")?;
            sync_dir(&self.dir).map_err(|_| "cannot sync session directory")?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    version: u8,
    #[serde(default)]
    extended_history: bool,
    records: HashMap<String, SessionRecord>,
}

#[derive(serde::Serialize)]
struct SnapshotRef<'a> {
    version: u8,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    extended_history: bool,
    records: &'a HashMap<String, SessionRecord>,
}

#[cfg(test)]
#[path = "session_disk_tests.rs"]
mod tests;
