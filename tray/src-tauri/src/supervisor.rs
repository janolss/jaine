//! Starts, watches and stops `jaine-agent web` as a child process.

use crate::agent_api::Endpoint;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Shared {
    endpoint: Option<Endpoint>,
    /// The last lines the agent printed on stderr, for the error message.
    errors: Vec<String>,
}

#[derive(Default)]
pub struct Supervisor {
    child: Mutex<Option<Child>>,
    shared: Arc<Mutex<Shared>>,
}

impl Supervisor {
    /// Starts the agent from `root/bin/jaine-agent`. Does nothing if it runs.
    pub fn start(&self, root: &Path) -> Result<(), String> {
        let mut child = self.child.lock().unwrap();
        if child.is_some() && self.exit_reason_locked(&mut child).is_none() {
            return Ok(());
        }
        *self.shared.lock().unwrap() = Shared::default();
        let mut started = Command::new(root.join("bin/jaine-agent"))
            .args(["web", "--no-browser"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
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
        let last = self.shared.lock().unwrap().errors.last().cloned();
        *child = None;
        Some(match last {
            Some(line) => format!("Agenten avslutades ({status}): {line}"),
            None => format!("Agenten avslutades ({status})"),
        })
    }

    /// Asks the agent to shut down (it stops modelM8 and Copilot and removes
    /// `agent.json`), and ends it if it has not done so after `wait`.
    pub fn stop(&self, wait: Duration) {
        let Some(mut process) = self.child.lock().unwrap().take() else {
            return;
        };
        // SAFETY: SIGTERM to a child process this struct started.
        unsafe { libc::kill(process.id() as i32, libc::SIGTERM) };
        let deadline = Instant::now() + wait;
        while Instant::now() < deadline {
            if process.try_wait().ok().flatten().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if process.try_wait().ok().flatten().is_none() {
            let _ = process.kill();
        }
        let _ = process.wait();
        self.shared.lock().unwrap().endpoint = None;
    }
}

/// Ends an agent that a killed or crashed tray left running, so that the new one
/// can start (a second web agent is refused while `agent.json` points to a live
/// one). Only an agent started from `agent` is ended; another JAIne, such as one
/// started in a terminal from elsewhere, is left alone and its start refused as
/// before. True if one was ended.
pub fn stop_orphan(data_dir: &Path, agent: &Path, wait: Duration) -> bool {
    let Some(pid) = std::fs::read(data_dir.join("agent.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|value| value["pid"].as_i64())
        .and_then(|pid| i32::try_from(pid).ok())
        .filter(|pid| *pid > 1)
    else {
        return false;
    };
    // SAFETY: signal 0 only checks that the process exists.
    let alive = |pid: i32| unsafe { libc::kill(pid, 0) } == 0;
    if !alive(pid) || !runs(pid, agent) {
        return false;
    }
    // SAFETY: SIGTERM to the process that agent.json names, which is checked above.
    unsafe { libc::kill(pid, libc::SIGTERM) };
    let deadline = Instant::now() + wait;
    while alive(pid) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    if alive(pid) {
        // SAFETY: as above.
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
    true
}

/// Whether the process was started from this program file. A script shows up
/// through its interpreter, so the whole command line is looked at.
fn runs(pid: i32, agent: &Path) -> bool {
    let Ok(output) = Command::new("/bin/ps")
        .args(["-o", "command=", "-p", &pid.to_string()])
        .output()
    else {
        return false;
    };
    let command = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let path = agent.to_string_lossy();
    command.starts_with(path.as_ref()) || command.contains(&format!(" {path}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn fake_agent(dir: &Path, script: &str) {
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        let path = dir.join("bin/jaine-agent");
        std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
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
    fn the_address_is_learned_from_the_start_line_and_the_agent_stops_on_request() {
        let dir = tempfile::tempdir().unwrap();
        fake_agent(
            dir.path(),
            r#"[ "$1 $2" = "web --no-browser" ] || exit 3
echo "Öppna JAIne: http://127.0.0.1:4321/simple/#tok"
trap 'exit 0' TERM
while true; do sleep 0.05; done"#,
        );
        let supervisor = Supervisor::default();
        supervisor.start(dir.path()).unwrap();
        let endpoint = wait_for("the address", || supervisor.endpoint());
        assert_eq!(endpoint.base_url, "http://127.0.0.1:4321");
        assert_eq!(supervisor.exit_reason(), None);
        supervisor.stop(Duration::from_secs(5));
        assert!(supervisor.endpoint().is_none());
        assert!(supervisor.exit_reason().is_some());
    }

    #[test]
    fn a_crash_is_reported_with_the_last_error_line() {
        let dir = tempfile::tempdir().unwrap();
        fake_agent(dir.path(), "echo 'boom: no modelM8' >&2\nexit 1");
        let supervisor = Supervisor::default();
        supervisor.start(dir.path()).unwrap();
        let reason = wait_for("the exit", || {
            supervisor
                .exit_reason()
                .filter(|reason| reason.contains("boom"))
        });
        assert!(reason.contains("boom: no modelM8"));
        // It can be started again afterwards.
        supervisor.start(dir.path()).unwrap();
        supervisor.stop(Duration::from_secs(1));
    }

    #[test]
    fn an_agent_that_ignores_the_request_is_ended() {
        let dir = tempfile::tempdir().unwrap();
        fake_agent(dir.path(), "trap '' TERM\nwhile true; do sleep 0.05; done");
        let supervisor = Supervisor::default();
        supervisor.start(dir.path()).unwrap();
        let started = Instant::now();
        supervisor.stop(Duration::from_millis(300));
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(supervisor.exit_reason().is_some());
    }

    fn write_agent_file(data: &Path, pid: u32) {
        std::fs::write(
            data.join("agent.json"),
            format!(r#"{{"baseUrl":"http://127.0.0.1:1","token":"t","pid":{pid}}}"#),
        )
        .unwrap();
    }

    /// Reaps the child when it ends, as its real parent (the old tray) is gone.
    fn reaped(mut child: std::process::Child) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || {
            let _ = child.wait();
        })
    }

    #[test]
    fn an_agent_left_by_an_earlier_tray_is_ended_but_another_one_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        std::fs::create_dir(&data).unwrap();
        let root = dir.path().join("with space/root");
        fake_agent(&root, "trap 'exit 0' TERM\nwhile true; do sleep 0.05; done");
        let agent = root.join("bin/jaine-agent");
        // No file, or a stale one, means nothing to end.
        assert!(!stop_orphan(&data, &agent, Duration::from_secs(1)));
        write_agent_file(&data, 999_999);
        assert!(!stop_orphan(&data, &agent, Duration::from_secs(1)));

        let ours = Command::new(&agent).spawn().unwrap();
        let pid = ours.id();
        let reaper = reaped(ours);
        write_agent_file(&data, pid);
        assert!(stop_orphan(&data, &agent, Duration::from_secs(5)));
        reaper.join().unwrap();
        assert_eq!(unsafe { libc::kill(pid as i32, 0) }, -1);

        // A process that is not this agent is left alone.
        let other = Command::new("sleep").arg("30").spawn().unwrap();
        let other_pid = other.id();
        write_agent_file(&data, other_pid);
        assert!(!stop_orphan(&data, &agent, Duration::from_secs(1)));
        assert_eq!(unsafe { libc::kill(other_pid as i32, 0) }, 0);
        let mut other = other;
        other.kill().unwrap();
        other.wait().unwrap();
    }

    #[test]
    fn a_missing_binary_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Supervisor::default().start(dir.path()).is_err());
    }
}
