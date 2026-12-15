//! Codex app-server protocol safety checks.

use crate::platform::{
    private_fs::private_dir,
    process::{EnvProfile, ProcessTree, apply_base_env},
    trust::verified_binary,
};
use serde_json::Value;
use std::path::Path;
use std::path::PathBuf;
use std::process::Stdio;
use tokio::io::BufReader;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

const MAX_PROTOCOL_LINE: usize = 1024 * 1024;
static RUNTIME_GATE: std::sync::Mutex<()> = std::sync::Mutex::new(());
static ACTIVE_RUNTIMES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static LOGIN_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

struct LoginGuard;
impl LoginGuard {
    fn begin() -> Result<Self, &'static str> {
        use std::sync::atomic::Ordering;
        let _guard = RUNTIME_GATE.lock().map_err(|_| "Codex kunde inte starta")?;
        if ACTIVE_RUNTIMES.load(Ordering::SeqCst) != 0 || LOGIN_ACTIVE.swap(true, Ordering::SeqCst)
        {
            return Err("Codex används just nu; försök igen när körningen har avslutats");
        }
        Ok(Self)
    }
}
impl Drop for LoginGuard {
    fn drop(&mut self) {
        LOGIN_ACTIVE.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Consent changes cannot race a process start. Disabling while a process is
/// running is refused, rather than claiming that an active process was stopped.
pub(crate) fn set_enabled(dir: &Path, enabled: bool) -> Result<(), &'static str> {
    let _guard = RUNTIME_GATE
        .lock()
        .map_err(|_| "Inställningen kunde inte ändras")?;
    if !enabled
        && (ACTIVE_RUNTIMES.load(std::sync::atomic::Ordering::SeqCst) != 0
            || LOGIN_ACTIVE.load(std::sync::atomic::Ordering::SeqCst))
    {
        return Err("Codex används just nu; försök igen när körningen har avslutats");
    }
    crate::settings_store::save_codex_enabled(dir, enabled)
        .map_err(|_| "Inställningen kunde inte sparas")
}

/// Hashes of the executable in OpenAI's rust-v0.169.0 release. The macOS
/// executable was checked after verifying the published archive digest.
fn pinned_hash() -> Option<&'static str> {
    match crate::platform::layout::host_target()? {
        "macos-arm64" => Some("739cda86e15d30a6e2b40cf8dcbbfb988aaf48b305b27065573bb8e9fd41d002"),
        "windows-x64" => Some("ce1945eb440b5481ed1233ebaf32b7056ee7e4e452fa62ffe1cbfb26103cdee0"),
        _ => None,
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Config {
    cli: PathBuf,
    state: PathBuf,
    #[cfg(test)]
    test_hash: Option<String>,
}

impl Config {
    pub(crate) fn from_environment() -> Option<Self> {
        let data = crate::paths::user_directories().data?;
        if !crate::settings_store::codex_effective_enabled(&data) {
            return None;
        }
        let cli = std::env::var_os("JAINE_CODEX_CLI")
            .map(PathBuf::from)
            .or_else(|| {
                let exe = std::env::current_exe().ok()?;
                let root = crate::paths::distribution_root(&exe)?;
                Some(root.join("codex").join("bin").join(if cfg!(windows) {
                    "codex.exe"
                } else {
                    "codex"
                }))
            })?;
        Some(Self {
            cli,
            state: data.join("codex-web"),
            #[cfg(test)]
            test_hash: None,
        })
    }

    async fn runtime(&self, login: bool) -> Result<Runtime, &'static str> {
        #[cfg(test)]
        let is_double = self.test_hash.is_some();
        #[cfg(not(test))]
        let is_double = false;
        if !is_double && crate::platform::layout::host_target() == Some("windows-x64") {
            let root = self
                .cli
                .parent()
                .and_then(Path::parent)
                .ok_or("Codex sandlådefiler saknas")?;
            for (name, hash) in [
                (
                    "codex-command-runner.exe",
                    "dbb8ac49c4b36d2de9977710b3400523f2336b7b326bcab7602108e88e0a69b0",
                ),
                (
                    "codex-windows-sandbox-setup.exe",
                    "885a1eda0640970c5aa03be7f3c540dc6f406915f7df2e7fee4b6a5e0fe30765",
                ),
            ] {
                if !verified_binary(&root.join("codex-resources").join(name), hash) {
                    return Err("Codex sandlådefiler kunde inte verifieras");
                }
            }
        }
        let parent = self.state.parent().ok_or("Codex saknar datakatalog")?;
        private_dir(parent).map_err(|_| "Codex datakatalog kunde inte skapas")?;
        private_dir(&self.state).map_err(|_| "Codex privata katalog kunde inte skapas")?;
        #[cfg(test)]
        let hash = match self.test_hash.as_deref() {
            Some(hash) => Some(hash),
            None => pinned_hash(),
        };
        #[cfg(not(test))]
        let hash = pinned_hash();
        Runtime::start(
            &self.cli,
            hash.ok_or("Codex stöds inte på denna plattform")?,
            &self.state,
            login,
        )
        .await
    }

    pub(crate) async fn models(&self) -> Result<Vec<Value>, &'static str> {
        let mut runtime = self.runtime(false).await?;
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            runtime
                .connection
                .request("model/list", serde_json::json!({"limit":100})),
        )
        .await
        .unwrap_or(Err("Codex modellista tog för lång tid"));
        runtime.stop().await?;
        let data = result?;
        if !data["nextCursor"].is_null() {
            return Err("Codex modellista är för stor");
        }
        let entries = data["data"]
            .as_array()
            .ok_or("Codex modellista är ogiltig")?;
        Ok(entries.iter().filter_map(|entry| {
            let id = entry["model"].as_str().filter(|v| !v.is_empty())?;
            let name = entry["displayName"].as_str().unwrap_or(id);
            let levels: Vec<Value> = entry["supportedReasoningEfforts"].as_array().into_iter().flatten().filter_map(|v| v["reasoningEffort"].as_str().map(|s| Value::String(s.into()))).collect();
            Some(serde_json::json!({"id":id,"name":name,"metadata":{"supportedReasoningEfforts":levels,"defaultReasoningEffort":entry["defaultReasoningEffort"]}}))
        }).collect())
    }
    pub(crate) async fn signed_in(&self) -> bool {
        let Ok(mut runtime) = self.runtime(false).await else {
            return false;
        };
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            runtime
                .connection
                .request("account/read", serde_json::json!({"refreshToken":false})),
        )
        .await
        .unwrap_or(Err("Codex inloggning tog för lång tid"));
        let stopped = runtime.stop().await.is_ok();
        stopped
            && result.ok().is_some_and(|value| {
                value.pointer("/account/type").and_then(Value::as_str) == Some("chatgpt")
            })
    }

    pub(crate) async fn login(&self) -> Result<(), &'static str> {
        let _login_guard = LoginGuard::begin()?;
        let mut runtime = self.runtime(true).await?;
        let result = tokio::time::timeout(std::time::Duration::from_secs(300), async {
            let login = runtime
                .connection
                .request("account/login/start", serde_json::json!({"type":"chatgpt"}))
                .await?;
            let login_id = login["loginId"]
                .as_str()
                .ok_or("Codex inloggning kunde inte starta")?;
            let url = login["authUrl"]
                .as_str()
                .ok_or("Codex inloggning kunde inte starta")?;
            let parsed =
                reqwest::Url::parse(url).map_err(|_| "Codex inloggningsadress är ogiltig")?;
            if parsed.scheme() != "https"
                || !matches!(parsed.host_str(), Some("auth.openai.com" | "chatgpt.com"))
                || !parsed.username().is_empty()
                || parsed.password().is_some()
            {
                return Err("Codex inloggningsadress är ogiltig");
            }
            crate::platform::shell::open_browser(url)
                .map_err(|_| "Webbläsaren kunde inte öppnas")?;
            loop {
                let event = runtime.connection.event().await?;
                if event["method"] == "account/login/completed"
                    && event.pointer("/params/loginId").and_then(Value::as_str) == Some(login_id)
                {
                    return if event.pointer("/params/success").and_then(Value::as_bool)
                        == Some(true)
                    {
                        Ok(())
                    } else {
                        Err("Codex inloggning misslyckades")
                    };
                }
                if !safe_turn_event(&event) {
                    return Err("Codex skickade en oväntad begäran");
                }
            }
        })
        .await
        .map_err(|_| "Codex inloggning tog för lång tid")?;
        runtime.stop().await?;
        result
    }

    /// Called only after the user explicitly requests Windows sandbox setup.
    pub(crate) async fn setup_windows_sandbox(&self) -> Result<(), &'static str> {
        if crate::platform::layout::host_target() != Some("windows-x64") {
            return Err("Windows-sandlådan finns inte på denna plattform");
        }
        let _setup_guard = LoginGuard::begin()?;
        let mut runtime = self.runtime(true).await?;
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(180),
            runtime.connection.setup_windows_sandbox(),
        )
        .await
        .map_err(|_| "Codex sandlådeinställning tog för lång tid")?;
        runtime.stop().await?;
        result
    }
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub(crate) struct Error(&'static str);

impl Error {
    pub(crate) fn unavailable() -> Self {
        Self("Codex är inte tillgänglig")
    }
}

impl crate::provider::ProviderError for Error {
    fn kind(&self) -> crate::provider::ProviderErrorKind {
        use crate::provider::ProviderErrorKind;
        if self.0.contains("lång tid") {
            ProviderErrorKind::Timeout
        } else if self.0.contains("eget verktyg") || self.0.contains("skyddad uppgift") {
            ProviderErrorKind::SafetyBlocked
        } else if self.0.contains("användningsgräns") {
            ProviderErrorKind::RateLimited
        } else if self.0.contains("överbelastat") {
            ProviderErrorKind::ServiceUnavailable
        } else if self.0.contains("inloggningen") {
            ProviderErrorKind::Authentication
        } else if self.0.contains("kontextfönster") {
            ProviderErrorKind::Other
        } else if self.0.contains("avsluta") {
            ProviderErrorKind::CleanupFailed
        } else if self.0.contains("ogiltig") || self.0.contains("tolkas") {
            ProviderErrorKind::InvalidResponse
        } else {
            ProviderErrorKind::Unavailable
        }
    }
}

pub(crate) struct Planner {
    config: Config,
    model: String,
    effort: Option<String>,
    agent_token: String,
    copilot: Option<crate::copilot::Config>,
    modelm8_key: Option<std::sync::Arc<crate::mcp::WebKey>>,
    grounded: bool,
}

impl Planner {
    pub(crate) fn new(
        config: Config,
        model: &str,
        agent: &crate::config::Config,
        grounded: bool,
    ) -> Self {
        Self {
            config,
            model: model.into(),
            effort: None,
            agent_token: agent.agent_token.clone(),
            copilot: agent.copilot.clone(),
            modelm8_key: agent
                .modelm8_process
                .as_ref()
                .and_then(|process| process.web_key()),
            grounded,
        }
    }
    pub(crate) fn with_thinking(mut self, effort: Option<&str>) -> Self {
        self.effort = effort.map(str::to_string);
        self
    }
    fn contains_secret(&self, text: &str) -> bool {
        let contains = |secret: &str| !secret.is_empty() && text.contains(secret);
        contains(&self.agent_token)
            || self
                .copilot
                .as_ref()
                .is_some_and(|config| config.contains_token(text))
            || std::env::var("TWO_C8_API_KEY")
                .ok()
                .as_deref()
                .is_some_and(contains)
            || self
                .modelm8_key
                .as_ref()
                .is_some_and(|key| key.contains_in(text))
    }
    pub(crate) fn check_message(&self, text: &str) -> Result<(), Error> {
        if self.contains_secret(text) {
            Err(Error("Meddelandet innehåller en skyddad uppgift"))
        } else {
            Ok(())
        }
    }
}

impl crate::provider::LlmProvider for Planner {
    type Error = Error;
    async fn list_models(&self) -> Result<Vec<String>, Error> {
        self.config.models().await.map_err(Error).map(|items| {
            items
                .iter()
                .filter_map(|item| item["id"].as_str().map(str::to_owned))
                .collect()
        })
    }
    fn needs_tool_names(&self) -> bool {
        false
    }
    fn tool_rounds(&self, configured: usize) -> usize {
        configured.saturating_mul(2)
    }
    async fn send(
        &self,
        messages: &[crate::provider::Message],
        tools: &Value,
    ) -> Result<crate::provider::Message, Error> {
        let payload = crate::copilot::flattened(messages, tools)
            .map_err(|_| Error("Codex kunde inte läsa förfrågan"))?;
        // Keep the host's complete OpenAI-format function schemas, including
        // constraints that the compact catalogue does not express.
        let data = serde_json::to_string(
            &serde_json::json!({"messages":payload["messages"],"tools":tools}),
        )
        .map_err(|_| Error("Codex kunde inte läsa förfrågan"))?;
        if data.len() > MAX_PROTOCOL_LINE
            || self.contains_secret(&data)
            || crate::copilot::unescaped(&data).is_none_or(|text| self.contains_secret(&text))
        {
            return Err(Error(
                "Förfrågan är för stor eller innehåller en skyddad uppgift",
            ));
        }
        let instructions = crate::copilot::tool_loop_instructions(&payload["tools"]);
        let prompt = format!("Conversation and tool catalogue as JSON data: {data}");
        let mut runtime = self.config.runtime(false).await.map_err(Error)?;
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(300),
            runtime.connection.generate(
                &self.model,
                self.effort.as_deref(),
                &instructions,
                &prompt,
            ),
        )
        .await
        .map_err(|_| Error("Codex tog för lång tid att svara"))?;
        runtime.stop().await.map_err(Error)?;
        let answer = result.map_err(Error)?;
        if self.contains_secret(&answer)
            || crate::copilot::unescaped(&answer).is_none_or(|text| self.contains_secret(&text))
        {
            return Err(Error("Codex svar innehöll en skyddad uppgift"));
        }
        let reply = (if self.grounded {
            crate::copilot::parse_grounded_reply(&answer, tools)
        } else {
            crate::copilot::parse_tool_loop_reply(&answer, tools)
        })
        .map_err(|_| Error("Codex svar kunde inte tolkas"))?;
        if self.grounded {
            let question = messages
                .iter()
                .rev()
                .find(|message| message.role == "user")
                .map(|message| message.content.as_str())
                .ok_or(Error("Codex fråga är ogiltig"))?;
            if reply.tool_calls.len() > 1 {
                return Err(Error("Codex svar kunde inte tolkas"));
            }
            if let Some(call) = reply.tool_calls.first() {
                let args = call
                    .arguments()
                    .map_err(|_| Error("Codex svar kunde inte tolkas"))?;
                for key in ["query", "role_query"] {
                    if let Some(value) = args.get(key) {
                        let text = value
                            .as_str()
                            .ok_or(Error("Codex svar kunde inte tolkas"))?;
                        if !text.is_empty() && !question.contains(text) {
                            return Err(Error("Codex svar kunde inte tolkas"));
                        }
                    }
                }
            }
        }
        Ok(reply)
    }
}

