//! Starts, watches and stops `jaine-agent web` as a child process.
//!
//! The agent is started with `--stop-on-stdin-close` and a piped stdin. Closing the pipe
//! is the polite request to stop (the agent stops modelM8 and Copilot and removes
//! `agent.json`), on both macOS and Windows. It also is what happens when the tray dies
//! without a chance to clean up: the operating system closes the pipe, and the agent ends
//! itself. So no signals and no search for left-over agents are needed.

use crate::agent_api::Endpoint;
use crate::os;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The arguments the agent is started with.
pub const AGENT_ARGS: [&str; 3] = ["web", "--no-browser", "--stop-on-stdin-close"];

#[derive(Default)]
struct Shared {
    endpoint: Option<Endpoint>,
    /// The last lines the agent printed on stderr, for the error message.
    errors: Vec<String>,
    /// The agent's stderr has been read to its end.
    stderr_done: bool,
}

#[derive(Default)]
pub struct Supervisor {
    child: Mutex<Option<Child>>,
    shared: Arc<Mutex<Shared>>,
}

impl Supervisor {
    /// Starts the agent from `root/bin/jaine-agent[.exe]`. Does nothing if it runs.
    pub fn start(&self, root: &Path, debug_log: bool) -> Result<(), String> {
        let mut child = self.child.lock().unwrap();
        if child.is_some() && self.exit_reason_locked(&mut child).is_none() {
            return Ok(());
        }
        *self.shared.lock().unwrap() = Shared::default();
        let mut command = Command::new(os::agent_exe(root));
        command
            .args(AGENT_ARGS)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command.env_remove("JAINE_DEBUG_LOG_FULL");
        if debug_log {
            command.env("JAINE_DEBUG_LOG", "1");
        } else {
            command.env_remove("JAINE_DEBUG_LOG");
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // No console window from a GUI app.
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut started = command
            .spawn()
            .map_err(|error| format!("Agenten kunde inte startas: {error}"))?;
        let stdout = started.stdout.take().expect("piped");
        let stderr = started.stderr.take().expect("piped");
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some(endpoint) = Endpoint::from_start_line(&line) {
                    shared.lock().unwrap().endpoint = Some(endpoint);
                }
            }
        });
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let mut shared = shared.lock().unwrap();
                shared.errors.push(line);
                let extra = shared.errors.len().saturating_sub(10);
                shared.errors.drain(..extra);
            }
            shared.lock().unwrap().stderr_done = true;
        });
        *child = Some(started);
        Ok(())
    }

    /// The address of the running agent, once it has printed it.
    pub fn endpoint(&self) -> Option<Endpoint> {
        let mut child = self.child.lock().unwrap();
        if self.exit_reason_locked(&mut child).is_some() {
            return None;
        }
        self.shared.lock().unwrap().endpoint.clone()
    }

    /// Why the agent is not running, or `None` while it runs.
    pub fn exit_reason(&self) -> Option<String> {
        self.exit_reason_locked(&mut self.child.lock().unwrap())
    }

    fn exit_reason_locked(&self, child: &mut Option<Child>) -> Option<String> {
        let Some(process) = child else {
            return Some("Agenten är inte startad".into());
        };
        let status = process.try_wait().ok().flatten()?;
        // Its last words may still be on their way through the pipe.
        let deadline = Instant::now() + Duration::from_millis(500);
        while !self.shared.lock().unwrap().stderr_done && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        let last = self.shared.lock().unwrap().errors.last().cloned();
        *child = None;
        Some(match last {
            Some(line) => format!("Agenten avslutades ({status}): {line}"),
            None => format!("Agenten avslutades ({status})"),
        })
    }

    /// Asks the agent to shut down by closing its stdin, waits up to `wait` for it to end,
    /// and kills it if it has not. `Ok` means that the process is gone (it has been waited
    /// for); `Err` that it could not be ended, in which case it may still be running.
    pub fn stop(&self, wait: Duration) -> Result<(), String> {
        let Some(mut process) = self.child.lock().unwrap().take() else {
            return Ok(());
        };
        drop(process.stdin.take());
        let deadline = Instant::now() + wait;
        while Instant::now() < deadline {
            if process.try_wait().ok().flatten().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if process.try_wait().ok().flatten().is_none() {
            if let Err(error) = process.kill() {
                // Put it back, so that it is still watched and can be stopped again.
                *self.child.lock().unwrap() = Some(process);
                return Err(format!("Agenten gick inte att stoppa: {error}"));
            }
            process
                .wait()
                .map_err(|error| format!("Agenten gick inte att stoppa: {error}"))?;
        }
        self.shared.lock().unwrap().endpoint = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The program built from `examples/fake-agent.rs`, which `cargo test` builds before
    /// it runs the tests. It is found in the `examples` folder next to the test program's
    /// `deps` folder; the folders above the test program are searched, because where
    /// exactly cargo runs it from differs between versions.
    fn fake_agent_program() -> std::path::PathBuf {
        let name = format!("fake-agent{}", std::env::consts::EXE_SUFFIX);
        let exe = std::env::current_exe().unwrap();
        exe.ancestors()
            .map(|dir| dir.join("examples").join(&name))
            .find(|candidate| candidate.is_file())
            .unwrap_or_else(|| panic!("examples/{name} is not built (looked above {exe:?})"))
    }

    /// Writing a program file while another thread starts a program makes the start fail
    /// on Linux with "Text file busy" (the child inherits the open file for a moment), so
    /// the copying and the starting of the tests do not overlap.
    static SPAWNING: Mutex<()> = Mutex::new(());

    fn start(supervisor: &Supervisor, dir: &Path) -> Result<(), String> {
        let _guard = SPAWNING.lock().unwrap_or_else(|e| e.into_inner());
        supervisor.start(dir, false)
    }

    /// A distribution folder whose agent is the fake one, behaving as `mode`.
    fn distribution(dir: &Path, mode: &str) {
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let _guard = SPAWNING.lock().unwrap_or_else(|e| e.into_inner());
        std::fs::copy(fake_agent_program(), os::agent_exe(dir)).unwrap();
        std::fs::write(bin.join("mode"), mode).unwrap();
    }

    fn wait_for<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if let Some(found) = check() {
                return found;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("timed out waiting for {what}");
    }

    #[test]
    fn the_address_is_learned_from_the_start_line_and_closing_stdin_stops_the_agent() {
        let dir = tempfile::tempdir().unwrap();
        distribution(dir.path(), "run");
        let supervisor = Supervisor::default();
        start(&supervisor, dir.path()).unwrap();
        let endpoint = wait_for("the address", || supervisor.endpoint());
        assert_eq!(endpoint.base_url, "http://127.0.0.1:4321");
        assert_eq!(supervisor.exit_reason(), None);
        // Starting again while it runs does nothing.
        start(&supervisor, dir.path()).unwrap();
        let started = Instant::now();
        assert_eq!(supervisor.stop(Duration::from_secs(5)), Ok(()));
        // It ended by itself, not by being killed after the wait.
        assert!(started.elapsed() < Duration::from_secs(4));
        assert!(supervisor.endpoint().is_none());
        assert!(supervisor.exit_reason().is_some());
        // Stopping what is not running is fine.
        assert_eq!(supervisor.stop(Duration::from_secs(1)), Ok(()));
    }

    #[test]
    fn a_crash_is_reported_with_the_last_error_line() {
        let dir = tempfile::tempdir().unwrap();
        distribution(dir.path(), "crash");
        let supervisor = Supervisor::default();
        start(&supervisor, dir.path()).unwrap();
        let reason = wait_for("the exit", || {
            supervisor
                .exit_reason()
                .filter(|reason| reason.contains("boom"))
        });
        assert!(reason.contains("boom: no modelM8"));
        // It can be started again afterwards.
        start(&supervisor, dir.path()).unwrap();
        supervisor.stop(Duration::from_secs(1)).unwrap();
    }

    #[test]
    fn an_agent_that_ignores_the_request_is_killed() {
        let dir = tempfile::tempdir().unwrap();
        distribution(dir.path(), "ignore-stdin");
        let supervisor = Supervisor::default();
        start(&supervisor, dir.path()).unwrap();
        wait_for("the address", || supervisor.endpoint());
        let started = Instant::now();
        assert_eq!(supervisor.stop(Duration::from_millis(300)), Ok(()));
        assert!(started.elapsed() >= Duration::from_millis(300));
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(supervisor.exit_reason().is_some());
    }

    #[test]
    fn a_missing_binary_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(start(&Supervisor::default(), dir.path()).is_err());
    }
}
