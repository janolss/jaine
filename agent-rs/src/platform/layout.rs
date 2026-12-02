//! File names, locations and start commands that differ between operating systems.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub(crate) use super::process::Launch;

/// The user's home directory, if the OS gives an absolute one (`HOME` on macOS,
/// `USERPROFILE` on Windows).
pub(crate) fn home_dir() -> Option<PathBuf> {
    let name = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

pub(crate) fn agent_binary_name() -> &'static str {
    if cfg!(windows) {
        "jaine-agent.exe"
    } else {
        "jaine-agent"
    }
}

/// The modelM8 start file of a distribution whose root is `root`.
pub(crate) fn modelm8_launcher(root: &Path) -> PathBuf {
    if cfg!(windows) {
        root.join(r"modelm8\bin\modelm8.cmd")
    } else {
        root.join("modelm8/bin/modelm8")
    }
}

/// The Node.js runtime that ships with modelM8.
pub(crate) fn modelm8_node(root: &Path) -> PathBuf {
    if cfg!(windows) {
        root.join(r"modelm8\runtime\node.exe")
    } else {
        root.join("modelm8/runtime/node")
    }
}

/// The Copilot CLI of a distribution whose root is `root`.
pub(crate) fn copilot_cli(root: &Path) -> PathBuf {
    if cfg!(windows) {
        root.join(r"copilot\bin\copilot.exe")
    } else {
        root.join("copilot/bin/copilot")
    }
}

/// The distribution target of this build, as named in `modelm8.lock.json` and in
/// `scripts/platforms.py`; `None` for hosts without one.
pub(crate) fn host_target() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Some("macos-arm64"),
        ("macos", "x86_64") => Some("macos-x64"),
        ("windows", "x86_64") => Some("windows-x64"),
        ("windows", "aarch64") => Some("windows-arm64"),
        // Only the CI check on Linux; there is no release.
        ("linux", "x86_64") => Some("linux-x64"),
        _ => None,
    }
}

/// How to start a modelM8 launcher. `bundled_root` is the distribution root when the
/// launcher is the one that ships with the agent.
///
/// Unix runs the launcher script itself. Windows runs the bundled Node.js directly, so that no
/// `cmd.exe` stands between the agent and the process it must be able to stop.
pub(crate) fn modelm8_launch(
    command: &Path,
    bundled_root: Option<&Path>,
) -> Result<Launch, String> {
    let cwd = command
        .parent()
        .ok_or("modelM8 command has no parent directory")?
        .to_path_buf();
    match (cfg!(windows), bundled_root) {
        (true, Some(root)) => {
            let node = modelm8_node(root);
            let entry = root.join(r"modelm8\app\dist\index.js");
            if !node.is_file() || !entry.is_file() {
                return Err("the bundled modelM8 runtime is incomplete".into());
            }
            Ok(Launch {
                program: node,
                args: vec![entry.into_os_string()],
                env: vec![(OsString::from("MODELM8_ENV"), OsString::from("production"))],
                cwd,
            })
        }
        _ => Ok(Launch {
            program: command.to_path_buf(),
            args: Vec::new(),
            env: Vec::new(),
            cwd,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn unix_runs_the_launcher_itself() {
        let launch =
            modelm8_launch(Path::new("/d/modelm8/bin/modelm8"), Some(Path::new("/d"))).unwrap();
        assert_eq!(launch.program, Path::new("/d/modelm8/bin/modelm8"));
        assert!(launch.args.is_empty() && launch.env.is_empty());
        assert_eq!(launch.cwd, Path::new("/d/modelm8/bin"));
        assert_eq!(
            modelm8_launcher(Path::new("/d")),
            Path::new("/d/modelm8/bin/modelm8")
        );
        assert_eq!(agent_binary_name(), "jaine-agent");
    }

    #[test]
    fn this_host_has_a_target() {
        assert!(host_target().is_some());
    }
}