/// Owns the CLI and its process group, including on cancellation.
pub(crate) struct Runtime {
    child: Child,
    tree: ProcessTree,
    pub(crate) connection: Connection<BufReader<ChildStdout>, ChildStdin>,
}

impl Runtime {
    pub(crate) async fn start(
        cli: &Path,
        expected_hash: &str,
        state: &Path,
        login: bool,
    ) -> Result<Self, &'static str> {
        let guard = RUNTIME_GATE.lock().map_err(|_| "Codex kunde inte starta")?;
        if LOGIN_ACTIVE.load(std::sync::atomic::Ordering::SeqCst) != login {
            return Err("Codex-inloggning pågår eller kunde inte startas");
        }
        let data = state.parent().ok_or("Codex saknar datakatalog")?;
        if !crate::settings_store::codex_effective_enabled(data) {
            return Err("Codex är inte aktiverad");
        }
        if !cli.is_absolute() || !verified_binary(cli, expected_hash) {
            return Err("Codex-programmet kunde inte verifieras");
        }
        if !crate::platform::trust::private_directory(state) {
            return Err("Codex privata katalog är inte säker");
        }
        for name in ["codex", "config", "cache", "tmp", "work"] {
            private_dir(&state.join(name))
                .map_err(|_| "Codex privata katalog kunde inte skapas")?;
        }
        let mut command = Command::new(cli);
        apply_base_env(&mut command, EnvProfile::Codex { state });
        command
            .args([
                "-c",
                "sandbox_mode=\"read-only\"",
                "-c",
                "approval_policy=\"never\"",
                "-c",
                "web_search=\"disabled\"",
                "-c",
                "features.shell_tool=false",
                "-c",
                "features.unified_exec=false",
                "-c",
                "mcp_servers={}",
                "app-server",
                "--strict-config",
            ])
            .current_dir(state.join("work"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        ProcessTree::prepare(&mut command);
        let mut child = command.spawn().map_err(|_| "Codex kunde inte starta")?;
        let tree = ProcessTree::attach(&child).map_err(|_| "Codex-processen kunde inte skyddas")?;
        let input = child.stdin.take().ok_or("Codex kunde inte starta")?;
        let output = child.stdout.take().ok_or("Codex kunde inte starta")?;
        let mut runtime = Self {
            child,
            tree,
            connection: Connection::new(BufReader::new(output), input),
        };
        ACTIVE_RUNTIMES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        drop(guard);
        tokio::time::timeout(
            std::time::Duration::from_secs(30),
            runtime.connection.initialize(),
        )
        .await
        .map_err(|_| "Codex tog för lång tid att starta")??;
        Ok(runtime)
    }

    pub(crate) async fn stop(mut self) -> Result<(), &'static str> {
        self.tree
            .terminate()
            .map_err(|_| "Codex kunde inte avslutas")?;
        tokio::time::timeout(std::time::Duration::from_secs(5), self.child.wait())
            .await
            .map_err(|_| "Codex kunde inte avslutas")?
            .map_err(|_| "Codex kunde inte avslutas")?;
        Ok(())
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        let _ = self.tree.terminate();
        ACTIVE_RUNTIMES.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// A framed JSON-RPC connection; raw server errors are never surfaced.
pub(crate) struct Connection<R, W> {
    reader: R,
    writer: W,
    next_id: u64,
    pending: std::collections::VecDeque<Value>,
    pending_bytes: usize,
}

impl<R: AsyncBufRead + Unpin, W: AsyncWrite + Unpin> Connection<R, W> {
    pub(crate) fn new(reader: R, writer: W) -> Self {
        Self {
            reader,
            writer,
            next_id: 1,
            pending: std::collections::VecDeque::new(),
            pending_bytes: 0,
        }
    }

    async fn write(&mut self, value: &Value) -> Result<(), &'static str> {
        let mut bytes = serde_json::to_vec(value).map_err(|_| "Ogiltig Codex-förfrågan")?;
        if bytes.len() > MAX_PROTOCOL_LINE {
            return Err("Codex-förfrågan är för stor");
        }
        bytes.push(b'\n');
        self.writer
            .write_all(&bytes)
            .await
            .map_err(|_| "Codex kunde inte kontaktas")?;
        self.writer
            .flush()
            .await
            .map_err(|_| "Codex kunde inte kontaktas")
    }

    pub(crate) async fn next(&mut self) -> Result<Value, &'static str> {
        let mut line = Vec::new();
        loop {
            let available = self
                .reader
                .fill_buf()
                .await
                .map_err(|_| "Codex svarade inte")?;
            if available.is_empty() {
                return Err("Codex avslutades oväntat");
            }
            let len = available
                .iter()
                .position(|byte| *byte == b'\n')
                .map_or(available.len(), |pos| pos + 1);
            if line.len() + len > MAX_PROTOCOL_LINE {
                return Err("Codex svarade med för stora data");
            }
            line.extend_from_slice(&available[..len]);
            let complete = line.last() == Some(&b'\n');
            self.reader.consume(len);
            if complete {
                break;
            }
        }
        let message = serde_json::from_slice::<Value>(&line);
        if crate::debuglog::enabled() {
            // Everything Codex sends, with its values, so that a failed turn can be explained.
            // Streaming deltas are only logged in the full log.
            match &message {
                Ok(event) => {
                    let delta = event
                        .get("method")
                        .and_then(Value::as_str)
                        .is_some_and(|method| method.contains("delta"));
                    if !delta || crate::debuglog::full() {
                        crate::debuglog::log(
                            "codex.message",
                            serde_json::json!({"message": event}),
                        );
                    }
                }
                Err(_) => crate::debuglog::log(
                    "codex.message",
                    serde_json::json!({"unparsable": String::from_utf8_lossy(&line)}),
                ),
            }
        }
        message.map_err(|_| "Codex svarade med ogiltiga data")
    }

