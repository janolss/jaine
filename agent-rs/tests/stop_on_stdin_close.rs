//! `jaine-agent web --no-browser --stop-on-stdin-close` ends cleanly when its standard input is
//! closed, which is how a supervising app without a console stops it.
//!
//! Web mode needs a distribution layout (`bin/jaine-agent`, a bundled modelM8 that passes the
//! compatibility check) next to the agent. The test builds a minimal fake one in a temp
//! directory; there is no Copilot CLI in it, which also checks that web mode starts without one.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const TARGET: Option<&str> = if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    Some("linux-x64")
} else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    Some("macos-arm64")
} else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
    Some("windows-x64")
} else {
    None
};

struct Fixture {
    root: PathBuf,
    agent: PathBuf,
}

impl Fixture {
    fn new(target: &str) -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("stdin-close-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("bin")).unwrap();
        std::fs::create_dir_all(root.join("home")).unwrap();
        let agent = root
            .join("bin")
            .join(format!("jaine-agent{}", std::env::consts::EXE_SUFFIX));
        std::fs::hard_link(env!("CARGO_BIN_EXE_jaine-agent"), &agent).unwrap();
        let modelm8 = root.join("modelm8");
        std::fs::create_dir_all(modelm8.join("bin")).unwrap();
        std::fs::create_dir_all(modelm8.join("runtime")).unwrap();
        let (launcher, node) = if cfg!(windows) {
            ("modelm8.cmd", "node.exe")
        } else {
            ("modelm8", "node")
        };
        std::fs::write(modelm8.join("bin").join(launcher), "").unwrap();
        std::fs::write(modelm8.join("runtime").join(node), "not a runtime").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(modelm8.join("bin").join(launcher), mode.clone()).unwrap();
            std::fs::set_permissions(modelm8.join("runtime").join(node), mode).unwrap();
        }
        std::fs::write(
            modelm8.join("manifest.json"),
            format!(
                r#"{{"name":"modelM8","target":"{target}","mcp":{{"transports":["stdio"]}},"compatibility":{{"jaine":"={}","jaineRevision":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}}}}"#,
                env!("CARGO_PKG_VERSION")
            ),
        )
        .unwrap();
        Self { root, agent }
    }

    fn command(&self) -> Command {
        let home = self.root.join("home");
        let mut command = Command::new(&self.agent);
        command
            .args(["web", "--no-browser", "--stop-on-stdin-close"])
            .current_dir(&self.root)
            .env_clear()
            .envs(system_env())
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .env("XDG_DATA_HOME", self.root.join("xdg-data"))
            .env("XDG_CONFIG_HOME", self.root.join("xdg-config"))
            .env("APPDATA", self.root.join("appdata"))
            .env("LOCALAPPDATA", self.root.join("localappdata"));
        if let Some(system_root) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", system_root);
        }
        command
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// `env_clear()` also removes `SystemRoot`, without which Windows programs cannot even open a
/// network socket (WSAEPROVIDERFAILEDINIT); keep it and nothing else.
fn system_env() -> Vec<(&'static str, String)> {
    ["SystemRoot"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok().map(|value| (name, value)))
        .collect()
}

fn find_agent_file(dir: &Path) -> Option<PathBuf> {
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_agent_file(&path) {
                return Some(found);
            }
        } else if path.file_name().is_some_and(|name| name == "agent.json") {
            return Some(path);
        }
    }
    None
}

#[test]
fn closing_stdin_stops_the_web_agent_cleanly() {
    let Some(target) = TARGET else {
        return;
    };
    let fixture = Fixture::new(target);
    let mut child = fixture
        .command()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let (line_sender, line_receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let _ = line_sender.send(line);
        }
    });
    let errors = std::thread::spawn(move || {
        BufReader::new(stderr)
            .lines()
            .map_while(Result::ok)
            .collect::<Vec<_>>()
            .join("\n")
    });

    // The agent has started once it prints where to open it.
    let deadline = Instant::now() + Duration::from_secs(30);
    let started = loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match line_receiver.recv_timeout(remaining) {
            Ok(line) if line.starts_with("Öppna JAIne") => break true,
            Ok(_) => {}
            Err(_) => break false,
        }
    };
    if !started {
        let _ = child.kill();
        let _ = child.wait();
        panic!("the agent did not start\n{}", errors.join().unwrap());
    }
    assert!(
        find_agent_file(&fixture.root).is_some(),
        "agent.json is written"
    );

    drop(child.stdin.take());
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the agent did not stop within 10 seconds of stdin closing");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(
        status.success(),
        "exit status {status:?}\n{}",
        errors.join().unwrap()
    );
    assert!(
        find_agent_file(&fixture.root).is_none(),
        "agent.json is removed"
    );
}
