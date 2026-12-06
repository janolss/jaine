//! The 2c8 address and key of the web view, kept between starts.
//!
//! The key is encrypted with a random key held in a separate private file. That
//! keeps it out of backups, logs and a copy of the settings file alone, but not
//! from a process of the same user that can read both files. Without a private
//! file system (non-Unix) nothing is kept.

use std::path::{Path, PathBuf};

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use serde::{Deserialize, Serialize};

use crate::session_disk::{read_private, replace_private};

const SETTINGS_FILE: &str = "web-2c8.json";
const KEY_FILE: &str = "web-2c8.key";
const AGENT_FILE: &str = "agent.json";
const CODEX_FILE: &str = "web-codex.json";
const MAX_BYTES: u64 = 16 * 1024;
const NONCE_LEN: usize = 12;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CodexSettings {
    enabled: bool,
}

/// A missing, invalid or non-private file always leaves Codex disabled.
pub(crate) fn codex_enabled(dir: &Path) -> bool {
    read_private(&dir.join(CODEX_FILE), MAX_BYTES)
        .and_then(|bytes| serde_json::from_slice::<CodexSettings>(&bytes).ok())
        .is_some_and(|settings| settings.enabled)
}

/// Environment policy can disable the feature but cannot grant consent.
pub(crate) fn codex_effective_enabled(dir: &Path) -> bool {
    codex_enabled_by(
        codex_enabled(dir),
        std::env::var("JAINE_CODEX_ENABLED").ok().as_deref(),
    )
}

fn codex_enabled_by(saved: bool, env: Option<&str>) -> bool {
    saved
        && !env.is_some_and(|value| {
            matches!(
                value.to_ascii_lowercase().as_str(),
                "false" | "0" | "no" | "off"
            )
        })
}

pub(crate) fn save_codex_enabled(dir: &Path, enabled: bool) -> Result<(), String> {
    let bytes =
        serde_json::to_vec(&CodexSettings { enabled }).map_err(|error| error.to_string())?;
    replace_private(&dir.join(CODEX_FILE), &bytes)
}

/// What the user has chosen for the 2c8 connection.
pub(crate) struct Saved {
    pub base_url: String,
    pub api_key: String,
    pub allow_writes: bool,
}

impl std::fmt::Debug for Saved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Saved")
            .field("base_url", &self.base_url)
            .field("api_key", &"[redacted]")
            .field("allow_writes", &self.allow_writes)
            .finish()
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct File {
    base_url: String,
    allow_writes: bool,
    /// Hex of the nonce followed by the encrypted key.
    api_key: String,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok())
        .collect()
}

fn encryption_key(dir: &Path, create: bool) -> Option<[u8; 32]> {
    let path = dir.join(KEY_FILE);
    if let Some(bytes) = read_private(&path, 64)
        && let Ok(key) = <[u8; 32]>::try_from(bytes.as_slice())
    {
        return Some(key);
    }
    if !create {
        return None;
    }
    let mut key = [0u8; 32];
    getrandom::fill(&mut key).ok()?;
    replace_private(&path, &key).ok()?;
    Some(key)
}

fn paths(dir: &Path) -> (PathBuf, PathBuf) {
    (dir.join(SETTINGS_FILE), dir.join(KEY_FILE))
}

/// Missing, damaged or undecryptable settings mean that nothing was saved.
pub(crate) fn load(dir: &Path) -> Option<Saved> {
    let (settings, _) = paths(dir);
    let file: File = serde_json::from_slice(&read_private(&settings, MAX_BYTES)?).ok()?;
    let key = encryption_key(dir, false)?;
    let sealed = unhex(&file.api_key)?;
    if sealed.len() <= NONCE_LEN {
        return None;
    }
    let (nonce, encrypted) = sealed.split_at(NONCE_LEN);
    let plain = ChaCha20Poly1305::new(Key::from_slice(&key))
        .decrypt(Nonce::from_slice(nonce), encrypted)
        .ok()?;
    Some(Saved {
        base_url: file.base_url,
        api_key: String::from_utf8(plain).ok()?,
        allow_writes: file.allow_writes,
    })
}

