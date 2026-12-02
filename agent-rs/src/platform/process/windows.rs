//! Windows. `init`, `ProcessTree` and the private runtime directory are filled in by track C3
//! (job objects); until then they do nothing or fail closed.

use super::EnvProfile;
use std::path::Path;
use tokio::process::Command;

/// Called first in `main`. Track C3 puts the agent in a job object that ends every
/// descendant when the agent ends.
pub(crate) fn init() {}

fn inherited(command: &mut Command, names: &[&str]) {
    for name in names {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
}

/// The variables Winsock, Node and the Windows loader need; without `SystemRoot` nothing
/// can use the network.
fn system(command: &mut Command) {
    inherited(
        command,
        &[
            "SystemRoot",
            "windir",
            "SystemDrive",
            "ComSpec",
            "PATHEXT",
            "NUMBER_OF_PROCESSORS",
            "PROCESSOR_ARCHITECTURE",
        ],
    );
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let root = std::path::PathBuf::from(root);
    let path = std::env::join_paths([
        root.join("System32"),
        root.clone(),
        root.join(r"System32\Wbem"),
    ]);
    if let Ok(path) = path {
        command.env("PATH", path);
    }
}

pub(crate) fn apply_base_env(command: &mut Command, profile: EnvProfile<'_>) {
    command.env_clear();
    system(command);
    match profile {
        EnvProfile::Modelm8 => {
            command.env("NODE_ENV", "production");
        }
        EnvProfile::Diagnostics => {
            command
                .env("NODE_ENV", "production")
                .env("MODELM8_ENV", "production");
        }
        EnvProfile::CopilotRuntime { dir, interactive } => {
            command
                .env("USERPROFILE", dir)
                .env("HOME", dir)
                .env("COPILOT_HOME", dir)
                .env("APPDATA", dir.join("config"))
                .env("LOCALAPPDATA", dir.join("cache"))
                .env("XDG_CONFIG_HOME", dir.join("config"))
                .env("XDG_CACHE_HOME", dir.join("cache"))
                .env("TMP", dir)
                .env("TEMP", dir)
                .env("COPILOT_TELEMETRY_DISABLED", "true");
            if let Some((home, state)) = interactive {
                inherited(
                    command,
                    &["HOMEDRIVE", "HOMEPATH", "APPDATA", "LOCALAPPDATA"],
                );
                command
                    .env("USERPROFILE", home)
                    .env("HOME", home)
                    .env("COPILOT_HOME", state);
            }
        }
        EnvProfile::CopilotLogin { home, state } => {
            inherited(
                command,
                &[
                    "HOMEDRIVE",
                    "HOMEPATH",
                    "APPDATA",
                    "LOCALAPPDATA",
                    "TEMP",
                    "TMP",
                ],
            );
            command
                .env("USERPROFILE", home)
                .env("HOME", home)
                .env("COPILOT_HOME", state)
                .env("COPILOT_TELEMETRY_DISABLED", "true");
        }
    }
}

/// A started process and what it started. Track C3 makes this a job object.
#[derive(Debug)]
pub(crate) struct ProcessTree;

impl ProcessTree {
    pub(crate) fn prepare(_: &mut Command) {}

    pub(crate) fn empty() -> Self {
        Self
    }

    pub(crate) fn attach(_: &tokio::process::Child) -> Result<Self, ()> {
        Ok(Self)
    }

    pub(crate) fn pid(&self) -> Option<u32> {
        None
    }

    pub(crate) fn terminate(&mut self) -> Result<(), ()> {
        Ok(())
    }
}

/// Whether a process with this id exists.
pub(crate) fn is_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    const STILL_ACTIVE: u32 = 259;
    // SAFETY: plain Win32 calls; the handle is closed before returning.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return false;
        }
        let mut code = 0u32;
        let known = GetExitCodeProcess(handle, &mut code) != 0;
        CloseHandle(handle);
        known && code == STILL_ACTIVE
    }
}

/// Track A (private directories) and C3 fill this in; until then no runtime can start.
pub(crate) fn create_private_runtime_dir(_: &Path) -> std::io::Result<()> {
    Err(std::io::Error::other(
        "private directories are not supported on this platform yet",
    ))
}