    async fn event(&mut self) -> Result<Value, &'static str> {
        if let Some(event) = self.pending.pop_front() {
            let size = serde_json::to_vec(&event)
                .map_err(|_| "Ogiltig Codex-händelse")?
                .len();
            self.pending_bytes = self.pending_bytes.saturating_sub(size);
            Ok(event)
        } else {
            self.next().await
        }
    }

    pub(crate) async fn request(
        &mut self,
        method: &str,
        params: Value,
    ) -> Result<Value, &'static str> {
        let id = self.next_id;
        self.next_id += 1;
        self.write(&serde_json::json!({"id":id,"method":method,"params":params}))
            .await?;
        loop {
            let event = self.next().await?;
            if event.get("id").and_then(Value::as_u64) == Some(id) && event.get("method").is_none()
            {
                return event
                    .get("result")
                    .cloned()
                    .ok_or("Codex kunde inte utföra förfrågan");
            }
            if !safe_turn_event(&event) {
                tracing::warn!("Codex own-tool event or unexpected request detected; aborting");
                return Err("Codex försökte använda ett eget verktyg");
            }
            let size = serde_json::to_vec(&event)
                .map_err(|_| "Ogiltig Codex-händelse")?
                .len();
            if self.pending.len() >= 1024
                || self.pending_bytes.saturating_add(size) > 4 * MAX_PROTOCOL_LINE
            {
                return Err("För många Codex-händelser");
            }
            self.pending_bytes += size;
            self.pending.push_back(event);
        }
    }

    pub(crate) async fn initialize(&mut self) -> Result<(), &'static str> {
        self.request("initialize", serde_json::json!({"clientInfo":{"name":"jaine","title":"JAIne","version":env!("CARGO_PKG_VERSION")}})).await?;
        self.write(&serde_json::json!({"method":"initialized"}))
            .await
    }

    async fn setup_windows_sandbox(&mut self) -> Result<(), &'static str> {
        let readiness = self
            .request("windowsSandbox/readiness", serde_json::json!({}))
            .await?;
        if readiness["status"] == "ready" {
            return Ok(());
        }
        let started = self
            .request(
                "windowsSandbox/setupStart",
                serde_json::json!({"mode":"unelevated"}),
            )
            .await?;
        if started["started"] != true {
            return Err("Codex sandlåda kunde inte förberedas");
        }
        loop {
            let event = self.event().await?;
            if event["method"] == "windowsSandbox/setupCompleted" {
                if event.pointer("/params/success").and_then(Value::as_bool) != Some(true) {
                    return Err("Codex sandlåda kunde inte förberedas");
                }
                let readiness = self
                    .request("windowsSandbox/readiness", serde_json::json!({}))
                    .await?;
                return if readiness["status"] == "ready" {
                    Ok(())
                } else {
                    Err("Codex sandlåda är inte redo")
                };
            }
            if !safe_turn_event(&event) {
                return Err("Codex skickade en oväntad begäran");
            }
        }
    }

    async fn generate(
        &mut self,
        model: &str,
        effort: Option<&str>,
        instructions: &str,
        prompt: &str,
    ) -> Result<String, &'static str> {
        if crate::platform::layout::host_target() == Some("windows-x64") {
            let readiness = self
                .request("windowsSandbox/readiness", serde_json::json!({}))
                .await?;
            if readiness["status"] != "ready" {
                return Err("Codex Windows-sandlåda är inte konfigurerad eller behöver uppdateras");
            }
        }
        let thread = self.request("thread/start", serde_json::json!({"model":model,"approvalPolicy":"never","sandbox":"read-only","ephemeral":true,"developerInstructions":instructions})).await?;
        let thread_id = thread
            .pointer("/thread/id")
            .and_then(Value::as_str)
            .ok_or("Codex kunde inte skapa en konversation")?;
        let started = std::time::Instant::now();
        let turn = self.request("turn/start", serde_json::json!({"threadId":thread_id,"input":[{"type":"text","text":prompt}],"effort":effort,"sandboxPolicy":{"type":"readOnly","networkAccess":false}})).await?;
        let turn_id = turn
            .pointer("/turn/id")
            .and_then(Value::as_str)
            .ok_or("Codex kunde inte starta en fråga")?;
        self.finish_turn(turn_id, started).await
    }

    /// Collect a turn's final answer while rejecting any provider-owned tool.
    /// The caller must terminate the child process on any error or cancellation.
    pub(crate) async fn finish_turn(
        &mut self,
        turn_id: &str,
        started: std::time::Instant,
    ) -> Result<String, &'static str> {
        let mut answer = String::new();
        let mut usage = crate::provider::InferenceUsage::default();
        let (mut used, mut window) = (None, None);
        loop {
            let event = self.event().await?;
            if !safe_turn_event(&event) {
                tracing::warn!("Codex own-tool event detected; aborting turn");
                return Err("Codex försökte använda ett eget verktyg; körningen avbröts");
            }
            if event
                .pointer("/params/turnId")
                .and_then(Value::as_str)
                .is_some_and(|id| id != turn_id)
            {
                continue;
            }
            if event["method"] == "thread/tokenUsage/updated"
                && event["params"]["turnId"] == turn_id
            {
                // A fresh ephemeral thread per call. Later totals replace earlier snapshots.
                let snapshot = &event["params"]["tokenUsage"];
                let total = &snapshot["total"];
                usage.input_tokens = total["inputTokens"].as_u64();
                usage.cached_input_tokens = total["cachedInputTokens"].as_u64();
                usage.cache_write_tokens = total["cacheWriteInputTokens"].as_u64();
                usage.output_tokens = total["outputTokens"].as_u64();
                usage.reasoning_tokens = total["reasoningOutputTokens"].as_u64();
                used = snapshot["last"]["totalTokens"].as_u64();
                window = snapshot["modelContextWindow"].as_u64();
            }
            if event["method"] == "item/agentMessage/delta"
                && event["params"]["delta"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty())
            {
                usage
                    .first_token_ms
                    .get_or_insert_with(|| started.elapsed().as_secs_f64() * 1000.);
            }
            if event["method"] == "item/completed"
                && event.pointer("/params/item/type").and_then(Value::as_str)
                    == Some("agentMessage")
                && let Some(text) = event.pointer("/params/item/text").and_then(Value::as_str)
            {
                if text.len() > MAX_PROTOCOL_LINE {
                    return Err("Codex svar är för långt");
                }
                // Earlier agent messages may be commentary; the last completed
                // message is the turn's final answer.
                answer = text.to_owned();
            }
            if event["method"] == "turn/completed"
                && event.pointer("/params/turn/id").and_then(Value::as_str) == Some(turn_id)
            {
                return if event.pointer("/params/turn/status").and_then(Value::as_str)
                    == Some("completed")
                {
                    crate::chat_stats::record(started.elapsed(), usage, used, window);
                    Ok(answer)
                } else {
                    Err(failure_reason(event.pointer("/params/turn/error")))
                };
            }
        }
    }
}

