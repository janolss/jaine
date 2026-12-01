use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::sessions::SessionRecord;

const MAX_FILE_SIZE: u64 = 64 * 1024 * 1024;

#[cfg(unix)]
mod platform {
    use super::*;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};

    #[cfg(target_os = "macos")]
    pub(crate) fn no_extended_acl(file: &File) -> bool {
        unsafe extern "C" {
            fn acl_get_fd_np(fd: libc::c_int, kind: libc::c_int) -> *mut libc::c_void;
            fn acl_free(acl: *mut libc::c_void) -> libc::c_int;
        }
        let acl = unsafe { acl_get_fd_np(file.as_raw_fd(), 0x100) };
        if acl.is_null() {
            return std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOENT);
        }
        unsafe { acl_free(acl) };
        false
    }

    #[cfg(not(target_os = "macos"))]
    pub(crate) fn no_extended_acl(_: &File) -> bool {
        true
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn no_acl_grants(file: &File) -> bool {
        unsafe extern "C" {
            fn acl_get_fd_np(fd: libc::c_int, kind: libc::c_int) -> *mut libc::c_void;
            fn acl_get_entry(
                acl: *mut libc::c_void,
                index: libc::c_int,
                entry: *mut *mut libc::c_void,
            ) -> libc::c_int;
            fn acl_get_tag_type(entry: *mut libc::c_void, tag: *mut libc::c_int) -> libc::c_int;
            fn acl_free(acl: *mut libc::c_void) -> libc::c_int;
        }
        let acl = unsafe { acl_get_fd_np(file.as_raw_fd(), 0x100) };
        if acl.is_null() {
            return std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOENT);
        }
        let mut index = 0;
        let safe = loop {
            let mut entry = std::ptr::null_mut();
            if unsafe { acl_get_entry(acl, index, &mut entry) } != 0 {
                break std::io::Error::last_os_error().raw_os_error() == Some(libc::EINVAL);
            }
            let mut tag = 0;
            if unsafe { acl_get_tag_type(entry, &mut tag) } != 0 || tag != 2 {
                break false;
            }
            index = -1;
        };
        unsafe { acl_free(acl) };
        safe
    }

    #[cfg(not(target_os = "macos"))]
    pub(crate) fn no_acl_grants(_: &File) -> bool {
        true
    }

    pub(crate) fn private(metadata: &fs::Metadata, directory: bool) -> bool {
        let kind = if directory {
            metadata.is_dir()
        } else {
            metadata.is_file()
        };
        kind && metadata.uid() == unsafe { libc::geteuid() }
            && metadata.mode() & 0o077 == 0
            && (directory || metadata.nlink() == 1)
    }

    fn sync_parent(path: &Path) -> Result<(), String> {
        let parent = path.parent().ok_or("invalid session directory")?;
        File::open(parent)
            .and_then(|dir| dir.sync_all())
            .map_err(|_| "cannot sync session directory parent".into())
    }

    pub(crate) fn private_dir(path: &Path) -> Result<(), String> {
        match fs::symlink_metadata(path) {
            Ok(m) if private(&m, true) => {
                let dir = OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
                    .open(path)
                    .map_err(|_| "cannot inspect session directory")?;
                if no_extended_acl(&dir) {
                    Ok(())
                } else {
                    Err("session directory has an unsafe ACL".into())
                }
            }
            Ok(_) => Err("session directory is not private or is a symlink".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                match fs::DirBuilder::new().mode(0o700).create(path) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(_) => return Err("cannot create session directory".into()),
                }
                sync_parent(path)?;
                private_dir(path)
            }
            Err(_) => Err("cannot inspect session directory".into()),
        }
    }

    pub(crate) fn create_parents(path: &Path) -> Result<(), String> {
        let mut current = PathBuf::new();
        for component in path.components() {
            match component {
                std::path::Component::RootDir | std::path::Component::Normal(_) => {
                    current.push(component)
                }
                _ => return Err("invalid OS data path".into()),
            }
            match fs::symlink_metadata(&current) {
                Ok(m) if m.is_dir() => {}
                Ok(_) => return Err("OS data path contains a symlink or non-directory".into()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    match fs::DirBuilder::new().mode(0o700).create(&current) {
                        Ok(()) => {}
                        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                            let m = fs::symlink_metadata(&current)
                                .map_err(|_| "cannot inspect OS data path")?;
                            if !m.is_dir() {
                                return Err(
                                    "OS data path contains a symlink or non-directory".into()
                                );
                            }
                        }
                        Err(_) => return Err("cannot create OS data directory".into()),
                    }
                    sync_parent(&current)?;
                }
                Err(_) => return Err("cannot inspect OS data path".into()),
            }
        }
        Ok(())
    }

    pub(crate) fn open_private(path: &Path, create: bool) -> Result<File, String> {
        open_checked(
            OpenOptions::new().read(true).write(true).create(create),
            path,
        )
    }

    /// The first `limit` bytes of a private file, or nothing if it cannot be trusted.
    pub(crate) fn read_private(path: &Path, limit: u64) -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        open_private(path, false)
            .ok()?
            .take(limit)
            .read_to_end(&mut bytes)
            .ok()?;
        Some(bytes)
    }

    pub(crate) fn private_exists(path: &Path) -> bool {
        open_private(path, false).is_ok()
    }

    /// Replaces the whole file, so an interrupted write leaves the earlier content.
    pub(crate) fn replace_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
        let new = path.with_extension(format!("{}.new", uuid::Uuid::new_v4()));
        let written = open_private(&new, true).and_then(|mut file| {
            file.write_all(bytes)
                .and_then(|()| file.sync_all())
                .and_then(|()| fs::rename(&new, path))
                .map_err(|error| error.to_string())
        });
        if written.is_err() {
            let _ = fs::remove_file(&new);
        }
        written
    }

    /// Opens, creating if needed, a private file whose writes always go to its end.
    pub(crate) fn open_private_append(path: &Path) -> Result<File, String> {
        open_checked(
            OpenOptions::new().read(true).append(true).create(true),
            path,
        )
    }

    fn open_checked(options: &mut OpenOptions, path: &Path) -> Result<File, String> {
        let file = options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .map_err(|_| "cannot open session file")?;
        if !private(
            &file.metadata().map_err(|_| "cannot inspect session file")?,
            false,
        ) || !no_extended_acl(&file)
        {
            return Err("session file is not private or is not a regular file".into());
        }
        Ok(file)
    }

    pub struct Disk {
        dir: PathBuf,
        _lock: File,
        extended_history: bool,
    }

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
                    if snapshot.version != 1 || !snapshot.records.values().all(SessionRecord::valid)
                    {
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
                    fs::remove_file(entry.path())
                        .map_err(|_| "cannot remove stale session data")?;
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

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::process::Command;
        use std::sync::{Arc, mpsc};

        #[test]
        fn unlock_retries_interruptions_and_reports_sanitized_failure() {
            const MODE: &str = "JAINE_TEST_UNLOCK_LOG";
            if let Some(mode) = std::env::var_os(MODE) {
                let mut attempts = 0;
                unlock_with_retry(|| {
                    attempts += 1;
                    if attempts == 1 {
                        Err(std::io::Error::from(std::io::ErrorKind::Interrupted))
                    } else if mode == "failure" {
                        Err(std::io::Error::new(
                            std::io::ErrorKind::PermissionDenied,
                            "/private/path SECRET",
                        ))
                    } else {
                        Ok(())
                    }
                });
                assert_eq!(attempts, 2);
                return;
            }
            for mode in ["success", "failure"] {
                let output = Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "session_disk::platform::tests::unlock_retries_interruptions_and_reports_sanitized_failure",
                        "--nocapture",
                    ])
                    .env(MODE, mode)
                    .output()
                    .unwrap();
                assert!(output.status.success());
                assert_eq!(
                    String::from_utf8_lossy(&output.stderr),
                    if mode == "failure" {
                        "jaine-agent: failed to release session storage lock\n"
                    } else {
                        ""
                    }
                );
            }
        }

        #[test]
        fn lock_remains_held_until_last_disk_user_finishes() {
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join(format!("session-lock-lifetime-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&root).unwrap();
            let data = root.join("Data");
            let disk = Arc::new(Disk::open(&data).unwrap().0);
            let worker_disk = Arc::clone(&disk);
            let (request, work) = mpsc::channel();
            let (reply, result) = mpsc::channel();
            let worker = std::thread::spawn(move || {
                work.recv().unwrap();
                reply.send(worker_disk.save(&HashMap::new())).unwrap();
                work.recv().unwrap();
            });
            drop(disk);
            assert_eq!(
                Disk::open(&data).err().as_deref(),
                Some("session store is already in use or cannot be locked")
            );
            request.send(()).unwrap();
            result.recv().unwrap().unwrap();
            assert_eq!(
                Disk::open(&data).err().as_deref(),
                Some("session store is already in use or cannot be locked")
            );
            request.send(()).unwrap();
            worker.join().unwrap();
            let (disk, _) = Disk::open(&data).unwrap();
            drop(disk);
            fs::remove_dir_all(root).unwrap();
        }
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

#[cfg(unix)]
pub use platform::Disk;
#[cfg(unix)]
pub(crate) use platform::{
    create_parents, no_acl_grants, no_extended_acl, open_private, open_private_append, private,
    private_dir, private_exists, read_private, replace_private,
};

#[cfg(not(unix))]
pub(crate) fn private_dir(_: &Path) -> Result<(), String> {
    Err("private files are not supported on this platform".into())
}
#[cfg(not(unix))]
pub(crate) fn read_private(_: &Path, _: u64) -> Option<Vec<u8>> {
    None
}
#[cfg(not(unix))]
pub(crate) fn private_exists(_: &Path) -> bool {
    false
}
#[cfg(not(unix))]
pub(crate) fn replace_private(_: &Path, _: &[u8]) -> Result<(), String> {
    Err("private files are not supported on this platform".into())
}

#[cfg(not(unix))]
pub struct Disk;
#[cfg(not(unix))]
impl Disk {
    pub fn open_mode(_: &Path, _: bool) -> Result<(Self, HashMap<String, SessionRecord>), String> {
        Err("persistent sessions are not supported on this platform".into())
    }
    pub fn save(&self, _: &HashMap<String, SessionRecord>) -> Result<(), String> {
        Err("persistent sessions are not supported on this platform".into())
    }
}
