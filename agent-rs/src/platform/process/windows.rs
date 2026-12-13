//! Windows: job objects for the process tree, the environment profiles and liveness checks.

use super::EnvProfile;
use std::path::Path;
use tokio::process::Command;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::Threading::{
    CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, GetCurrentProcess,
};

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
    // Without SystemRoot Winsock cannot start, so it is always set.
    command.env("SystemRoot", &root);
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
        EnvProfile::Codex { state } => {
            command
                .env("USERPROFILE", state)
                .env("HOME", state)
                .env("CODEX_HOME", state.join("codex"))
                .env("APPDATA", state.join("config"))
                .env("LOCALAPPDATA", state.join("cache"))
                .env("TMP", state.join("tmp"))
                .env("TEMP", state.join("tmp"));
        }
    }
}

/// An owned job object handle.
#[derive(Debug)]
struct JobHandle(HANDLE);

// SAFETY: a job object handle is a plain kernel handle; it may be used from any thread.
unsafe impl Send for JobHandle {}
unsafe impl Sync for JobHandle {}

impl Drop for JobHandle {
    fn drop(&mut self) {
        // SAFETY: the handle is owned by this value and closed exactly once.
        unsafe { CloseHandle(self.0) };
    }
}

/// With `kill_on_close` the job ends its processes when its last handle closes.
fn create_job(kill_on_close: bool) -> Option<JobHandle> {
    // SAFETY: no security attributes and no name; the result is checked.
    let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if handle.is_null() {
        return None;
    }
    let job = JobHandle(handle);
    if !kill_on_close {
        return Some(job);
    }
    // SAFETY: an all-zero JOBOBJECT_EXTENDED_LIMIT_INFORMATION is a valid value.
    let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: `info` is a live, correctly sized structure of the class that is named.
    let set = unsafe {
        SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            (&raw const info).cast(),
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    (set != 0).then_some(job)
}

/// Called first in `main`. Puts the agent in a job object that ends every descendant when the
/// agent ends (even if it crashes). If the agent already is in a job that forbids this, a
/// warning is logged and the agent runs without it.
pub(crate) fn init() {
    let Some(job) = create_job(true) else {
        tracing::warn!("cannot create a job object; child processes may outlive the agent");
        return;
    };
    // SAFETY: the pseudo handle of the current process is always valid.
    if unsafe { AssignProcessToJobObject(job.0, GetCurrentProcess()) } == 0 {
        tracing::warn!(
            "cannot put the agent in a job object ({}); child processes may outlive the agent",
            std::io::Error::last_os_error()
        );
        return;
    }
    // The job must stay open as long as the agent runs: closing it would end the agent.
    std::mem::forget(job);
}

/// A started process and what it started: a job object nested in the agent's own.
///
/// Grandchildren that the process starts before `attach` has run stay in the agent's job only
/// and end when the agent ends.
#[derive(Debug)]
pub(crate) struct ProcessTree {
    job: Option<JobHandle>,
    pid: Option<u32>,
}

impl ProcessTree {
    /// Gives the process its own process group and no console window. Call before `spawn`.
    pub(crate) fn prepare(command: &mut Command) {
        command.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }

    /// A tree that holds nothing; `terminate` does nothing.
    pub(crate) fn empty() -> Self {
        Self {
            job: None,
            pid: None,
        }
    }

    /// Puts the started process in a new job object.
    pub(crate) fn attach(child: &tokio::process::Child) -> Result<Self, ()> {
        let pid = child.id().ok_or(())?;
        let process = child.raw_handle().ok_or(())?;
        let job = create_job(false).ok_or(())?;
        // SAFETY: both handles are valid; the child handle is owned by `child`.
        if unsafe { AssignProcessToJobObject(job.0, process as HANDLE) } == 0 {
            return Err(());
        }
        Ok(Self {
            job: Some(job),
            pid: Some(pid),
        })
    }

    pub(crate) fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// Ends the process and everything in its job. It is done once; the handle is closed when
    /// the tree is dropped.
    pub(crate) fn terminate(&mut self) -> Result<(), ()> {
        self.pid = None;
        let Some(job) = self.job.take() else {
            return Ok(());
        };
        // SAFETY: the handle is valid until `job` is dropped below.
        if unsafe { TerminateJobObject(job.0, 1) } == 0 {
            return Err(());
        }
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

/// Ends one process, for tests that provoke a crash of a child.
#[cfg(test)]
pub(crate) fn kill_process(pid: u32) -> bool {
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};
    // SAFETY: plain Win32 calls; the handle is closed before returning.
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if handle.is_null() {
            return false;
        }
        let done = TerminateProcess(handle, 1) != 0;
        CloseHandle(handle);
        done
    }
}

/// Creates the private directory of one Copilot runtime. Its parent already exists. The
/// directory must be new, as on Unix.
pub(crate) fn create_private_runtime_dir(path: &Path) -> std::io::Result<()> {
    if path.symlink_metadata().is_ok() {
        return Err(std::io::ErrorKind::AlreadyExists.into());
    }
    crate::platform::private_fs::private_dir(path).map_err(std::io::Error::other)
}

#[cfg(test)]
#[path = "windows_tests.rs"]
mod tests;