/// What a turn that did not complete says about why, in fixed words. Only the kind of error
/// that Codex names is used, never its text.
fn failure_reason(error: Option<&Value>) -> &'static str {
    let info = error.and_then(|error| error.get("codexErrorInfo"));
    let kind = match info {
        Some(Value::String(kind)) => Some(kind.as_str()),
        Some(Value::Object(map)) => map.keys().next().map(String::as_str),
        _ => None,
    };
    match kind {
        Some("usageLimitExceeded") => "Codex-kontots användningsgräns är nådd. Försök igen senare",
        Some("contextWindowExceeded") => "Förfrågan ryms inte i Codex-modellens kontextfönster",
        Some("serverOverloaded") => "Codex är överbelastat just nu",
        Some("unauthorized") => "Codex-inloggningen gäller inte längre. Logga in igen",
        _ => "Codex kunde inte slutföra förfrågan",
    }
}

/// A tool item is rejected even when it reports failure: side effects may have
/// happened before the notification arrived. Unknown item types fail closed.
pub(crate) fn safe_turn_event(event: &Value) -> bool {
    let Some(method) = event.get("method").and_then(Value::as_str) else {
        return true;
    };
    if event.get("id").is_some() {
        // Server-initiated requests, including approvals, are never accepted.
        return false;
    }
    match method {
        "item/started" | "item/completed" => matches!(
            event.pointer("/params/item/type").and_then(Value::as_str),
            Some("userMessage" | "agentMessage" | "reasoning" | "contextCompaction")
        ),
        "item/agentMessage/delta"
        | "item/reasoning/summaryTextDelta"
        | "item/reasoning/summaryPartAdded"
        | "item/reasoning/textDelta"
        | "turn/started"
        | "turn/completed"
        | "thread/tokenUsage/updated"
        | "thread/status/changed"
        | "model/safetyBuffering/updated"
        | "model/rerouted"
        | "warning"
        | "error" => true,
        // Unknown item events may represent new built-in capabilities.
        method
            if method.starts_with("item/")
                || method.starts_with("hook/")
                || method == "turn/diff/updated" =>
        {
            false
        }
        _ => true,
    }
}

