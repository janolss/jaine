// W-B1/B3: on Windows the storage is still a stub, so its types are unused. Track B makes the
// storage portable and removes this line.
#![cfg_attr(not(unix), allow(dead_code))]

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

#[cfg(unix)]
use std::fs::{self, File, OpenOptions};
#[cfg(unix)]
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::fd::AsRawFd;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
#[cfg(unix)]
use std::path::{Path, PathBuf};

#[cfg(unix)]
pub struct Disk {
    dir: PathBuf,
    _lock: File,
    extended_history: bool,
}

#[cfg(unix)]
fn unlock_with_retry(mut unlock: impl FnMut() -> std::io::Result<()>) {
    loop {
        match unlock() {
            Ok(()) => break,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                let _ = writeln!(
                    std::io::stderr().lock(),
                    "jaine-agent: failed to release session storage lock"
                );
                break;
            }
        }
    }
}

#[cfg(unix)]
impl Drop for Disk {
    fn drop(&mut self) {
        // A forked child can retain this open file description until exec,
        // even though Rust opens the descriptor close-on-exec.
        unlock_with_retry(|| {
            if unsafe { libc::flock(self._lock.as_raw_fd(), libc::LOCK_UN) } == 0 {
                Ok(())
            } else {
                Err(std::io::Error::last_os_error())
            }
        });
    }
}

#[cfg(unix)]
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
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err("session store is already in use or cannot be locked".into());
        }
        let disk = Self {
            dir,
            _lock: lock,
            extended_history,
        };
        hook(&disk._lock);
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
                if !private(&metadata, false) {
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
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&tmp)
                .map_err(|_| "cannot create session data")?;
            if !private(
                &file.metadata().map_err(|_| "cannot inspect session data")?,
                false,
            ) || !no_extended_acl(&file)
            {
                return Err("new session data is not private".into());
            }
            file.write_all(&bytes)
                .and_then(|_| file.sync_all())
                .map_err(|_| "cannot write session data")?;
            fs::rename(&tmp, self.dir.join("sessions.json"))
                .map_err(|_| "cannot replace session data")?;
            File::open(&self.dir)
                .and_then(|f| f.sync_all())
                .map_err(|_| "cannot sync session directory")?;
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

#[cfg(not(unix))]
pub struct Disk;
#[cfg(not(unix))]
impl Disk {
    pub fn open_mode(
        _: &std::path::Path,
        _: bool,
    ) -> Result<(Self, HashMap<String, SessionRecord>), String> {
        Err("persistent sessions are not supported on this platform".into())
    }
    pub fn save(&self, _: &HashMap<String, SessionRecord>) -> Result<(), String> {
        Err("persistent sessions are not supported on this platform".into())
    }
}

#[cfg(all(test, unix))]
#[path = "session_disk_tests.rs"]
mod tests;