pub(crate) fn save(dir: &Path, saved: &Saved) -> Result<(), String> {
    let key = encryption_key(dir, true).ok_or("cannot create the encryption key")?;
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::fill(&mut nonce).map_err(|_| "no random numbers")?;
    let encrypted = ChaCha20Poly1305::new(Key::from_slice(&key))
        .encrypt(Nonce::from_slice(&nonce), saved.api_key.as_bytes())
        .map_err(|_| "cannot encrypt the key")?;
    let file = File {
        base_url: saved.base_url.clone(),
        allow_writes: saved.allow_writes,
        api_key: hex(&[nonce.as_slice(), &encrypted].concat()),
    };
    let bytes = serde_json::to_vec(&file).map_err(|error| error.to_string())?;
    replace_private(&paths(dir).0, &bytes)
}

fn remove(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
        _ => Ok(()),
    }
}

/// Removes the saved settings and the key that opened them. Both are tried
/// even if the first fails.
pub(crate) fn forget(dir: &Path) -> Result<(), String> {
    let (settings, key) = paths(dir);
    let first = remove(&settings);
    let second = remove(&key);
    first.and(second)
}

/// Tells the plugin on this computer where the running web agent is. The port
/// and the token change at every start, so the plugin reads them from here.
pub(crate) fn write_agent_file(dir: &Path, base_url: &str, token: &str) -> Result<(), String> {
    let bytes = serde_json::to_vec(&serde_json::json!({
        "baseUrl": base_url,
        "token": token,
        "pid": std::process::id(),
    }))
    .map_err(|error| error.to_string())?;
    replace_private(&dir.join(AGENT_FILE), &bytes)
}

/// Removes the file only if it still tells where this process is. Another web
/// agent may have started since and replaced it.
pub(crate) fn remove_agent_file(dir: &Path, token: &str) {
    let path = dir.join(AGENT_FILE);
    let Some(bytes) = read_private(&path, MAX_BYTES) else {
        return;
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return;
    };
    if value["pid"] == std::process::id() && value["token"] == token {
        let _ = std::fs::remove_file(path);
    }
}