#[cfg(test)]
pub(crate) static TEST_RUNTIME_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A new directory for a test's mock program. It must pass the trust checks, which the checkout
/// on the hosted Windows runner does not.
#[cfg(test)]
pub(crate) fn mock_parent(name: &str) -> PathBuf {
    let base = if cfg!(windows) {
        std::env::temp_dir()
    } else {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("target")
    };
    base.join(format!("{name}-{}", uuid::Uuid::new_v4()))
}

/// A copy of the mock in the test's own directory. Cargo hard-links examples on Linux, and a
/// program with more than one link is refused as the Codex program.
#[cfg(test)]
fn mock_codex_in(parent: &Path) -> PathBuf {
    let built = crate::test_support::example("mock-codex");
    let copy = parent.join(built.file_name().unwrap());
    std::fs::copy(&built, &copy).unwrap();
    copy
}

#[cfg(test)]
pub(crate) fn test_planner(parent: &Path, agent: &crate::config::Config) -> Planner {
    use sha2::{Digest, Sha256};
    private_dir(parent).unwrap();
    let state = parent.join("state");
    private_dir(&state).unwrap();
    crate::settings_store::save_codex_enabled(parent, true).unwrap();
    let cli = mock_codex_in(parent);
    let hash: String = Sha256::digest(std::fs::read(&cli).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Planner::new(
        Config {
            cli,
            state,
            test_hash: Some(hash),
        },
        "model",
        agent,
        false,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    #[test]
    fn provider_is_hidden_until_the_private_opt_in_is_saved() {
        const CHILD: &str = "JAINE_TEST_CODEX_VISIBILITY_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let data = crate::paths::user_directories().data.unwrap();
            crate::platform::private_fs::create_parents(data.parent().unwrap()).unwrap();
            private_dir(&data).unwrap();
            let agent = crate::config::Config {
                port: 0,
                agent_token: "synthetic-token".into(),
                cors_origin: None,
                modelm8_url: String::new(),
                modelm8_command: None,
                modelm8_process: None,
                mcp_timeout_ms: 100,
                ollama_base_url: String::new(),
                ollama_model: String::new(),
                ollama_timeout_ms: 100,
                use_llm: true,
                max_tool_rounds: 1,
                source_grounded: true,
                copilot: None,
                logins: Default::default(),
            };
            let visible = || {
                crate::provider::registered_providers()
                    .into_iter()
                    .any(|provider| provider.id() == "codex" && provider.visible(&agent))
            };
            assert!(Config::from_environment().is_none());
            assert!(!visible());
            crate::settings_store::save_codex_enabled(&data, true).unwrap();
            assert!(Config::from_environment().is_some());
            assert!(visible());
            crate::settings_store::save_codex_enabled(&data, false).unwrap();
            assert!(Config::from_environment().is_none());
            assert!(!visible());
            return;
        }
        let dir = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("jaine-codex-visibility-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "codex::tests::provider_is_hidden_until_the_private_opt_in_is_saved",
            ])
            .env_clear()
            .env(CHILD, "1")
            .env("HOME", &dir)
            .env("USERPROFILE", &dir)
            .env("APPDATA", dir.join("appdata"))
            .env("LOCALAPPDATA", dir.join("local"))
            .env("JAINE_CODEX_CLI", dir.join("mock"))
            .envs(std::env::var_os("SystemRoot").map(|value| ("SystemRoot", value)))
            .status()
            .unwrap();
        assert!(status.success());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn handshake_and_errors_do_not_expose_server_text() {
        let (client, server) = tokio::io::duplex(8192);
        let (client_read, client_write) = tokio::io::split(client);
        let (server_read, mut server_write) = tokio::io::split(server);
        let server = tokio::spawn(async move {
            let mut reader = BufReader::new(server_read);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(request["method"], "initialize");
            server_write
                .write_all(b"{\"id\":1,\"result\":{}}\n")
                .await
                .unwrap();
            line.clear();
            reader.read_line(&mut line).await.unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(&line).unwrap()["method"],
                "initialized"
            );
            line.clear();
            reader.read_line(&mut line).await.unwrap();
            server_write
                .write_all(b"{\"id\":2,\"error\":{\"message\":\"secret\"}}\n")
                .await
                .unwrap();
        });
        let mut connection = Connection::new(BufReader::new(client_read), client_write);
        connection.initialize().await.unwrap();
        assert_eq!(
            connection
                .request("model/list", json!({}))
                .await
                .unwrap_err(),
            "Codex kunde inte utföra förfrågan"
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn chat_usage_keeps_the_latest_total_and_last_context_of_this_turn() {
        let snapshot = |id: &str, n: u64| {
            json!({"method":"thread/tokenUsage/updated","params":{"turnId":id,
            "tokenUsage":{"last":{"totalTokens":15},"modelContextWindow":100,
            "total":{"inputTokens":n,"outputTokens":12,"cachedInputTokens":9,"reasoningOutputTokens":4}}}})
        };
        let input = [
            snapshot("t", 10),
            snapshot("t", 20),
            snapshot("other", 90),
            json!({"method":"item/agentMessage/delta","params":{"turnId":"t","delta":"ok"}}),
            json!({"method":"turn/completed","params":{"turn":{"id":"t","status":"completed"}}}),
        ]
        .map(|v| format!("{v}\n"))
        .concat();
        let response = crate::chat_stats::capture(async {
            let reply = Connection::new(BufReader::new(input.as_bytes()), tokio::io::sink())
                .finish_turn("t", std::time::Instant::now())
                .await
                .unwrap();
            crate::chat::ChatResponse {
                session_id: "s".into(),
                reply,
                tools_used: vec![],
                error: None,
            }
        })
        .await;
        let stats = json!(response.stats);
        assert_eq!(stats["usage"]["inputTokens"], 20);
        assert_eq!(stats["usage"]["reasoningTokens"], 4);
        assert!(stats["usage"]["firstTokenMs"].is_number());
        assert_eq!(stats["usedTokens"], 15);
        assert_eq!(stats["windowTokens"], 100);
        assert_eq!(stats["estimated"], false);
    }

    #[tokio::test]
    async fn a_failed_turn_names_the_kind_of_error_in_fixed_words() {
        let failed = |info: &str| {
            format!(
                "{{\"method\":\"turn/completed\",\"params\":{{\"turn\":{{\"id\":\"t\",\"status\":\"failed\",\"error\":{{\"message\":\"secret text\",\"codexErrorInfo\":{info}}}}}}}}}\n"
            )
        };
        let run = |info: &str| {
            let input = failed(info).into_bytes();
            async move {
                Connection::new(BufReader::new(&input[..]), tokio::io::sink())
                    .finish_turn("t", std::time::Instant::now())
                    .await
                    .unwrap_err()
            }
        };
        assert!(
            run("\"usageLimitExceeded\"")
                .await
                .contains("användningsgräns")
        );
        assert!(
            run("{\"serverOverloaded\":{}}")
                .await
                .contains("överbelastat")
        );
        assert!(
            run("\"contextWindowExceeded\"")
                .await
                .contains("kontextfönster")
        );
        assert_eq!(run("null").await, "Codex kunde inte slutföra förfrågan");
        assert_eq!(
            run("\"somethingNew\"").await,
            "Codex kunde inte slutföra förfrågan"
        );
        use crate::provider::{ProviderError, ProviderErrorKind};
        assert_eq!(
            Error(failure_reason(Some(
                &serde_json::json!({"codexErrorInfo": "usageLimitExceeded"})
            )))
            .kind(),
            ProviderErrorKind::RateLimited
        );
    }

    #[tokio::test]
    async fn turn_rejects_own_tool_before_accepting_answer() {
        let input = b"{\"method\":\"item/started\",\"params\":{\"turnId\":\"t\",\"item\":{\"type\":\"commandExecution\"}}}\n";
        let mut connection = Connection::new(BufReader::new(&input[..]), tokio::io::sink());
        assert_eq!(
            connection
                .finish_turn("t", std::time::Instant::now())
                .await
                .unwrap_err(),
            "Codex försökte använda ett eget verktyg; körningen avbröts"
        );
    }

    #[tokio::test]
    async fn windows_setup_waits_for_completion_and_checks_readiness() {
        let (client, server) = tokio::io::duplex(8192);
        let (client_read, client_write) = tokio::io::split(client);
        let (server_read, mut server_write) = tokio::io::split(server);
        let server = tokio::spawn(async move {
            let mut reader = BufReader::new(server_read);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(&line).unwrap()["method"],
                "windowsSandbox/readiness"
            );
            server_write
                .write_all(b"{\"id\":1,\"result\":{\"status\":\"notConfigured\"}}\n")
                .await
                .unwrap();
            line.clear();
            reader.read_line(&mut line).await.unwrap();
            let setup: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(setup["params"]["mode"], "unelevated");
            server_write.write_all(b"{\"method\":\"windowsSandbox/setupCompleted\",\"params\":{\"mode\":\"unelevated\",\"success\":true}}\n{\"id\":2,\"result\":{\"started\":true}}\n").await.unwrap();
            line.clear();
            reader.read_line(&mut line).await.unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(&line).unwrap()["method"],
                "windowsSandbox/readiness"
            );
            server_write
                .write_all(b"{\"id\":3,\"result\":{\"status\":\"ready\"}}\n")
                .await
                .unwrap();
        });
        let mut connection = Connection::new(BufReader::new(client_read), client_write);
        connection.setup_windows_sandbox().await.unwrap();
        server.await.unwrap();
    }

    #[tokio::test]
    async fn scripted_tool_proposal_returns_to_host_for_execution() {
        let (client, server) = tokio::io::duplex(8192);
        let (client_read, client_write) = tokio::io::split(client);
        let (server_read, mut server_write) = tokio::io::split(server);
        let server = tokio::spawn(async move {
            let mut reader = BufReader::new(server_read);
            let mut line = String::new();
            if crate::platform::layout::host_target() == Some("windows-x64") {
                reader.read_line(&mut line).await.unwrap();
                let request: Value = serde_json::from_str(&line).unwrap();
                assert_eq!(request["method"], "windowsSandbox/readiness");
                server_write
                    .write_all(
                        format!(
                            "{}\n",
                            json!({"id":request["id"],"result":{"status":"ready"}})
                        )
                        .as_bytes(),
                    )
                    .await
                    .unwrap();
                line.clear();
            }
            reader.read_line(&mut line).await.unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(request["method"], "thread/start");
            assert_eq!(request["params"]["sandbox"], "read-only");
            assert_eq!(request["params"]["developerInstructions"], "instructions");
            server_write
                .write_all(
                    format!(
                        "{}\n",
                        json!({"id":request["id"],"result":{"thread":{"id":"thread"}}})
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
            line.clear();
            reader.read_line(&mut line).await.unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(request["method"], "turn/start");
            assert_eq!(request["params"]["effort"], "high");
            assert_eq!(request["params"]["sandboxPolicy"]["networkAccess"], false);
            let answer = json!({"role":"assistant","content":"","tool_calls":[{"name":"ims_read","arguments":{"id":"a"}}]}).to_string();
            let event = json!({"method":"item/completed","params":{"turnId":"turn","item":{"type":"agentMessage","text":answer}}});
            // Deliberately deliver an item before the response to exercise buffering.
            server_write
                .write_all(format!("{}\n", event).as_bytes())
                .await
                .unwrap();
            server_write.write_all(format!("{}\n{}\n", json!({"id":request["id"],"result":{"turn":{"id":"turn"}}}), json!({"method":"turn/completed","params":{"turn":{"id":"turn","status":"completed"}}})).as_bytes()).await.unwrap();
        });
        let mut connection = Connection::new(BufReader::new(client_read), client_write);
        let answer = connection
            .generate("test", Some("high"), "instructions", "prompt")
            .await
            .unwrap();
        let tools = json!([{"type":"function","function":{"name":"ims_read","parameters":{"type":"object"}}}]);
        let message = crate::copilot::parse_tool_loop_reply(&answer, &tools).unwrap();
        assert_eq!(message.tool_calls[0].function.name, "ims_read");
        assert_eq!(message.tool_calls[0].arguments().unwrap()["id"], "a");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn verified_mock_process_produces_a_host_tool_call() {
        use sha2::{Digest, Sha256};
        let _test_guard = TEST_RUNTIME_LOCK.lock().await;
        let parent = mock_parent("codex-mock");
        private_dir(&parent).unwrap();
        let state = parent.join("state");
        private_dir(&state).unwrap();
        crate::settings_store::save_codex_enabled(&parent, true).unwrap();
        let executable = mock_codex_in(&parent);
        let hash: String = Sha256::digest(std::fs::read(&executable).unwrap())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let mut runtime = Runtime::start(&executable, &hash, &state, false)
            .await
            .unwrap();
        assert!(set_enabled(&parent, false).is_err());
        let account = runtime
            .connection
            .request("account/read", json!({"refreshToken":false}))
            .await
            .unwrap();
        assert_eq!(account["account"]["type"], "chatgpt");
        let catalog = runtime
            .connection
            .request("model/list", json!({"limit":100}))
            .await
            .unwrap();
        assert_eq!(catalog["data"][0]["model"], "test-model");
        let response = runtime
            .connection
            .generate("model", Some("high"), "instructions", "prompt")
            .await
            .unwrap();
        let tools = json!([{"type":"function","function":{"name":"ims_read","parameters":{"type":"object"}}}]);
        let message = crate::copilot::parse_tool_loop_reply(&response, &tools).unwrap();
        assert_eq!(message.tool_calls[0].function.name, "ims_read");
        // The host handles the proposed call; only its result returns to Codex.
        let next = runtime
            .connection
            .generate("model", None, "instructions", "tool_result: host-read-a")
            .await
            .unwrap();
        let final_answer = crate::copilot::parse_tool_loop_reply(&next, &tools).unwrap();
        assert_eq!(final_answer.content, "done");
        assert!(final_answer.tool_calls.is_empty());
        let error = runtime
            .connection
            .generate("model", None, "instructions", "trigger_tool")
            .await
            .unwrap_err();
        assert_eq!(
            error,
            "Codex försökte använda ett eget verktyg; körningen avbröts"
        );
        runtime.stop().await.unwrap();
        set_enabled(&parent, false).unwrap();
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[tokio::test]
    async fn planner_runs_scripted_host_loop_and_blocks_known_secrets() {
        use crate::provider::{LlmProvider, Message};
        use sha2::{Digest, Sha256};
        let _test_guard = TEST_RUNTIME_LOCK.lock().await;
        let parent = mock_parent("codex-planner");
        private_dir(&parent).unwrap();
        let state = parent.join("state");
        private_dir(&state).unwrap();
        crate::settings_store::save_codex_enabled(&parent, true).unwrap();
        let cli = mock_codex_in(&parent);
        let hash: String = Sha256::digest(std::fs::read(&cli).unwrap())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let agent = crate::config::Config {
            port: 0,
            agent_token: "synthetic-agent-secret".into(),
            cors_origin: None,
            modelm8_url: String::new(),
            modelm8_command: None,
            modelm8_process: None,
            mcp_timeout_ms: 100,
            ollama_base_url: String::new(),
            ollama_model: String::new(),
            ollama_timeout_ms: 100,
            use_llm: true,
            max_tool_rounds: 1,
            source_grounded: true,
            copilot: Some(crate::copilot::Config::with_token(
                "synthetic-copilot-secret",
            )),
            logins: Default::default(),
        };
        let planner = Planner::new(
            Config {
                cli,
                state,
                test_hash: Some(hash),
            },
            "model",
            &agent,
            false,
        )
        .with_thinking(Some("high"));
        let tools = json!([{"type":"function","function":{"name":"ims_read","parameters":{"type":"object"}}}]);
        let mut messages = vec![Message::new("user", "Read the source")];
        let proposed = planner.send(&messages, &tools).await.unwrap();
        assert_eq!(proposed.tool_calls[0].function.name, "ims_read");
        messages.push(proposed);
        messages.push(Message::new("tool", "tool_result: host-read-a"));
        let answer = planner.send(&messages, &tools).await.unwrap();
        assert_eq!(answer.content, "done");
        let error = planner
            .send(&[Message::new("user", "synthetic-agent-secret")], &tools)
            .await
            .unwrap_err();
        assert!(!error.to_string().contains("synthetic-agent-secret"));
        let error = planner
            .send(&[Message::new("user", "synthetic-copilot-secret")], &tools)
            .await
            .unwrap_err();
        assert!(!error.to_string().contains("synthetic-copilot-secret"));
        std::fs::remove_dir_all(parent).unwrap();
    }

    #[test]
    fn refuses_builtin_tools_unknown_items_and_approval_requests() {
        for kind in [
            "commandExecution",
            "fileChange",
            "mcpToolCall",
            "webSearch",
            "imageView",
            "collabToolCall",
            "dynamicToolCall",
            "futureTool",
        ] {
            assert!(
                !safe_turn_event(
                    &json!({"method":"item/started", "params":{"item":{"type":kind}}})
                ),
                "{kind}"
            );
        }
        assert!(!safe_turn_event(
            &json!({"id":9,"method":"item/commandExecution/requestApproval"})
        ));
        assert!(safe_turn_event(
            &json!({"method":"item/completed", "params":{"item":{"type":"agentMessage","text":"ok"}}})
        ));
    }

    #[test]
    fn grounded_empty_plan_is_accepted_without_accepting_unknown_fields() {
        let tools = json!([]);
        assert!(
            crate::copilot::parse_grounded_reply(
                r#"{"role":"assistant","content":"","tool_calls":[]}"#,
                &tools
            )
            .is_ok()
        );
        assert!(
            crate::copilot::parse_grounded_reply(
                r#"{"role":"assistant","content":"","tool_calls":[],"tool_call":"x"}"#,
                &tools
            )
            .is_err()
        );
    }
}
