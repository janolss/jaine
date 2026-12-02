//! Private files and directories. See the module documentation of `platform` for what
//! "private" means on each OS.
//!
//! API (identical on every OS):
//!
//! * `create_parents`, `private_dir`, `existing_private_dir`
//! * `open_private`, `create_new_private`, `open_private_append`, `read_private`,
//!   `private_exists`, `replace_private`, `rename_replace`, `sync_dir`
//! * `is_private_file`, `is_private_dir`, `link_count`, `file_identity`
//! * `lock_exclusive` and `FileLock`
//!
//! The error texts are part of the contract; tests compare them.

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub(crate) use unix::*;

#[cfg(not(unix))]
mod windows;
#[cfg(not(unix))]
pub(crate) use windows::*;

use std::fs::File;

/// Whether to wait for a lock held by someone else or to give up at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LockMode {
    Wait,
    TryOnce,
}

/// An exclusive advisory lock on a file, released when it is dropped.
#[derive(Debug)]
pub(crate) struct FileLock(File);

impl FileLock {
    pub(crate) fn file(&self) -> &File {
        &self.0
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        // Unlocking is also done by closing the file; an error here changes nothing.
        let _ = self.0.unlock();
    }
}

/// Locks the file exclusively with `File::lock` (the same on every OS).
pub(crate) fn lock_exclusive(file: File, mode: LockMode) -> Result<FileLock, String> {
    let locked = match mode {
        LockMode::Wait => loop {
            match file.lock() {
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                other => break other.is_ok(),
            }
        },
        LockMode::TryOnce => file.try_lock().is_ok(),
    };
    if locked {
        Ok(FileLock(file))
    } else {
        Err("cannot lock the file".into())
    }
}
