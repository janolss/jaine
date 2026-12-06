//! Unix (macOS, and Linux for CI).

use super::EnvProfile;
use std::path::Path;
use tokio::process::Command;

/// Called first in `main`. Nothing to do on Unix.
pub(crate) fn init() {}

const PATH: &str = "/usr/bin:/bin";
const LOGIN_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

pub(crate) fn apply_base_env(command: &mut Command, profile: EnvProfile<'_>) {
    command.env_clear();
    match profile {
        EnvProfile::Modelm8 => {
            command.env("PATH", PATH).env("NODE_ENV", "production");
        }
        EnvProfile::Diagnostics => {
            command
                .env("PATH", PATH)
                .env("NODE_ENV", "production")
                .env("MODELM8_ENV", "production");
        }
        EnvProfile::CopilotRuntime { dir, interactive } => {
            command
                .env("HOME", dir)
                .env("COPILOT_HOME", dir)
                .env("XDG_CONFIG_HOME", dir.join("config"))
                .env("XDG_CACHE_HOME", dir.join("cache"))
                .env("TMPDIR", dir)
                .env("TMP", dir)
                .env("TEMP", dir)
                .env("PATH", PATH)
                .env("COPILOT_TELEMETRY_DISABLED", "true");
            if let Some((home, state)) = interactive {
                command.env("HOME", home).env("COPILOT_HOME", state);
            }
        }
        EnvProfile::CopilotLogin { home, state } => {
            command
                .env("HOME", home)
                .env("COPILOT_HOME", state)
                .env("PATH", LOGIN_PATH)
                .env("COPILOT_TELEMETRY_DISABLED", "true");
        }
        EnvProfile::Codex { state } => {
            command
                .env("HOME", state)
                .env("CODEX_HOME", state.join("codex"))
                .env("XDG_CONFIG_HOME", state.join("config"))
                .env("XDG_CACHE_HOME", state.join("cache"))
                .env("TMPDIR", state.join("tmp"))
                .env("PATH", PATH);
        }
    }
}

/// A started process and the process group it leads.
#[derive(Debug)]
pub(crate) struct ProcessTree {
    pid: Option<libc::pid_t>,
}

impl ProcessTree {
    /// Makes the process the leader of a new group. Call before `spawn`.
    pub(crate) fn prepare(command: &mut Command) {
        command.process_group(0);
    }

    /// A tree that holds nothing; `terminate` does nothing.
    pub(crate) fn empty() -> Self {
        Self { pid: None }
    }

    pub(crate) fn attach(child: &tokio::process::Child) -> Result<Self, ()> {
        child
            .id()
            .and_then(|pid| libc::pid_t::try_from(pid).ok())
            .map(|pid| Self { pid: Some(pid) })
            .ok_or(())
    }

    pub(crate) fn pid(&self) -> Option<u32> {
        self.pid.and_then(|pid| u32::try_from(pid).ok())
    }

    /// Kills the group. It is never signalled twice, since the number may be reused after
    /// the leader has been reaped.
    pub(crate) fn terminate(&mut self) -> Result<(), ()> {
        let Some(pid) = self.pid.take() else {
            return Ok(());
        };
        // macOS answers EPERM when only exited, unreaped processes remain.
        if unsafe { libc::kill(-pid, libc::SIGKILL) } == 0
            || matches!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(code) if code == libc::ESRCH
                    || (cfg!(target_os = "macos") && code == libc::EPERM)
            )
        {
            Ok(())
        } else {
            Err(())
        }
    }
}

/// Whether a process with this id exists.
pub(crate) fn is_alive(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    // Signal 0 only checks that the process exists; EPERM means it does, but is not ours.
    let found = unsafe { libc::kill(pid, 0) } == 0;
    found || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// Ends one process (SIGTERM), for tests that provoke a crash of a child.
#[cfg(test)]
pub(crate) fn kill_process(pid: u32) -> bool {
    libc::pid_t::try_from(pid).is_ok_and(|pid| unsafe { libc::kill(pid, libc::SIGTERM) } == 0)
}

/// Creates the private directory of one Copilot runtime (mode 0700).
pub(crate) fn create_private_runtime_dir(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o700).create(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn envs(command: &Command) -> std::collections::BTreeMap<String, Option<String>> {
        command
            .as_std()
            .get_envs()
            .map(|(name, value)| {
                (
                    name.to_string_lossy().into_owned(),
                    value.map(|value| value.to_string_lossy().into_owned()),
                )
            })
            .collect()
    }

    #[test]
    fn the_profiles_set_what_the_agent_always_set() {
        let mut command = Command::new("x");
        apply_base_env(&mut command, EnvProfile::Modelm8);
        let env = envs(&command);
        assert_eq!(env["PATH"].as_deref(), Some("/usr/bin:/bin"));
        assert_eq!(env["NODE_ENV"].as_deref(), Some("production"));
        assert_eq!(env.len(), 2);

        let dir = Path::new("/state/run");
        let mut command = Command::new("x");
        apply_base_env(
            &mut command,
            EnvProfile::CopilotRuntime {
                dir,
                interactive: None,
            },
        );
        let env = envs(&command);
        assert_eq!(env["HOME"].as_deref(), Some("/state/run"));
        assert_eq!(env["XDG_CACHE_HOME"].as_deref(), Some("/state/run/cache"));
        assert_eq!(env["TEMP"].as_deref(), Some("/state/run"));

        let mut command = Command::new("x");
        command.env("SYNTHETIC_SECRET", "do-not-inherit");
        apply_base_env(&mut command, EnvProfile::Codex { state: dir });
        let env = envs(&command);
        assert_eq!(env["HOME"].as_deref(), Some("/state/run"));
        assert_eq!(env["CODEX_HOME"].as_deref(), Some("/state/run/codex"));
        assert!(!env.contains_key("SYNTHETIC_SECRET"));

        let mut command = Command::new("x");
        apply_base_env(
            &mut command,
            EnvProfile::CopilotRuntime {
                dir,
                interactive: Some((Path::new("/home/u"), Path::new("/state"))),
            },
        );
        let env = envs(&command);
        assert_eq!(env["HOME"].as_deref(), Some("/home/u"));
        assert_eq!(env["COPILOT_HOME"].as_deref(), Some("/state"));
        assert_eq!(env["TMPDIR"].as_deref(), Some("/state/run"));

        let mut command = Command::new("x");
        apply_base_env(
            &mut command,
            EnvProfile::CopilotLogin {
                home: Path::new("/home/u"),
                state: Path::new("/state"),
            },
        );
        assert_eq!(
            envs(&command)["PATH"].as_deref(),
            Some("/usr/bin:/bin:/usr/sbin:/sbin")
        );
    }

    #[test]
    fn is_alive_finds_this_process_and_not_a_missing_one() {
        assert!(is_alive(std::process::id()));
        assert!(!is_alive(4_000_000_000));
    }
}
