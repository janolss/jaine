//! Where the agent runs from.
//!
//! macOS: the agent refuses to start the Copilot CLI from a folder that anyone but the
//! user can write to, and `/Applications` is writable by the admin group. So the packaged
//! agent is copied once per app version to a private folder under the user's Application
//! Support and run from there.
//!
//! Windows: the app is installed per user under `%LOCALAPPDATA%\JAIne`, which only the
//! user (and administrators) can write to, and the agent accepts it as it is. Nothing is
//! copied; the agent runs from the installed `jaine` resource folder.

use crate::os;
use std::path::{Path, PathBuf};

/// The folder holding `bin/jaine-agent[.exe]`, used as it is: the development override
/// (`JAINE_AGENT_ROOT`) or the bundled folder. This is all Windows needs.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn direct_root(override_root: Option<PathBuf>, bundled: &Path) -> Result<PathBuf, String> {
    if let Some(root) = override_root {
        return Ok(root);
    }
    if !os::agent_exe(bundled).is_file() {
        return Err(format!("Agenten saknas i appen ({})", bundled.display()));
    }
    Ok(bundled.to_path_buf())
}

#[cfg(unix)]
mod copy {
    use super::*;

    const DONE: &str = ".copied";

    /// Like `direct_root`, but the bundled agent is first copied to
    /// `runtime_parent/<version>` (once per version, older copies are removed).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn agent_root(
        override_root: Option<PathBuf>,
        bundled: &Path,
        runtime_parent: &Path,
        version: &str,
        copy: impl Fn(&Path, &Path) -> Result<(), String>,
    ) -> Result<PathBuf, String> {
        if let Some(root) = override_root {
            return Ok(root);
        }
        if !os::agent_exe(bundled).is_file() {
            return Err(format!("Agenten saknas i appen ({})", bundled.display()));
        }
        let target = runtime_parent.join(version);
        if target.join(DONE).is_file() {
            return Ok(target);
        }
        private_dir(runtime_parent)?;
        // An interrupted copy or an older version is replaced, not reused.
        if let Ok(entries) = std::fs::read_dir(runtime_parent) {
            for entry in entries.flatten() {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
        copy(bundled, &target)?;
        std::fs::write(target.join(DONE), version).map_err(|error| error.to_string())?;
        Ok(target)
    }

    fn private_dir(path: &Path) -> Result<(), String> {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
            .map_err(|error| error.to_string())
    }

    /// `ditto` keeps modes and symbolic links, and `--noqtn` leaves the download
    /// quarantine mark behind so the copy is not blocked by Gatekeeper.
    #[cfg(target_os = "macos")]
    pub fn ditto(from: &Path, to: &Path) -> Result<(), String> {
        let output = std::process::Command::new("/usr/bin/ditto")
            .arg("--noqtn")
            .arg(from)
            .arg(to)
            .output()
            .map_err(|error| error.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
        }
    }

    #[cfg(test)]
    pub const COPIED_MARK: &str = DONE;
}

#[cfg(unix)]
#[cfg_attr(not(target_os = "macos"), allow(unused_imports))]
pub use copy::agent_root;
#[cfg(target_os = "macos")]
pub use copy::ditto;

#[cfg(test)]
mod tests {
    use super::*;

    fn bundle(dir: &Path) -> PathBuf {
        let bundled = dir.join("Resources/jaine");
        std::fs::create_dir_all(bundled.join("bin")).unwrap();
        std::fs::write(os::agent_exe(&bundled), "x").unwrap();
        bundled
    }

    #[test]
    fn the_bundled_agent_is_used_where_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let bundled = bundle(dir.path());
        assert_eq!(direct_root(None, &bundled), Ok(bundled.clone()));
        assert!(direct_root(None, &dir.path().join("none")).is_err());
        let dev = PathBuf::from("/dev/agent");
        assert_eq!(direct_root(Some(dev.clone()), &bundled), Ok(dev));
    }
}

#[cfg(all(test, unix))]
mod copy_tests {
    use super::*;
    use std::cell::Cell;

    fn bundle(dir: &Path) -> PathBuf {
        let bundled = dir.join("Resources/jaine");
        std::fs::create_dir_all(bundled.join("bin")).unwrap();
        std::fs::write(os::agent_exe(&bundled), "x").unwrap();
        bundled
    }

    #[test]
    fn the_agent_is_copied_once_per_version_and_old_copies_go() {
        let dir = tempfile::tempdir().unwrap();
        let bundled = bundle(dir.path());
        let parent = dir.path().join("runtime");
        let copies = Cell::new(0);
        let copy = |from: &Path, to: &Path| {
            copies.set(copies.get() + 1);
            std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
            std::fs::copy(os::agent_exe(from), to.join("jaine-agent"))
                .map(|_| ())
                .map_err(|e| e.to_string())
        };
        let first = agent_root(None, &bundled, &parent, "0.5.0", copy).unwrap();
        assert_eq!(first, parent.join("0.5.0"));
        agent_root(None, &bundled, &parent, "0.5.0", copy).unwrap();
        assert_eq!(copies.get(), 1);
        agent_root(None, &bundled, &parent, "0.6.0", copy).unwrap();
        assert_eq!(copies.get(), 2);
        assert!(!parent.join("0.5.0").exists());
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&parent).unwrap().permissions().mode() & 0o077,
            0
        );
    }

    #[test]
    fn a_failed_copy_is_not_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let bundled = bundle(dir.path());
        let parent = dir.path().join("runtime");
        let failing = |_: &Path, _: &Path| Err("disk full".to_string());
        assert_eq!(
            agent_root(None, &bundled, &parent, "0.5.0", failing),
            Err("disk full".to_string())
        );
        assert!(!parent.join("0.5.0").join(copy::COPIED_MARK).exists());
    }

    #[test]
    fn a_missing_agent_and_the_development_override_are_handled() {
        let dir = tempfile::tempdir().unwrap();
        let nothing = |_: &Path, _: &Path| Ok(());
        assert!(agent_root(None, &dir.path().join("none"), dir.path(), "1", nothing).is_err());
        let dev = PathBuf::from("/dev/agent");
        assert_eq!(
            agent_root(Some(dev.clone()), dir.path(), dir.path(), "1", nothing),
            Ok(dev)
        );
    }
}
