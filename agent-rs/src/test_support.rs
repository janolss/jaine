//! Helpers for tests that start the Rust test doubles in `tests/support` (the `mock-mcp` and
//! `mock-copilot` examples, built by `cargo test`).

use std::path::{Path, PathBuf};

/// The built example, next to `target/<profile>/deps`.
pub(crate) fn example(name: &str) -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    for ancestor in exe.ancestors() {
        let mut path = ancestor.join("examples").join(name);
        if cfg!(windows) {
            path.set_extension("exe");
        }
        if path.is_file() {
            return path;
        }
    }
    panic!("missing example {name} near {}", exe.display());
}

/// Copies the example into a fresh directory (the mocks keep their control files next to
/// themselves) and returns the copy.
pub(crate) fn fresh_example(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("jaine-mock-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = example(name);
    let copy = dir.join(source.file_name().unwrap());
    std::fs::copy(&source, &copy).unwrap();
    copy
}

/// A fresh `mock-mcp` standing in for the modelM8 launcher.
pub(crate) fn mock_mcp() -> PathBuf {
    fresh_example("mock-mcp")
}

/// Asserts that the process whose id the mock wrote to `pid` is gone.
pub(crate) fn assert_gone(pid: &str) {
    let pid: u32 = pid.trim().parse().unwrap();
    assert!(
        !crate::platform::process::is_alive(pid),
        "process {pid} still runs"
    );
}

/// Makes an existing file private to the user, as the agent writes its own files.
pub(crate) fn make_private(path: impl AsRef<Path>) {
    let path = path.as_ref();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    #[cfg(not(unix))]
    {
        let bytes = std::fs::read(path).unwrap();
        crate::platform::private_fs::replace_private(path, &bytes).unwrap();
    }
}

/// Lets every user read an existing file, which the agent must refuse to trust.
pub(crate) fn make_world_readable(path: impl AsRef<Path>) {
    let path = path.as_ref();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    #[cfg(not(unix))]
    {
        let status = std::process::Command::new("icacls")
            .arg(path)
            .args(["/grant", "*S-1-1-0:(R)"])
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
    }
}

/// Makes the next writes below `dir` fail. On Unix the directory moves away; on Windows a
/// directory with open files (the process keeps its lock file open) cannot be renamed, so the
/// files become read-only, which makes replacing them fail.
pub(crate) fn break_storage(dir: &Path) {
    #[cfg(unix)]
    std::fs::rename(dir, dir.with_file_name("moved")).unwrap();
    #[cfg(not(unix))]
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            let mut permissions = std::fs::metadata(&path).unwrap().permissions();
            permissions.set_readonly(true);
            std::fs::set_permissions(&path, permissions).unwrap();
        }
    }
}

/// Removes a file or a symbolic link; a link to a directory is removed like a directory on
/// Windows.
pub(crate) fn remove_link(path: impl AsRef<Path>) -> std::io::Result<()> {
    let path = path.as_ref();
    std::fs::remove_file(path).or_else(|error| std::fs::remove_dir(path).map_err(|_| error))
}

/// A symbolic link at `link` that points to `target` (a file or a directory).
pub(crate) fn symlink(target: impl AsRef<Path>, link: impl AsRef<Path>) -> std::io::Result<()> {
    let (target, link) = (target.as_ref(), link.as_ref());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link)
    }
    #[cfg(not(unix))]
    {
        if target.is_dir() {
            std::os::windows::fs::symlink_dir(target, link)
        } else {
            std::os::windows::fs::symlink_file(target, link)
        }
    }
}

/// A file name that is not valid text, where the OS allows one.
pub(crate) fn non_text_file_name() -> Option<std::ffi::OsString> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        Some(std::ffi::OsString::from_vec(b"\xff.json".to_vec()))
    }
    #[cfg(not(unix))]
    {
        None
    }
}

/// Whether creating a file with `non_text_file_name` failed because the file system forbids it.
pub(crate) fn is_illegal_name(error: &std::io::Error) -> bool {
    #[cfg(unix)]
    {
        error.raw_os_error() == Some(libc::EILSEQ)
    }
    #[cfg(not(unix))]
    {
        let _ = error;
        false
    }
}

/// Creates a named pipe (FIFO), which only Unix has. Returns whether one was created.
pub(crate) fn make_fifo(path: &Path) -> bool {
    #[cfg(unix)]
    {
        let path = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
        // SAFETY: `path` is a valid NUL-terminated string.
        unsafe { libc::mkfifo(path.as_ptr(), 0o600) == 0 }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        false
    }
}

/// Asserts that the directory is private to the user.
pub(crate) fn assert_private_dir(path: impl AsRef<Path>) {
    assert_eq!(
        crate::platform::private_fs::existing_private_dir(path.as_ref()),
        Ok(true)
    );
}

/// Asserts that the file is private to the user.
pub(crate) fn assert_private_file(path: impl AsRef<Path>) {
    let file = std::fs::File::open(path).unwrap();
    assert!(crate::platform::private_fs::is_private_file(&file));
}

/// Opt-in local comparison, never a wall-clock acceptance threshold in CI.
pub(crate) fn sample_storage(label: &str, mut work: impl FnMut()) {
    let mut samples = Vec::new();
    for _ in 0..5 {
        work();
    }
    for _ in 0..100 {
        let start = std::time::Instant::now();
        work();
        samples.push(start.elapsed().as_micros());
    }
    samples.sort_unstable();
    println!("{label}: median={} us p95={} us", samples[49], samples[94]);
}
