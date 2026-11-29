use std::{path::PathBuf, process::Stdio, time::Duration};

use copilot_sdk::rpc::{
    HistoryImportAssistantMessage, HistoryImportConversationEvent,
    HistoryImportConversationEventAssistantMessage, HistoryImportConversationEventUserMessage,
    HistoryImportUserMessage, SessionHistoryImportConversationParams,
};
use copilot_sdk::{Client, ClientMode, CreateSessionOptions};
use tokio::process::Command;

use crate::{
    config::ConfigError,
    sessions::{self, ChatLease, TurnRole},
};

#[derive(Clone)]
pub struct Config {
    cli: PathBuf,
    state: PathBuf,
    model: String,
    token: String,
    timeout: Duration,
    #[cfg(test)]
    provider_url: Option<String>,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CopilotConfig")
            .field("model", &self.model)
            .finish_non_exhaustive()
    }
}

pub fn config_from_env() -> Result<Option<Config>, ConfigError> {
    let invalid = |name: &str| ConfigError::Invalid(name.into());
    match std::env::var("JAINE_COPILOT_CHAT").as_deref() {
        Err(std::env::VarError::NotPresent) | Ok("false") => return Ok(None),
        Ok("true") => {}
        _ => return Err(invalid("JAINE_COPILOT_CHAT")),
    }
    let required = |name: &str| {
        std::env::var(name)
            .ok()
            .filter(|v| !v.is_empty())
            .ok_or_else(|| ConfigError::Missing(name.into()))
    };
    let cli = PathBuf::from(required("JAINE_COPILOT_CLI")?);
    let state = PathBuf::from(required("JAINE_COPILOT_STATE")?);
    let model = required("JAINE_COPILOT_MODEL")?;
    let token = required("JAINE_COPILOT_TOKEN")?;
    if !cli.is_absolute() || !verified_cli(&cli) {
        return Err(invalid("JAINE_COPILOT_CLI"));
    }
    if !state.is_absolute() || !private_directory(&state) {
        return Err(invalid("JAINE_COPILOT_STATE"));
    }
    sessions::ModelSelection {
        provider: "copilot-chat-only".into(),
        model: model.clone(),
    }
    .validate()
    .map_err(|_| invalid("JAINE_COPILOT_MODEL"))?;
    let millis = std::env::var("JAINE_COPILOT_TIMEOUT_MS")
        .unwrap_or_else(|_| "120000".into())
        .parse::<u64>()
        .map_err(|_| invalid("JAINE_COPILOT_TIMEOUT_MS"))?;
    if !(1000..=300_000).contains(&millis) {
        return Err(invalid("JAINE_COPILOT_TIMEOUT_MS"));
    }
    Ok(Some(Config {
        cli,
        state,
        model,
        token,
        timeout: Duration::from_millis(millis),
        #[cfg(test)]
        provider_url: None,
    }))
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn verified_cli(path: &std::path::Path) -> bool {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut hash = Sha256::new();
    let mut buffer = [0; 65536];
    loop {
        let Ok(n) = file.read(&mut buffer) else {
            return false;
        };
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    hash.finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>()
        == "154302a5260fa6970b9ff5e887bf3fbc37b42363ac2ba8a9b8ecd99ed261a13a"
}

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
fn verified_cli(_: &std::path::Path) -> bool {
    false
}

#[cfg(unix)]
fn private_directory(path: &std::path::Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(path)
        .is_ok_and(|m| m.is_dir() && m.uid() == unsafe { libc::geteuid() } && m.mode() & 0o077 == 0)
}

#[cfg(not(unix))]
fn private_directory(_: &std::path::Path) -> bool {
    false
}

impl Config {
    pub fn model(&self) -> &str {
        &self.model
    }
}

pub async fn chat(
    config: Config,
    session_id: String,
    message: String,
    _lease: ChatLease,
) -> Result<String, String> {
    let history = sessions::get_session_turns(&session_id)?;
    let result = run(&config, &message, history).await?;
    sessions::append_session_turn(&session_id, TurnRole::User, &message)?;
    sessions::append_session_turn(&session_id, TurnRole::Assistant, &result)?;
    Ok(result)
}

async fn run(
    config: &Config,
    message: &str,
    history: Vec<sessions::ChatTurn>,
) -> Result<String, String> {
    if !private_directory(&config.state) {
        return Err("Copilot runtime unavailable".into());
    }
    let dir = config.state.join(uuid::Uuid::new_v4().to_string());
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .map_err(|_| "Copilot runtime unavailable")?;
    }
    #[cfg(not(unix))]
    return Err("Copilot runtime unavailable".into());
    let result = run_in_dir(config, message, history, &dir).await;
    if std::fs::remove_dir_all(&dir).is_err() {
        return Err("Copilot runtime cleanup failed".into());
    }
    result
}

async fn run_in_dir(
    config: &Config,
    message: &str,
    history: Vec<sessions::ChatTurn>,
    dir: &std::path::Path,
) -> Result<String, String> {
    let mut command = Command::new(&config.cli);
    command
        .args(["--server", "--stdio", "--no-auto-update", "--no-auto-login"])
        .current_dir(dir)
        .env_clear()
        .env("HOME", dir)
        .env("COPILOT_HOME", dir)
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("XDG_CACHE_HOME", dir.join("cache"))
        .env("TMPDIR", dir)
        .env("TMP", dir)
        .env("TEMP", dir)
        .env("PATH", "/usr/bin:/bin")
        .env("COPILOT_TELEMETRY_DISABLED", "true")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(test)]
    let authenticate = config.provider_url.is_none();
    #[cfg(not(test))]
    let authenticate = true;
    if authenticate {
        command
            .args(["--auth-token-env", "COPILOT_SDK_AUTH_TOKEN"])
            .env("COPILOT_SDK_AUTH_TOKEN", &config.token);
    }
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command.spawn().map_err(|_| "Copilot runtime unavailable")?;
    let (stdout, stdin) = match (child.stdout.take(), child.stdin.take()) {
        (Some(stdout), Some(stdin)) => (stdout, stdin),
        _ => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err("Copilot runtime unavailable".into());
        }
    };
    let work = async {
        let client = Client::from_streams(ClientMode::Empty, stdout, stdin, dir.to_path_buf())
            .map_err(|_| ())?;
        client.verify_protocol_version().await.map_err(|_| ())?;
        let options = CreateSessionOptions::default()
            .with_model(&config.model)
            .with_working_directory(dir)
            .with_config_directory(dir)
            .with_enable_config_discovery(false)
            .with_tools(|t| t.with_available_tools(Vec::<String>::new()))
            .with_permissions(|p| p.deny_all_permissions())
            .with_execution(|e| e.with_max_tool_turns(1))
            .with_github(|g| g.with_telemetry_enabled(false));
        #[cfg(test)]
        let options = if let Some(url) = &config.provider_url {
            let provider = copilot_sdk::NamedProviderConfig::new("fixture", url)
                .with_provider_type("openai")
                .with_wire_api("completions");
            let model = copilot_sdk::ProviderModelConfig::new(&config.model, "fixture")
                .with_model_id(&config.model)
                .with_wire_model(&config.model);
            options
                .with_inference(|i| {
                    i.with_providers(vec![provider])
                        .with_models(vec![model])
                        .with_default_provider("fixture")
                })
                .with_github(|g| {
                    g.with_capi(copilot_sdk::CapiSessionOptions::new().with_enabled(false))
                })
        } else {
            options
        };
        let session = client.create_session(options).await.map_err(|_| ())?;
        if !history.is_empty() {
            let events = history
                .into_iter()
                .map(|turn| match turn.role {
                    TurnRole::User => HistoryImportConversationEvent::UserMessage(
                        HistoryImportConversationEventUserMessage {
                            data: HistoryImportUserMessage {
                                content: turn.content,
                                ..Default::default()
                            },
                            ..Default::default()
                        },
                    ),
                    TurnRole::Assistant => HistoryImportConversationEvent::AssistantMessage(
                        HistoryImportConversationEventAssistantMessage {
                            data: HistoryImportAssistantMessage {
                                content: turn.content,
                                message_id: uuid::Uuid::new_v4().to_string(),
                                ..Default::default()
                            },
                            ..Default::default()
                        },
                    ),
                })
                .collect();
            session
                .rpc()
                .history()
                .import_conversation(SessionHistoryImportConversationParams { events })
                .await
                .map_err(|_| ())?;
        }

        let answer = session
            .send_and_wait(message)
            .await
            .map_err(|_| ())?
            .ok_or(())?;
        let reply = answer.data["content"]
            .as_str()
            .filter(|v| !v.trim().is_empty())
            .ok_or(())?
            .to_owned();
        Ok::<_, ()>(reply)
    };
    let result = tokio::time::timeout(config.timeout, work).await;
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        // The isolated runtime may have started helpers; terminate its process group too.
        unsafe {
            libc::kill(-(pid as i32), libc::SIGKILL);
        }
    }
    let _ = child.kill().await;
    let _ = child.wait().await;
    match result {
        Ok(Ok(reply)) => Ok(reply),
        Ok(Err(())) => Err("Copilot chat failed".into()),
        Err(_) => Err("Copilot chat timed out".into()),
    }
}

#[cfg(all(test, unix))]
#[path = "copilot_tests.rs"]
mod tests;
