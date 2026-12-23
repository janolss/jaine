//! The agent's HTTP API as the tray uses it. Everything goes through the
//! agent, which keeps the 2c8 key encrypted; the tray never touches the files.

use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Where the agent listens, learned from its start-up line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub base_url: String,
    pub token: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct TwoC8 {
    pub base_url: Option<String>,
    pub connected: bool,
    pub state: Option<String>,
    pub has_key: bool,
    pub allow_writes: Option<bool>,
    pub saved: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Provider {
    pub id: String,
    pub requires_login: bool,
    pub login: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    #[serde(rename = "twoC8")]
    pub two_c8: TwoC8,
    pub providers: Vec<Provider>,
    pub codex: CodexSettings,
    #[serde(rename = "keepAwake")]
    pub keep_awake: KeepAwake,
    #[serde(rename = "savedChats")]
    pub saved_chats: SavedChats,
    pub desktop: Option<Desktop>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct KeepAwake {
    pub supported: bool,
    pub enabled: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct SavedChats {
    pub enabled: bool,
}

/// The tray's own settings as the agent shows them to the web view.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct DesktopValues {
    pub autostart: bool,
    pub notify: bool,
    pub check_updates: bool,
    pub debug_log: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Desktop {
    pub values: DesktopValues,
    /// Changed in the web view and not yet taken over here.
    pub pending: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct CodexSettings {
    pub enabled: bool,
    pub available: bool,
    pub windows_sandbox: bool,
    pub sandbox_setup: Option<String>,
}

/// What happened to saved settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Saved {
    /// modelM8 was waiting for a key and has started.
    Started,
    /// modelM8 was already running; the agent has to be restarted.
    AppliesAfterRestart,
}

impl Endpoint {
    pub fn setup_codex_sandbox(&self) -> Result<(), String> {
        let reply = Self::client()
            .post(format!("{}/v1/settings/codex/sandbox", self.base_url))
            .header("Authorization", format!("Bearer {}", self.token))
            .send_empty()
            .map_err(|_| "JAIne svarar inte.".to_string())?;
        if reply.status().is_success() {
            Ok(())
        } else {
            Err(format!("Agenten svarade {}", reply.status()))
        }
    }
    pub fn save_codex(&self, enabled: bool) -> Result<(), String> {
        let mut reply = Self::client()
            .put(format!("{}/v1/settings/codex", self.base_url))
            .header("Authorization", format!("Bearer {}", self.token))
            .send_json(serde_json::json!({"enabled": enabled}))
            .map_err(|_| "Kunde inte kontakta agenten".to_string())?;
        if reply.status().is_success() {
            Ok(())
        } else {
            let status = reply.status();
            let body: serde_json::Value = reply.body_mut().read_json().unwrap_or_default();
            Err(body["error"]
                .as_str()
                .map_or_else(|| format!("Agenten svarade {status}"), str::to_owned))
        }
    }
    fn send(&self, method: &str, path: &str, body: serde_json::Value) -> Result<(), String> {
        let url = format!("{}{path}", self.base_url);
        let client = Self::client();
        let request = if method == "PUT" {
            client.put(url)
        } else {
            client.post(url)
        };
        let reply = request
            .header("Authorization", format!("Bearer {}", self.token))
            .send_json(body)
            .map_err(|_| "Kunde inte kontakta agenten".to_string())?;
        if reply.status().is_success() {
            Ok(())
        } else {
            Err(format!("Agenten svarade {}", reply.status()))
        }
    }

    pub fn save_keep_awake(&self, enabled: bool) -> Result<(), String> {
        self.send(
            "PUT",
            "/v1/settings/keep-awake",
            serde_json::json!({"enabled": enabled}),
        )
    }

    pub fn save_chat_saving(&self, saving: bool) -> Result<(), String> {
        self.send(
            "POST",
            "/simple/chats/saving",
            serde_json::json!({"saving": saving}),
        )
    }

    pub fn report_desktop(&self, values: DesktopValues) -> Result<(), String> {
        self.send("POST", "/v1/settings/desktop", serde_json::json!(values))
    }

    /// The line `jaine-agent web` prints: `Öppna JAIne: http://127.0.0.1:PORT/simple/#TOKEN`.
    pub fn from_start_line(line: &str) -> Option<Endpoint> {
        let url = line.strip_prefix("Öppna JAIne: ")?.trim();
        let (address, token) = url.split_once("/simple/#")?;
        let host = address.strip_prefix("http://127.0.0.1:")?;
        if host.is_empty() || !host.bytes().all(|b| b.is_ascii_digit()) || token.is_empty() {
            return None;
        }
        Some(Endpoint {
            base_url: address.to_string(),
            token: token.to_string(),
        })
    }

    /// The address that opens the web view already signed in.
    pub fn open_url(&self) -> String {
        format!("{}/simple/#{}", self.base_url, self.token)
    }

    fn client() -> ureq::Agent {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(5)))
            .http_status_as_error(false)
            .build()
            .into()
    }

    pub fn settings(&self) -> Result<Settings, String> {
        let mut reply = Self::client()
            .get(format!("{}/v1/settings", self.base_url))
            .header("Authorization", format!("Bearer {}", self.token))
            .call()
            .map_err(|error| error.to_string())?;
        if !reply.status().is_success() {
            return Err(format!("Agenten svarade {}", reply.status()));
        }
        reply
            .body_mut()
            .read_json::<Settings>()
            .map_err(|error| error.to_string())
    }

    /// Where the agent writes its debug log, if it has one.
    pub fn debug_log_path(&self) -> Result<Option<String>, String> {
        let mut reply = Self::client()
            .get(format!("{}/v1/debug-log?bytes=1000", self.base_url))
            .header("Authorization", format!("Bearer {}", self.token))
            .call()
            .map_err(|error| error.to_string())?;
        if !reply.status().is_success() {
            return Err(format!("Agenten svarade {}", reply.status()));
        }
        let value: serde_json::Value = reply
            .body_mut()
            .read_json()
            .map_err(|error| error.to_string())?;
        Ok(value["path"].as_str().map(str::to_owned))
    }

    /// Empties the debug log, the rotated one included.
    pub fn clear_debug_log(&self) -> Result<(), String> {
        let mut reply = Self::client()
            .delete(format!("{}/v1/debug-log", self.base_url))
            .header("Authorization", format!("Bearer {}", self.token))
            .call()
            .map_err(|error| error.to_string())?;
        if !reply.status().is_success() {
            return Err(format!("Agenten svarade {}", reply.status()));
        }
        let value: serde_json::Value = reply
            .body_mut()
            .read_json()
            .map_err(|error| error.to_string())?;
        if value["cleared"] == true {
            Ok(())
        } else {
            Err("Loggen kunde inte tömmas.".into())
        }
    }

    /// `apiKey` empty means "keep the saved key"; the agent only allows that for
    /// the address the key was saved for.
    pub fn save_2c8(
        &self,
        base_url: &str,
        api_key: Option<&str>,
        allow_writes: bool,
    ) -> Result<Saved, String> {
        let mut body = serde_json::json!({"baseUrl": base_url, "allowWrites": allow_writes});
        if let Some(key) = api_key.filter(|key| !key.is_empty()) {
            body["apiKey"] = key.into();
        }
        let mut reply = Self::client()
            .put(format!("{}/v1/settings/2c8", self.base_url))
            .header("Authorization", format!("Bearer {}", self.token))
            .send_json(&body)
            .map_err(|error| error.to_string())?;
        let status = reply.status();
        let value: serde_json::Value = reply.body_mut().read_json().unwrap_or_default();
        if !status.is_success() {
            return Err(value["error"]
                .as_str()
                .map_or_else(|| format!("Agenten svarade {status}"), str::to_string));
        }
        Ok(if value["status"] == "appliesAfterRestart" {
            Saved::AppliesAfterRestart
        } else {
            Saved::Started
        })
    }

    pub fn start_login(&self, provider: &str) -> Result<(), String> {
        let reply = Self::client()
            .post(format!("{}/v1/providers/{provider}/login", self.base_url))
            .header("Authorization", format!("Bearer {}", self.token))
            .send_empty()
            .map_err(|error| error.to_string())?;
        // 409: a sign-in is already running, which is what was asked for.
        match reply.status().as_u16() {
            200..=299 | 409 => Ok(()),
            code => Err(format!("Agenten svarade {code}")),
        }
    }
}

#[cfg(test)]
pub(crate) mod fake {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    /// Answers every request with the next canned `(status, body)` and records
    /// the request text.
    pub fn serve(replies: Vec<(u16, &'static str)>) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for (status, body) in replies {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let mut buffer = vec![0; 8192];
                let mut size = 0;
                loop {
                    let n = stream.read(&mut buffer[size..]).unwrap_or(0);
                    size += n;
                    let text = String::from_utf8_lossy(&buffer[..size]).to_string();
                    let complete = text.split_once("\r\n\r\n").is_some_and(|(head, rest)| {
                        let length = head
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length: ")
                                    .and_then(|v| v.trim().parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        rest.len() >= length
                    });
                    if n == 0 || complete {
                        break;
                    }
                }
                log.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&buffer[..size]).to_string());
                let reply = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        (url, seen)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(url: String) -> Endpoint {
        Endpoint {
            base_url: url,
            token: "tok".into(),
        }
    }

    #[test]
    fn the_start_line_gives_the_address_and_token() {
        let found = Endpoint::from_start_line("Öppna JAIne: http://127.0.0.1:51234/simple/#abc123")
            .unwrap();
        assert_eq!(found.base_url, "http://127.0.0.1:51234");
        assert_eq!(found.token, "abc123");
        assert_eq!(found.open_url(), "http://127.0.0.1:51234/simple/#abc123");
        for bad in [
            "Öppna JAIne: http://evil.test:1/simple/#abc",
            "Öppna JAIne: http://127.0.0.1:12/simple/#",
            "Öppna JAIne: http://127.0.0.1:x/simple/#abc",
            "something else",
        ] {
            assert_eq!(Endpoint::from_start_line(bad), None, "{bad}");
        }
    }

    #[test]
    fn settings_are_read_with_the_token() {
        let (url, seen) = fake::serve(vec![(
            200,
            r#"{"twoC8":{"baseUrl":"https://x.test/mt","connected":true,"state":"running","hasKey":true,"allowWrites":false,"saved":true},"providers":[{"id":"copilot-2c8-grounded","enabled":true,"requiresLogin":true,"login":"ready"}],"savedChats":{"enabled":false}}"#,
        )]);
        let settings = endpoint(url).settings().unwrap();
        assert!(settings.two_c8.connected && settings.two_c8.has_key);
        assert_eq!(settings.providers[0].login.as_deref(), Some("ready"));
        let request = seen.lock().unwrap()[0].to_ascii_lowercase();
        assert!(request.starts_with("get /v1/settings"));
        assert!(request.contains("authorization: bearer tok"));
    }

    #[test]
    fn a_saved_key_is_only_sent_when_typed() {
        let (url, seen) = fake::serve(vec![
            (202, r#"{"status":"starting","saved":true}"#),
            (202, r#"{"status":"appliesAfterRestart"}"#),
            (400, r#"{"error":"Ange API-nyckeln när adressen ändras"}"#),
        ]);
        let agent = endpoint(url);
        assert_eq!(
            agent.save_2c8("https://x.test/mt", Some("k-1"), true),
            Ok(Saved::Started)
        );
        assert_eq!(
            agent.save_2c8("https://x.test/mt", Some(""), false),
            Ok(Saved::AppliesAfterRestart)
        );
        assert_eq!(
            agent.save_2c8("https://y.test/mt", None, false),
            Err("Ange API-nyckeln när adressen ändras".to_string())
        );
        let seen = seen.lock().unwrap();
        let body = |request: &str| -> serde_json::Value {
            serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap()
        };
        assert_eq!(body(&seen[0])["apiKey"], "k-1");
        assert_eq!(body(&seen[0])["allowWrites"], true);
        assert!(body(&seen[1]).get("apiKey").is_none());
    }

    #[test]
    fn a_running_login_is_not_an_error() {
        let (url, _) = fake::serve(vec![(202, "{}"), (409, "{}"), (500, "{}")]);
        let agent = endpoint(url);
        assert!(agent.start_login("copilot-2c8-grounded").is_ok());
        assert!(agent.start_login("copilot-2c8-grounded").is_ok());
        assert!(agent.start_login("copilot-2c8-grounded").is_err());
    }
}