/// The address of another web agent that is still running, if any. The file
/// may be left over from a crash, so the process must be alive and its port
/// must accept a connection.
pub(crate) fn running_agent(dir: &Path) -> Option<String> {
    let bytes = read_private(&dir.join(AGENT_FILE), MAX_BYTES)?;
    let value = serde_json::from_slice::<serde_json::Value>(&bytes).ok()?;
    let pid = u32::try_from(value["pid"].as_u64()?).ok()?;
    let base_url = value["baseUrl"].as_str()?;
    let address = base_url
        .strip_prefix("http://")?
        .parse::<std::net::SocketAddr>()
        .ok()?;
    if pid == std::process::id() || !address.ip().is_loopback() {
        return None;
    }
    let alive = crate::platform::process::is_alive(pid);
    (alive
        && std::net::TcpStream::connect_timeout(&address, std::time::Duration::from_millis(500))
            .is_ok())
    .then(|| base_url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("jaine-settings-{}", uuid::Uuid::new_v4()));
        crate::platform::private_fs::private_dir(&dir).unwrap();
        dir
    }

    fn sample() -> Saved {
        Saved {
            base_url: "https://example.test/mt-backend".into(),
            api_key: "secret-key-123".into(),
            allow_writes: true,
        }
    }

    #[test]
    fn codex_is_disabled_until_explicitly_enabled_and_survives_reload() {
        let dir = temp();
        assert!(!codex_enabled(&dir));
        save_codex_enabled(&dir, true).unwrap();
        assert!(codex_enabled(&dir));
        let file = std::fs::File::open(dir.join(CODEX_FILE)).unwrap();
        assert!(crate::platform::private_fs::is_private_file(&file));
        save_codex_enabled(&dir, false).unwrap();
        assert!(!codex_enabled(&dir));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn codex_environment_can_only_restrict_consent() {
        for value in [None, Some("true"), Some("1"), Some("false")] {
            assert!(!codex_enabled_by(false, value));
        }
        assert!(codex_enabled_by(true, None));
        for value in ["false", "0", "no", "OFF"] {
            assert!(!codex_enabled_by(true, Some(value)));
        }
    }

    #[test]
    fn settings_survive_a_restart_without_the_key_in_clear() {
        let dir = temp();
        save(&dir, &sample()).unwrap();
        let loaded = load(&dir).unwrap();
        assert_eq!(loaded.api_key, "secret-key-123");
        assert_eq!(loaded.base_url, "https://example.test/mt-backend");
        assert!(loaded.allow_writes);
        let file = std::fs::read_to_string(dir.join(SETTINGS_FILE)).unwrap();
        assert!(!file.contains("secret-key-123"));
        assert!(!format!("{loaded:?}").contains("secret-key-123"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_files_are_private() {
        let dir = temp();
        save(&dir, &sample()).unwrap();
        for name in [SETTINGS_FILE, KEY_FILE] {
            let file = std::fs::File::open(dir.join(name)).unwrap();
            assert!(
                crate::platform::private_fs::is_private_file(&file),
                "{name}"
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_lost_key_damaged_file_or_forgotten_setting_means_not_configured() {
        let dir = temp();
        assert!(load(&dir).is_none());
        save(&dir, &sample()).unwrap();
        std::fs::remove_file(dir.join(KEY_FILE)).unwrap();
        assert!(load(&dir).is_none());
        save(&dir, &sample()).unwrap();
        let path = dir.join(SETTINGS_FILE);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        replace_private(
            &path,
            text.replace("\"apiKey\":\"", "\"apiKey\":\"00").as_bytes(),
        )
        .unwrap();
        assert!(load(&dir).is_none());
        save(&dir, &sample()).unwrap();
        forget(&dir).unwrap();
        assert!(load(&dir).is_none());
        forget(&dir).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_running_agent_is_found_only_while_its_process_and_port_are_alive() {
        let dir = temp();
        assert_eq!(running_agent(&dir), None);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        // Our own process is never "another" agent.
        write_agent_file(&dir, &url, "tok").unwrap();
        assert_eq!(running_agent(&dir), None);
        // A live other process with an open port counts.
        let mut other = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "settings_store::tests::lingering_process"])
            .env("JAINE_TEST_LINGERING", "1")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let mut value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join(AGENT_FILE)).unwrap()).unwrap();
        value["pid"] = serde_json::json!(other.id());
        replace_private(&dir.join(AGENT_FILE), &serde_json::to_vec(&value).unwrap()).unwrap();
        assert_eq!(running_agent(&dir), Some(url));
        // A closed port means a stale file.
        drop(listener);
        assert_eq!(running_agent(&dir), None);
        drop(other.stdin.take());
        other.wait().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The child of the test above: lives until its standard input is closed.
    #[test]
    fn lingering_process() {
        if std::env::var_os("JAINE_TEST_LINGERING").is_none() {
            return;
        }
        let mut sink = Vec::new();
        let _ = std::io::Read::read_to_end(&mut std::io::stdin(), &mut sink);
    }

    #[test]
    fn the_agent_file_is_private_and_removed_again() {
        let dir = temp();
        write_agent_file(&dir, "http://127.0.0.1:1234", "tok").unwrap();
        let path = dir.join(AGENT_FILE);
        assert!(crate::platform::private_fs::is_private_file(
            &std::fs::File::open(&path).unwrap()
        ));
        let value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(value["baseUrl"], "http://127.0.0.1:1234");
        assert_eq!(value["token"], "tok");
        assert_eq!(value["pid"], std::process::id());
        remove_agent_file(&dir, "someone else");
        assert!(path.exists());
        write_agent_file(&dir, "http://127.0.0.1:1234", "tok").unwrap();
        remove_agent_file(&dir, "tok");
        assert!(!path.exists());
        // A file of another process is left alone.
        replace_private(
            &path,
            br#"{"baseUrl":"http://127.0.0.1:1","token":"tok","pid":1}"#,
        )
        .unwrap();
        remove_agent_file(&dir, "tok");
        assert!(path.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
