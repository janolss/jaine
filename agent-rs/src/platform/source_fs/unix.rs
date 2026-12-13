use std::{
    ffi::{CStr, CString, OsStr},
    fs,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    },
    path::{Component, Path, PathBuf},
};

pub(crate) struct Root(fs::File);

struct Directory(*mut libc::DIR);

impl Drop for Directory {
    fn drop(&mut self) {
        // SAFETY: the stream came from `fdopendir` and is closed only here.
        unsafe {
            libc::closedir(self.0);
        }
    }
}

impl Root {
    pub(crate) fn open(path: &Path) -> Result<Self, String> {
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)
            .map(Self)
            .map_err(|error| error.to_string())
    }

    /// Fails as soon as there are more than `max` files. Names that `skip` rejects
    /// are neither listed nor entered.
    pub(crate) fn list_files(
        &self,
        skip: fn(&str) -> bool,
        max: usize,
    ) -> Result<Vec<PathBuf>, String> {
        let mut paths = Vec::new();
        let mut stack = vec![(
            self.0.try_clone().map_err(|error| error.to_string())?,
            PathBuf::new(),
        )];
        while let Some((parent, rel)) = stack.pop() {
            // SAFETY: `parent` is an open descriptor.
            let fd = unsafe { libc::dup(parent.as_raw_fd()) };
            if fd < 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            // SAFETY: `fd` is a new descriptor that the stream takes over.
            let raw_dir = unsafe { libc::fdopendir(fd) };
            if raw_dir.is_null() {
                // SAFETY: `fdopendir` failed, so `fd` is still ours to close.
                unsafe {
                    libc::close(fd);
                }
                return Err(std::io::Error::last_os_error().to_string());
            }
            let dir = Directory(raw_dir);
            // The read position is shared with the held folder, which an earlier
            // listing has left at its end.
            // SAFETY: the stream is open.
            unsafe {
                libc::rewinddir(dir.0);
            }
            loop {
                // `readdir` reports both the end and an error as null.
                #[cfg(target_os = "macos")]
                // SAFETY: the pointer is this thread's errno.
                unsafe {
                    *libc::__error() = 0;
                }
                #[cfg(not(target_os = "macos"))]
                // SAFETY: the pointer is this thread's errno.
                unsafe {
                    *libc::__errno_location() = 0;
                }
                // SAFETY: the stream is open.
                let entry = unsafe { libc::readdir(dir.0) };
                if entry.is_null() {
                    let error = std::io::Error::last_os_error();
                    if error.raw_os_error() != Some(0) {
                        return Err(error.to_string());
                    }
                    break;
                }
                // SAFETY: `d_name` is a terminated string, valid until the next read.
                let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
                let name = OsStr::from_bytes(name.to_bytes());
                if name == "." || name == ".." || skip(&name.to_string_lossy()) {
                    continue;
                }
                let c_name = CString::new(name.as_bytes()).map_err(|error| error.to_string())?;
                // SAFETY: `parent` is open and `c_name` is terminated.
                let child_fd = unsafe {
                    libc::openat(
                        parent.as_raw_fd(),
                        c_name.as_ptr(),
                        libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK,
                    )
                };
                if child_fd < 0 {
                    let error = std::io::Error::last_os_error();
                    if matches!(error.raw_os_error(), Some(libc::ELOOP | libc::ENOENT)) {
                        continue;
                    }
                    return Err(error.to_string());
                }
                // SAFETY: `openat` returned a new owned descriptor.
                let child = unsafe { fs::File::from_raw_fd(child_fd) };
                let metadata = child.metadata().map_err(|error| error.to_string())?;
                let child_rel = rel.join(name);
                if metadata.is_dir() {
                    stack.push((child, child_rel));
                } else if metadata.is_file() {
                    paths.push(child_rel);
                    if paths.len() > max {
                        return Err(format!("Mappen innehåller fler än {max} filer"));
                    }
                }
            }
        }
        Ok(paths)
    }

    /// `relative` may only hold plain names. The result is whatever the last one is;
    /// the caller checks that it is a regular file.
    pub(crate) fn open_file(&self, relative: &Path) -> Result<fs::File, String> {
        let components: Vec<_> = relative.components().collect();
        if components.is_empty()
            || components
                .iter()
                .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err("Ogiltig källsökväg".into());
        }
        let mut parent = self.0.try_clone().map_err(|error| error.to_string())?;
        for (index, component) in components.iter().enumerate() {
            let name = CString::new(component.as_os_str().as_bytes())
                .map_err(|_| "Ogiltigt filnamn".to_owned())?;
            let last = index + 1 == components.len();
            let flags = libc::O_RDONLY
                | libc::O_CLOEXEC
                | libc::O_NOFOLLOW
                | if last { 0 } else { libc::O_DIRECTORY };
            // SAFETY: `parent` is open and `name` is terminated.
            let fd = unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), flags) };
            if fd < 0 {
                return Err(format!(
                    "Källan kunde inte öppnas utan symlänkar: {}",
                    std::io::Error::last_os_error()
                ));
            }
            // SAFETY: `openat` returned a new owned descriptor.
            parent = unsafe { fs::File::from_raw_fd(fd) };
        }
        Ok(parent)
    }
}

/// Refuses a link as the file itself. Links among its folders are followed.
pub(crate) fn open_unlinked(path: &Path) -> Result<fs::File, String> {
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use std::{io::Read, os::unix::fs::symlink};

    use super::*;

    #[test]
    fn a_folder_replaced_by_a_link_after_the_listing_is_refused() {
        let base = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!("source-fs-test-{}", uuid::Uuid::new_v4()));
        let (chosen, outside) = (base.join("chosen"), base.join("outside"));
        fs::create_dir_all(chosen.join("folder")).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(chosen.join("folder/source.txt"), "inside").unwrap();
        fs::write(outside.join("source.txt"), "outside").unwrap();

        let root = Root::open(&chosen).unwrap();
        let listed = root.list_files(|_| false, 10).unwrap();
        assert_eq!(listed, [PathBuf::from("folder/source.txt")]);
        let mut text = String::new();
        root.open_file(&listed[0])
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, "inside");

        fs::rename(chosen.join("folder"), chosen.join("moved")).unwrap();
        symlink(&outside, chosen.join("folder")).unwrap();
        assert!(root.open_file(&listed[0]).is_err());
        for path in ["", "../outside/source.txt", "/etc/hosts"] {
            assert!(root.open_file(Path::new(path)).is_err(), "{path}");
        }
        assert!(
            root.list_files(|_| false, 0)
                .unwrap_err()
                .contains("fler än 0")
        );
        assert!(
            root.list_files(|name| name == "moved", 0)
                .unwrap()
                .is_empty()
        );
        fs::remove_dir_all(base).unwrap();
    }
}
