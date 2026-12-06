//! Unix (macOS, and Linux for CI), moved unchanged from `copilot.rs` apart from the hash,
//! which now comes from `pins.rs`.

use crate::platform::private_fs::{no_acl_grants, no_extended_acl, private};
use std::path::Path;

pub(crate) fn verified_cli(path: &Path) -> bool {
    super::pins::expected_cli_sha256().is_some_and(|expected| verified_binary(path, expected))
}

pub(crate) fn verified_binary(path: &Path, expected: &str) -> bool {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let Some(parent) = path.parent() else {
        return false;
    };
    if !trusted_directory(parent, false) {
        return false;
    }
    let Ok(mut file) = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    else {
        return false;
    };
    let Ok(metadata) = file.metadata() else {
        return false;
    };
    if !metadata.is_file()
        || metadata.nlink() != 1
        || ![0, unsafe { libc::geteuid() }].contains(&metadata.uid())
        || metadata.mode() & 0o022 != 0
        || !no_acl_grants(&file)
    {
        return false;
    }
    let mut hash = Sha256::new();
    let mut buffer = [0; 65536];
    loop {
        let Ok(n) = file.read(&mut buffer) else {
            return false;
        };
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    hash.finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>()
        == expected
}

pub(crate) fn private_directory(path: &Path) -> bool {
    trusted_directory(path, true)
}

pub(crate) fn trusted_directory(path: &Path, private_leaf: bool) -> bool {
    use std::{
        ffi::CString,
        os::{
            fd::{AsRawFd, FromRawFd},
            unix::{
                ffi::OsStrExt,
                fs::{MetadataExt, OpenOptionsExt},
            },
        },
    };
    if !path.is_absolute() {
        return false;
    }
    let Ok(mut dir) = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
        .open("/")
    else {
        return false;
    };
    let check = |file: &std::fs::File| {
        file.metadata().is_ok_and(|m| {
            m.is_dir()
                && [0, unsafe { libc::geteuid() }].contains(&m.uid())
                && m.mode() & 0o022 == 0
                && no_acl_grants(file)
        })
    };
    if !check(&dir) {
        return false;
    }
    for component in path.components() {
        match component {
            std::path::Component::RootDir => {}
            std::path::Component::Normal(name) => {
                let Ok(name) = CString::new(name.as_bytes()) else {
                    return false;
                };
                let fd = unsafe {
                    libc::openat(
                        dir.as_raw_fd(),
                        name.as_ptr(),
                        libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_DIRECTORY | libc::O_CLOEXEC,
                    )
                };
                if fd < 0 {
                    return false;
                }
                dir = unsafe { std::fs::File::from_raw_fd(fd) };
                if !check(&dir) {
                    return false;
                }
            }
            _ => return false,
        }
    }
    !private_leaf || dir.metadata().is_ok_and(|m| private(&m, true)) && no_extended_acl(&dir)
}
