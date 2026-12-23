//! Keeps the computer from sleeping while an IMS run works, when the user wants that.
//!
//! macOS only: `caffeinate` holds off idle sleep and is tied to this process, so it cannot
//! outlive it. The display may still sleep, and a closed lid still puts the computer to sleep.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard};

use serde::{Deserialize, Serialize};

use crate::session_disk::{read_private, replace_private};

const FILE: &str = "web-awake.json";

pub(crate) const SUPPORTED: bool = cfg!(target_os = "macos");

#[derive(Serialize, Deserialize)]
struct Setting {
    enabled: bool,
}

/// On unless the user has turned it off.
pub(crate) fn enabled(dir: &Path) -> bool {
    read_private(&dir.join(FILE), 1024)
        .and_then(|bytes| serde_json::from_slice::<Setting>(&bytes).ok())
        .is_none_or(|setting| setting.enabled)
}

/// Saves the choice and applies it at once to runs that are working.
pub(crate) fn save(dir: &Path, enabled: bool) -> Result<(), String> {
    let bytes = serde_json::to_vec(&Setting { enabled }).map_err(|error| error.to_string())?;
    replace_private(&dir.join(FILE), &bytes)?;
    keeper().apply(start);
    Ok(())
}

#[derive(Default)]
struct Keeper {
    /// The data directory of every run that is working.
    working: Vec<PathBuf>,
    child: Option<Child>,
}

impl Keeper {
    /// Starts or stops the helper so that it runs exactly while it is wanted.
    fn apply(&mut self, start: impl FnOnce() -> Option<Child>) {
        let wanted = self.working.iter().any(|dir| enabled(dir));
        // A helper that has ended by itself is started again.
        if let Some(child) = &mut self.child
            && !matches!(child.try_wait(), Ok(None))
        {
            self.child = None;
        }
        if wanted {
            if self.child.is_none() {
                self.child = start();
            }
        } else if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

static KEEPER: Mutex<Keeper> = Mutex::new(Keeper {
    working: Vec::new(),
    child: None,
});

fn keeper() -> MutexGuard<'static, Keeper> {
    KEEPER.lock().unwrap_or_else(|held| held.into_inner())
}

fn start() -> Option<Child> {
    // Tests run many drives; they must not change how the computer sleeps.
    if !SUPPORTED || cfg!(test) {
        return None;
    }
    Command::new("/usr/bin/caffeinate")
        .args(["-i", "-w", &std::process::id().to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .inspect_err(|error| tracing::warn!(%error, "could not keep the computer awake"))
        .ok()
}

/// Held while a run works.
pub(crate) struct Working(PathBuf);

impl Working {
    pub(crate) fn new(dir: &Path) -> Self {
        let mut keeper = keeper();
        keeper.working.push(dir.to_owned());
        keeper.apply(start);
        Self(dir.to_owned())
    }
}

impl Drop for Working {
    fn drop(&mut self) {
        let mut keeper = keeper();
        if let Some(at) = keeper.working.iter().position(|dir| *dir == self.0) {
            keeper.working.swap_remove(at);
        }
        keeper.apply(start);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn helper() -> Option<Child> {
        Command::new("/bin/sleep").arg("30").spawn().ok()
    }

    #[test]
    fn the_helper_runs_only_while_a_run_works_and_the_user_wants_it() {
        let dir = std::env::temp_dir().join(format!("jaine-awake-{}", uuid::Uuid::new_v4()));
        crate::platform::private_fs::private_dir(&dir).unwrap();
        assert!(enabled(&dir), "on until turned off");
        let mut keeper = Keeper::default();
        keeper.apply(helper);
        assert!(keeper.child.is_none(), "nothing works");
        keeper.working.push(dir.clone());
        keeper.apply(helper);
        let pid = keeper.child.as_ref().unwrap().id();
        keeper.apply(helper);
        assert_eq!(keeper.child.as_ref().unwrap().id(), pid, "one helper");
        replace_private(&dir.join(FILE), br#"{"enabled":false}"#).unwrap();
        keeper.apply(helper);
        assert!(keeper.child.is_none(), "turned off while working");
        replace_private(&dir.join(FILE), br#"{"enabled":true}"#).unwrap();
        keeper.apply(helper);
        assert!(keeper.child.is_some());
        keeper.working.clear();
        keeper.apply(helper);
        assert!(keeper.child.is_none(), "the run has stopped");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
