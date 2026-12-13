//! Child processes: their environment, their process tree and whether a process is alive.
//!
//! * `apply_base_env` clears the environment of a command and sets what the profile needs.
//!   macOS: `PATH=/usr/bin:/bin`. Windows: the few `SystemRoot`-style variables that Winsock and
//!   Node need, because without `SystemRoot` nothing can use the network.
//! * `ProcessTree` ends a started process and everything it started: a process group on Unix, a
//!   job object on Windows. `terminate` is called before the process is reaped, never after.
//! * `init` is called first in `main`.
//!
//! The environment values of the profiles are part of the contract; tests compare them.

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub(crate) use unix::*;

#[cfg(not(unix))]
mod windows;
#[cfg(not(unix))]
pub(crate) use windows::*;

use std::path::Path;

/// What a child process is started for.
#[derive(Clone, Copy, Debug)]
pub(crate) enum EnvProfile<'a> {
    /// The bundled or an external modelM8 (`NODE_ENV=production`). The caller adds the
    /// operator's `TWO_C8_*` variables.
    Modelm8,
    /// `jaine-agent doctor --modelm8`: modelM8 with a placeholder backend and no secrets.
    Diagnostics,
    /// A Copilot CLI runtime with an isolated home, cache and temp directory `dir`. With
    /// `interactive`, the user's home and the private Copilot state directory are used instead
    /// of the isolated ones, so that the saved GitHub sign-in is found.
    CopilotRuntime {
        dir: &'a Path,
        interactive: Option<(&'a Path, &'a Path)>,
    },
    /// `copilot login --web-flow`.
    CopilotLogin { home: &'a Path, state: &'a Path },
    /// Codex runs with all user and application directories under private state.
    Codex { state: &'a Path },
}

/// How to start a modelM8 launcher.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Launch {
    pub program: std::path::PathBuf,
    pub args: Vec<std::ffi::OsString>,
    pub env: Vec<(std::ffi::OsString, std::ffi::OsString)>,
    pub cwd: std::path::PathBuf,
}
