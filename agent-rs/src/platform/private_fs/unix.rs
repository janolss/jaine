//! Unix (macOS, and Linux for CI) implementation, moved unchanged from `session_disk.rs`
//! apart from the new wrappers at the end.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
#[cfg(target_os = "macos")]
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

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
                            return Err("OS data path contains a symlink or non-directory".into());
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

// ---- Functions that the platform tracks use; they are new in the platform layer. ----

/// Creates a new private file; fails if it exists (`O_EXCL`, never follows a symbolic link).
pub(crate) fn create_new_private(path: &Path) -> Result<File, String> {
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|_| "cannot create session data")?;
    if !is_private_file(&file) {
        return Err("new session data is not private".into());
    }
    Ok(file)
}

/// Whether the directory exists and is private; `Ok(false)` if it does not exist.
pub(crate) fn existing_private_dir(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err("cannot inspect session directory".into()),
        Ok(_) => private_dir(path).map(|()| true),
    }
}

/// Renames over an existing file; the old content is replaced atomically.
pub(crate) fn rename_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::rename(from, to)
}

/// Makes a change in the directory (a created, renamed or removed entry) durable.
pub(crate) fn sync_dir(path: &Path) -> std::io::Result<()> {
    File::open(path)?.sync_all()
}

/// Owned by the user, no group or world access, a regular file with one link and no ACL.
pub(crate) fn is_private_file(file: &File) -> bool {
    file.metadata().is_ok_and(|m| private(&m, false)) && no_extended_acl(file)
}

/// Owned by the user, no group or world access, a directory and no ACL.
pub(crate) fn is_private_dir(file: &File) -> bool {
    file.metadata().is_ok_and(|m| private(&m, true)) && no_extended_acl(file)
}

pub(crate) fn link_count(file: &File) -> std::io::Result<u64> {
    file.metadata().map(|m| m.nlink())
}

/// What identifies a file on its volume: (device, inode).
pub(crate) fn file_identity(file: &File) -> std::io::Result<(u64, u64)> {
    file.metadata().map(|m| (m.dev(), m.ino()))
}
