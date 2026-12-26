use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};

use rmcp::{
    ServiceExt,
    model::{
        CallToolRequestParams, ClientCapabilities, ClientConfig, Implementation, ProtocolVersion,
    },
    service::{Peer, QuitReason},
    transport::{
        StreamableHttpClientTransport, streamable_http_client::StreamableHttpClientTransportConfig,
    },
};
use serde_json::{Value, json};
use tokio::{
    process::Command,
    sync::{Mutex, watch},
    task::JoinHandle,
};

use crate::{
    config::Config,
    platform::{
        layout::modelm8_launch,
        process::{EnvProfile, ProcessTree, apply_base_env},
    },
};

#[derive(Debug, Clone)]
pub struct McpTextResult {
    pub text: String,
    pub structured: Option<Value>,
}

#[derive(Debug, thiserror::Error)]
pub enum McpError {
    #[error("MCP error: {0}")]
    Rpc(String),
    #[error("MCP request timed out after {0}ms")]
    Timeout(u64),
    #[error("{server} process request failed: {error}")]
    Transport { server: &'static str, error: String },
    #[error("{server} process is {state}")]
    Unavailable {
        server: &'static str,
        state: &'static str,
    },
    #[error("Cannot start {server}: {error}")]
    Start {
        server: &'static str,
        #[source]
        error: std::io::Error,
    },
    #[error("{server} initialization failed: {error}")]
    Initialization { server: &'static str, error: String },
    #[error("{server} tool discovery failed: {error}")]
    Discovery { server: &'static str, error: String },
    #[error("modelM8 does not provide required tool list_repositories")]
    MissingRequiredTool,
    #[error("{cause}; {server} cleanup failed: {error}")]
    Cleanup {
        server: &'static str,
        cause: &'static str,
        error: std::io::Error,
    },
    #[error("{0} shutdown requested")]
    Shutdown(&'static str),
}

impl McpError {
    fn restart_reason(&self) -> &'static str {
        match self {
            Self::Timeout(_) => "restart_timeout",
            Self::Start { .. } => "restart_spawn_failed",
            Self::Initialization { .. } => "restart_initialization_failed",
            Self::Discovery { .. } => "restart_tool_discovery_failed",
            Self::MissingRequiredTool => "restart_missing_required_tool",
            Self::Shutdown(_) => "shutdown",
            Self::Cleanup { .. } => "cleanup_failed",
            Self::Rpc(_) | Self::Transport { .. } | Self::Unavailable { .. } => "restart_failed",
        }
    }

    /// Whether a tool call failed before it could have changed anything.
    pub fn stopped_before_execution(&self) -> bool {
        match self {
            Self::Unavailable { .. } => true,
            Self::Rpc(message) => {
                message.contains("write blocked") || message.contains("not permitted")
            }
            _ => false,
        }
    }

    pub fn interrupted(&self) -> bool {
        matches!(
            self,
            Self::Timeout(_) | Self::Transport { .. } | Self::Unavailable { .. }
        )
    }
}

#[derive(Clone, Debug)]
pub(crate) struct StdioProcessSpec {
    pub(crate) name: &'static str,
    pub(crate) command: PathBuf,
    pub(crate) prepare: fn(&Path) -> Result<Command, McpError>,
    pub(crate) redact_errors: bool,
    // Must authorize tools and return function schemas; called again on every restart.
    pub(crate) select_tools: fn(Vec<rmcp::model::Tool>) -> Result<Value, McpError>,
    web_key: Option<Arc<WebKey>>,
    web_settings: Option<(String, bool)>,
    /// Applied last, so it wins over the web settings: how an IMS run's own modelM8
    /// process gets locked, delete-free write settings.
    extra_env: Vec<(&'static str, &'static str)>,
}

pub(crate) struct WebKey(String);

impl WebKey {
    #[cfg(test)]
    pub(crate) fn for_test(value: &str) -> Self {
        Self(value.into())
    }

    pub(crate) fn contains_in(&self, text: &str) -> bool {
        !self.0.is_empty() && text.contains(&self.0)
    }

    /// How many bytes at the end of the text could be the beginning of the key.
    pub(crate) fn begun_at_end_of(&self, text: &str) -> usize {
        crate::chat::begun_at_end(text, &self.0)
    }
}

impl std::fmt::Debug for WebKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[redacted]")
    }
}

#[derive(Debug)]
pub struct StdioManager {
    state: Arc<RwLock<ProcessState>>,
    shutdown: watch::Sender<bool>,
    supervisor: Mutex<Option<JoinHandle<Result<(), McpError>>>>,
    name: &'static str,
    redact_errors: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessStatus {
    state: &'static str,
    restart_attempts: usize,
    last_error: Option<&'static str>,
}

impl ProcessStatus {
    pub fn connected(&self) -> bool {
        self.state == "running"
    }

    pub(crate) fn state_name(&self) -> &'static str {
        self.state
    }
}

#[derive(Debug)]
struct ProcessState {
    status: ProcessStatus,
    accepting: bool,
    stop_requested: bool,
    web_key_gated: bool,
    web_key: Option<Arc<WebKey>>,
    /// Set only by a web test mode start; holds its explicit write choice.
    web_writes: Option<bool>,
    /// The 2c8 address given at that start.
    web_backend: Option<String>,
    peer: Option<Peer<rmcp::RoleClient>>,
    tools: Value,
    #[cfg(test)]
    child_id: Option<u32>,
}

#[derive(Debug)]
struct StdioConnection {
    client: rmcp::service::RunningService<rmcp::RoleClient, ClientConfig>,
    child: tokio::process::Child,
    tree: ProcessTree,
    peer: Peer<rmcp::RoleClient>,
    tools: Value,
}

/// Applies the web view's choices. The operator's lock and deny-list settings
/// are left untouched, so the view can never relax them.
fn apply_web_settings(process: &mut Command, base_url: &str, allow_writes: bool) {
    process
        .env("TWO_C8_BASE_URL", base_url)
        .env("TWO_C8_ALLOW_WRITES", allow_writes.to_string())
        .env("TWO_C8_ALLOW_DELETES", allow_writes.to_string());
}

const MAX_RESTART_ATTEMPTS: usize = 3;
const STABLE_UPTIME: Duration = Duration::from_secs(60);

fn attempts_after_uptime(attempts: usize, uptime: Duration) -> usize {
    if uptime >= STABLE_UPTIME { 0 } else { attempts }
}

impl StdioConnection {
    async fn start(
        spec: &StdioProcessSpec,
        timeout_ms: u64,
        shutdown: Option<&mut watch::Receiver<bool>>,
    ) -> Result<Self, McpError> {
        let timeout = Duration::from_millis(timeout_ms);
        let mut process = (spec.prepare)(&spec.command)?;
        if let Some(key) = &spec.web_key {
            process.env("TWO_C8_API_KEY", &key.0);
        }
        if let Some((base_url, allow_writes)) = &spec.web_settings {
            apply_web_settings(&mut process, base_url, *allow_writes);
        }
        for (name, value) in &spec.extra_env {
            process.env(name, value);
        }
        // A child writing directly would bypass redaction and the content deadline.
        process.env_remove("MODELM8_DEBUG_LOG");
        ProcessTree::prepare(&mut process);
        process
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(if spec.redact_errors {
                Stdio::null()
            } else {
                Stdio::inherit()
            })
            .kill_on_drop(true);
        let mut child = process.spawn().map_err(|error| McpError::Start {
            server: spec.name,
            error,
        })?;
        let mut tree = ProcessTree::attach(&child).unwrap_or_else(|_| ProcessTree::empty());
        let (Some(stdout), Some(stdin)) = (child.stdout.take(), child.stdin.take()) else {
            let _ = tree.terminate();
            let _ = child.kill().await;
            return Err(McpError::Rpc(format!("{} stdio missing", spec.name)));
        };
        let startup = tokio::time::timeout(timeout, async {
            let client = client_info().serve((stdout, stdin)).await.map_err(|e| {
                McpError::Initialization {
                    server: spec.name,
                    error: diagnostic_error(spec.redact_errors, &e),
                }
            })?;
            let discovered = client
                .list_all_tools()
                .await
                .map_err(|e| McpError::Discovery {
                    server: spec.name,
                    error: diagnostic_error(spec.redact_errors, &e),
                })?;
            Ok((client, (spec.select_tools)(discovered)?))
        });
        let result = if let Some(shutdown) = shutdown {
            tokio::select! {
                biased;
                _ = shutdown.changed() => Err(McpError::Shutdown(spec.name)),
                result = startup => result.map_err(|_| McpError::Timeout(timeout_ms)).and_then(|result| result),
            }
        } else {
            startup
                .await
                .map_err(|_| McpError::Timeout(timeout_ms))
                .and_then(|result| result)
        };
        match result {
            Ok((client, tools)) => {
                let peer = client.peer().clone();
                Ok(Self {
                    client,
                    child,
                    tree,
                    peer,
                    tools,
                })
            }
            Err(error) => {
                let _ = tree.terminate();
                if let Err(cleanup) = child.kill().await {
                    return Err(McpError::Cleanup {
                        server: spec.name,
                        cause: error.restart_reason(),
                        error: cleanup,
                    });
                }
                Err(error)
            }
        }
    }

    async fn close(mut self, name: &'static str, redact_errors: bool) -> Result<(), McpError> {
        let close = match tokio::time::timeout(Duration::from_secs(5), self.client.close())
            .await
            .map_err(|_| McpError::Rpc(format!("{name} cleanup timed out")))
            .and_then(|result| {
                result.map_err(|e| {
                    McpError::Rpc(format!(
                        "{name} cleanup failed: {}",
                        diagnostic_error(redact_errors, &e)
                    ))
                })
            }) {
            Ok(QuitReason::Cancelled | QuitReason::Closed) => Ok(()),
            Ok(other) => Err(McpError::Rpc(format!(
                "Unexpected {name} shutdown: {}",
                diagnostic_error(redact_errors, &format!("{other:?}"))
            ))),
            Err(error) => Err(error),
        };
        let _ = self.tree.terminate();
        match tokio::time::timeout(Duration::from_secs(5), self.child.wait()).await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => {
                return Err(McpError::Rpc(format!("{name} wait failed: {error}")));
            }
            Err(_) => self
                .child
                .kill()
                .await
                .map_err(|e| McpError::Rpc(format!("{name} termination failed: {e}")))?,
        }
        close
    }
}

impl StdioManager {
    pub fn pending_web_key() -> Self {
        let (shutdown, _) = watch::channel(false);
        Self {
            state: Arc::new(RwLock::new(ProcessState {
                status: ProcessStatus {
                    state: "awaiting_key",
                    restart_attempts: 0,
                    last_error: None,
                },
                accepting: false,
                stop_requested: false,
                web_key_gated: true,
                web_key: None,
                web_writes: None,
                web_backend: None,
                peer: None,
                tools: Value::Null,
                #[cfg(test)]
                child_id: None,
            })),
            shutdown,
            supervisor: Mutex::new(None),
            name: "modelM8",
            redact_errors: true,
        }
    }

    pub fn web_key_gated(&self) -> bool {
        self.state
            .read()
            .expect("MCP process state lock poisoned")
            .web_key_gated
    }

    pub fn awaits_web_key(&self) -> bool {
        let state = self.state.read().expect("MCP process state lock poisoned");
        state.web_key_gated && !state.stop_requested && state.status.state == "awaiting_key"
    }

    /// The key entered in the web view, for keeping it out of chat content.
    pub(crate) fn web_key(&self) -> Option<Arc<WebKey>> {
        self.state
            .read()
            .expect("MCP process state lock poisoned")
            .web_key
            .clone()
    }

    /// `Some(allow_writes)` when the web test view started modelM8. Only that
    /// explicit start gives chats the full tool catalog.
    pub(crate) fn web_test_writes(&self) -> Option<bool> {
        self.state
            .read()
            .expect("MCP process state lock poisoned")
            .web_writes
    }

    /// The 2c8 address the web test view connected to.
    pub(crate) fn web_backend(&self) -> Option<String> {
        self.state
            .read()
            .expect("MCP process state lock poisoned")
            .web_backend
            .clone()
    }

    #[cfg(test)]
    #[cfg_attr(not(unix), allow(dead_code))] // W-C1: used by the unix-only tests
    pub(crate) fn connect_web_backend_for_test(&self, backend: &str) {
        self.state
            .write()
            .expect("MCP process state lock poisoned")
            .web_backend = Some(backend.to_owned());
    }

    pub async fn start_with_web_key(
        &self,
        command: &Path,
        timeout_ms: u64,
        key: String,
    ) -> Result<(), ()> {
        self.start_with_web_settings(command, timeout_ms, key, None)
            .await
    }

    pub(crate) async fn start_with_web_settings(
        &self,
        command: &Path,
        timeout_ms: u64,
        key: String,
        settings: Option<(String, bool)>,
    ) -> Result<(), ()> {
        let mut supervisor = self.supervisor.lock().await;
        let mut state = self.state.write().expect("MCP process state lock poisoned");
        if state.stop_requested || state.status.state != "awaiting_key" || supervisor.is_some() {
            return Err(());
        }
        state.status.state = "starting";
        let mut receiver = self.shutdown.subscribe();
        let state_ref = self.state.clone();
        let mut spec = modelm8_process_spec(command);
        state.web_writes = settings.as_ref().map(|(_, allow_writes)| *allow_writes);
        state.web_backend = settings.as_ref().map(|(base_url, _)| base_url.clone());
        spec.web_settings = settings;
        let key = Arc::new(WebKey(key));
        state.web_key = Some(key.clone());
        spec.web_key = Some(key);
        *supervisor = Some(tokio::spawn(async move {
            let connection = match StdioConnection::start(&spec, timeout_ms, Some(&mut receiver))
                .await
            {
                Ok(connection) => connection,
                Err(McpError::Shutdown(_)) => return Ok(()),
                Err(error) => {
                    let mut current = state_ref.write().expect("MCP process state lock poisoned");
                    current.status.state = "failed";
                    current.status.last_error = Some(error.restart_reason());
                    current.web_key = None;
                    return Err(error);
                }
            };
            let accepting = {
                let mut current = state_ref.write().expect("MCP process state lock poisoned");
                if current.stop_requested {
                    false
                } else {
                    current.peer = Some(connection.peer.clone());
                    current.tools = connection.tools.clone();
                    #[cfg(test)]
                    {
                        current.child_id = connection.child.id();
                    }
                    current.web_key_gated = false;
                    current.accepting = true;
                    current.status.state = "running";
                    true
                }
            };
            if !accepting {
                return connection.close(spec.name, spec.redact_errors).await;
            }
            supervise(connection, spec, timeout_ms, state_ref, receiver).await
        }));
        Ok(())
    }

    pub(crate) async fn start_with_spec(
        spec: StdioProcessSpec,
        timeout_ms: u64,
    ) -> Result<Self, McpError> {
        let connection = StdioConnection::start(&spec, timeout_ms, None).await?;
        let state = Arc::new(RwLock::new(ProcessState {
            status: ProcessStatus {
                state: "running",
                restart_attempts: 0,
                last_error: None,
            },
            accepting: true,
            stop_requested: false,
            web_key_gated: false,
            web_key: spec.web_key.clone(),
            web_writes: None,
            web_backend: None,
            peer: Some(connection.peer.clone()),
            tools: connection.tools.clone(),
            #[cfg(test)]
            child_id: connection.child.id(),
        }));
        let (shutdown, receiver) = watch::channel(false);
        let supervisor = tokio::spawn(supervise(
            connection,
            spec.clone(),
            timeout_ms,
            state.clone(),
            receiver,
        ));
        Ok(Self {
            state,
            shutdown,
            supervisor: Mutex::new(Some(supervisor)),
            name: spec.name,
            redact_errors: spec.redact_errors,
        })
    }

    pub fn status(&self) -> ProcessStatus {
        let state = self.state.read().expect("MCP process state lock poisoned");
        let mut status = state.status.clone();
        if state.stop_requested && !matches!(status.state, "stopped" | "failed") {
            status.state = "stopping";
            return status;
        }
        if status.state == "running" && state.peer.as_ref().is_none_or(Peer::is_transport_closed) {
            status.state = "disconnected";
            status.last_error = Some("transport_closed");
        }
        status
    }

    #[cfg(test)]
    #[cfg_attr(not(unix), allow(dead_code))] // W-C1: used by the unix-only tests
    fn connected(&self) -> bool {
        self.status().connected()
    }

    pub fn tools(&self) -> Result<Value, McpError> {
        let all = self.all_tools()?;
        if self.name != "modelM8" {
            return Ok(all);
        }
        Ok(Value::Array(
            all.as_array()
                .into_iter()
                .flatten()
                .filter(|tool| {
                    tool["function"]["name"]
                        .as_str()
                        .is_some_and(crate::tools::is_consume_tool)
                })
                .cloned()
                .collect(),
        ))
    }

    /// The usage rules the server sent when the connection was set up. A general agent
    /// receives them as part of its context; an IMS run has to pass them on itself.
    pub(crate) fn server_instructions(&self) -> Option<String> {
        let state = self.state.read().expect("MCP process state lock poisoned");
        let info = state.peer.as_ref()?.peer_info()?;
        info.instructions
            .clone()
            .filter(|text| !text.trim().is_empty())
    }

    pub(crate) fn all_tools(&self) -> Result<Value, McpError> {
        let state = self.state.read().expect("MCP process state lock poisoned");
        if !state.accepting
            || state.status.state != "running"
            || state.peer.as_ref().is_none_or(Peer::is_transport_closed)
        {
            let status = if state.stop_requested {
                "stopping"
            } else if !state.accepting {
                state.status.state
            } else if state.status.state == "running" {
                "disconnected"
            } else {
                state.status.state
            };
            return Err(McpError::Unavailable {
                server: self.name,
                state: status,
            });
        }
        let mut tools = state.tools.clone();
        strip_marks(&mut tools);
        Ok(tools)
    }

    /// As `all_tools`, with modelM8's marking of which activities each tool belongs to.
    pub(crate) fn marked_tools(&self) -> Result<Value, McpError> {
        self.all_tools()?;
        let state = self.state.read().expect("MCP process state lock poisoned");
        Ok(state.tools.clone())
    }

    fn peer_for_tool(&self, name: &str) -> Result<Peer<rmcp::RoleClient>, McpError> {
        let state = self.state.read().expect("MCP process state lock poisoned");
        if !state.accepting {
            return Err(McpError::Unavailable {
                server: self.name,
                state: if state.stop_requested {
                    "stopping"
                } else {
                    state.status.state
                },
            });
        }
        if state.status.state != "running" {
            return Err(McpError::Unavailable {
                server: self.name,
                state: state.status.state,
            });
        }
        let peer = state
            .peer
            .as_ref()
            .filter(|peer| !peer.is_transport_closed())
            .ok_or(McpError::Unavailable {
                server: self.name,
                state: "disconnected",
            })?;
        if !state
            .tools
            .as_array()
            .is_some_and(|tools| tools.iter().any(|tool| tool["function"]["name"] == name))
        {
            return Err(McpError::Rpc(format!(
                "Tool {name} is unavailable or not permitted"
            )));
        }
        Ok(peer.clone())
    }

    pub(crate) async fn call_tool(
        &self,
        name: &str,
        arguments: serde_json::Map<String, Value>,
    ) -> Result<rmcp::model::CallToolResult, McpError> {
        if self.name == "modelM8" && !crate::tools::is_consume_tool(name) {
            return Err(McpError::Rpc("Tool is unavailable or not permitted".into()));
        }
        self.call_discovered_tool(name, arguments).await
    }

    pub(crate) async fn call_discovered_tool(
        &self,
        name: &str,
        arguments: serde_json::Map<String, Value>,
    ) -> Result<rmcp::model::CallToolResult, McpError> {
        self.peer_for_tool(name)?
            .call_tool(CallToolRequestParams::new(name.to_string()).with_arguments(arguments))
            .await
            .map_err(|error| McpError::Transport {
                server: self.name,
                error: diagnostic_error(self.redact_errors, &error),
            })
    }

    pub fn begin_stop(self: &Arc<Self>) {
        {
            let mut state = self.state.write().expect("MCP process state lock poisoned");
            if state.stop_requested {
                return;
            }
            state.accepting = false;
            state.stop_requested = true;
        }
        self.shutdown.send_replace(true);
        let manager = self.clone();
        tokio::spawn(async move {
            if manager.close().await.is_err() {
                tracing::error!("{} process stop failed", manager.name);
            }
        });
    }

    pub async fn close(&self) -> Result<(), McpError> {
        {
            let mut state = self.state.write().expect("MCP process state lock poisoned");
            state.accepting = false;
            state.stop_requested = true;
        }
        self.shutdown.send_replace(true);
        let mut supervisor = self.supervisor.lock().await;
        if let Some(handle) = supervisor.as_mut() {
            let result = handle
                .await
                .map_err(|_| McpError::Rpc(format!("{} supervisor failed", self.name)))
                .and_then(|result| result);
            supervisor.take();
            if let Err(error) = result {
                let mut state = self.state.write().expect("MCP process state lock poisoned");
                state.status.state = "failed";
                state.status.last_error = Some("cleanup_failed");
                state.web_key = None;
                return Err(error);
            }
        }
        let mut state = self.state.write().expect("MCP process state lock poisoned");
        state.web_key = None;
        if state.status.last_error == Some("cleanup_failed") {
            return Err(McpError::Rpc(format!("{} cleanup failed", self.name)));
        }
        state.status.state = "stopped";
        Ok(())
    }
}

async fn supervise(
    mut connection: StdioConnection,
    spec: StdioProcessSpec,
    timeout_ms: u64,
    state: Arc<RwLock<ProcessState>>,
    mut shutdown: watch::Receiver<bool>,
) -> Result<(), McpError> {
    let mut attempts = 0;
    loop {
        let started = Instant::now();
        let mut check_transport = tokio::time::interval(Duration::from_millis(250));
        let reason = loop {
            tokio::select! {
                biased;
                _ = shutdown.changed() => {
                    {
                        let mut current = state.write().expect("MCP process state lock poisoned");
                        current.status.state = "stopping";
                        current.peer = None;
                    }
                    return connection.close(spec.name, spec.redact_errors).await;
                }
                result = connection.child.wait() => {
                    break if result.is_ok() { "process_exited" } else { "process_wait_failed" };
                }
                _ = check_transport.tick() => {
                    if connection.peer.is_transport_closed() {
                        break "transport_closed";
                    }
                }
            }
        };
        attempts = attempts_after_uptime(attempts, started.elapsed());
        {
            let mut current = state.write().expect("MCP process state lock poisoned");
            current.status.state = "restarting";
            current.status.last_error = Some(reason);
            current.peer = None;
            current.tools = Value::Null;
        }
        tracing::warn!(reason, "{} process disconnected", spec.name);
        if let Err(error) = connection.close(spec.name, spec.redact_errors).await {
            tracing::error!("{} process cleanup failed: {error}", spec.name);
            let mut current = state.write().expect("MCP process state lock poisoned");
            current.status.state = "failed";
            current.status.last_error = Some("cleanup_failed");
            return Err(error);
        }
        loop {
            if attempts >= MAX_RESTART_ATTEMPTS {
                let mut current = state.write().expect("MCP process state lock poisoned");
                current.status.state = "failed";
                tracing::error!("{} restart limit reached", spec.name);
                return Ok(());
            }
            attempts += 1;
            {
                let mut current = state.write().expect("MCP process state lock poisoned");
                current.status.restart_attempts = attempts;
            }
            let delay = Duration::from_secs(1 << (attempts - 1));
            tokio::select! {
                biased;
                _ = shutdown.changed() => {
                    state.write().expect("MCP process state lock poisoned").status.state = "stopping";
                    return Ok(());
                }
                _ = tokio::time::sleep(delay) => {}
            }
            match StdioConnection::start(&spec, timeout_ms, Some(&mut shutdown)).await {
                Ok(next) => {
                    let mut current = state.write().expect("MCP process state lock poisoned");
                    current.peer = Some(next.peer.clone());
                    current.tools = next.tools.clone();
                    #[cfg(test)]
                    {
                        current.child_id = next.child.id();
                    }
                    current.status.state = "running";
                    connection = next;
                    tracing::info!(attempts, "{} process restarted", spec.name);
                    break;
                }
                Err(McpError::Shutdown(_)) => {
                    state
                        .write()
                        .expect("MCP process state lock poisoned")
                        .status
                        .state = "stopping";
                    return Ok(());
                }
                Err(error @ McpError::Cleanup { .. }) => {
                    let mut current = state.write().expect("MCP process state lock poisoned");
                    current.status.state = "failed";
                    current.status.last_error = Some("cleanup_failed");
                    tracing::error!("{} restart cleanup failed", spec.name);
                    return Err(error);
                }
                Err(error) => {
                    let reason = error.restart_reason();
                    state
                        .write()
                        .expect("MCP process state lock poisoned")
                        .status
                        .last_error = Some(reason);
                    tracing::warn!(attempts, reason, "{} restart failed", spec.name);
                }
            }
        }
    }
}
impl StdioManager {
    pub async fn start(command: &Path, timeout_ms: u64) -> Result<Self, McpError> {
        Self::start_with_spec(modelm8_process_spec(command), timeout_ms).await
    }
}

fn client_info() -> ClientConfig {
    ClientConfig::new(
        ClientCapabilities::default(),
        Implementation::new("jaine-agent", env!("CARGO_PKG_VERSION")),
    )
    .with_protocol_version(ProtocolVersion::V_2025_11_25)
}

fn diagnostic_error(redact: bool, error: &impl std::fmt::Display) -> String {
    if redact {
        "details omitted".into()
    } else {
        error.to_string()
    }
}

fn modelm8_process_spec(command: &Path) -> StdioProcessSpec {
    StdioProcessSpec {
        name: "modelM8",
        command: command.to_path_buf(),
        prepare: prepare_modelm8_command,
        redact_errors: true,
        select_tools: select_modelm8_tools,
        web_key: None,
        web_settings: None,
        extra_env: Vec::new(),
    }
}

/// A modelM8 process of its own for one writing IMS run: writes require a lock on one
/// repository, deleting is off and unlocking needs a restart. It uses the connection
/// settings of `parent` and never more write permission than `parent` has.
pub(crate) async fn start_run_process(
    parent: &StdioManager,
    command: &Path,
    timeout_ms: u64,
) -> Result<StdioManager, McpError> {
    start_locked_process(parent, command, timeout_ms, false).await
}

/// A process that may delete a whole repository, for one a run created and the user asks
/// to have made again. It is never handed to the agent.
pub(crate) async fn start_delete_process(
    parent: &StdioManager,
    command: &Path,
    timeout_ms: u64,
) -> Result<StdioManager, McpError> {
    start_locked_process(parent, command, timeout_ms, true).await
}

async fn start_locked_process(
    parent: &StdioManager,
    command: &Path,
    timeout_ms: u64,
    delete_repository: bool,
) -> Result<StdioManager, McpError> {
    let writes_allowed = match parent.web_test_writes() {
        Some(allowed) => allowed,
        None => std::env::var("TWO_C8_ALLOW_WRITES").is_ok_and(|v| v.eq_ignore_ascii_case("true")),
    };
    if !writes_allowed {
        return Err(McpError::Rpc(
            "Writing is switched off for this modelM8 connection".into(),
        ));
    }
    let mut spec = modelm8_process_spec(command);
    spec.web_key = parent.web_key();
    spec.web_settings = parent.web_backend().map(|url| (url, true));
    spec.extra_env = vec![
        ("TWO_C8_ALLOW_WRITES", "true"),
        (
            "TWO_C8_ALLOW_DELETES",
            if delete_repository { "true" } else { "false" },
        ),
        (
            "TWO_C8_ALLOW_REPOSITORY_DELETE",
            if delete_repository { "true" } else { "false" },
        ),
        ("TWO_C8_WRITE_REQUIRE_LOCK", "true"),
        ("TWO_C8_WRITE_AUTO_LOCK_ON_CREATE", "false"),
        ("TWO_C8_WRITE_UNLOCK_MODE", "restart"),
    ];
    StdioManager::start_with_spec(spec, timeout_ms).await
}

/// How a call from an IMS run ended, as far as the run's journal needs to know.
pub(crate) enum RunCallError {
    /// It failed before anything could have changed.
    NotSent(String),
    /// modelM8 or 2c8 answered with an error: nothing was applied.
    Rejected(String),
    /// Possibly sent without a usable answer.
    Unknown(String),
}

pub(crate) async fn call_run_tool(
    manager: &StdioManager,
    name: &str,
    arguments: serde_json::Map<String, Value>,
) -> Result<McpTextResult, RunCallError> {
    // An IMS run's own calls, the agent's and JAIne's, with what was sent and answered.
    if crate::debuglog::enabled() {
        crate::debuglog::log(
            "modelm8.call",
            serde_json::json!({"tool": name, "run": true, "args": &arguments}),
        );
    }
    let started = std::time::Instant::now();
    let answered = manager.call_discovered_tool(name, arguments).await;
    if crate::debuglog::enabled() {
        let ms = started.elapsed().as_millis() as u64;
        match &answered {
            Ok(result) => {
                let text: Vec<&str> = result
                    .content
                    .iter()
                    .filter_map(|content| content.as_text().map(|text| text.text.as_str()))
                    .collect();
                crate::debuglog::log(
                    "modelm8.result",
                    serde_json::json!({"tool": name, "run": true, "ms": ms, "isError": result.is_error, "text": text.join("\n"), "structured": result.structured_content}),
                );
            }
            Err(error) => crate::debuglog::log(
                "modelm8.error",
                serde_json::json!({"tool": name, "run": true, "ms": ms, "error": format!("{error:?}")}),
            ),
        }
    }
    let result = match answered {
        Ok(result) => result,
        Err(error) if error.stopped_before_execution() => {
            return Err(RunCallError::NotSent(error.to_string()));
        }
        Err(error) => return Err(RunCallError::Unknown(error.to_string())),
    };
    if result.is_error.unwrap_or(false) {
        let text: String = result
            .content
            .iter()
            .filter_map(|content| content.as_text().map(|text| text.text.as_str()))
            .collect::<Vec<_>>()
            .join("\n")
            .chars()
            // Long enough to keep what a multi-step tool says it had already written.
            .take(1500)
            .collect();
        let lower = text.to_ascii_lowercase();
        return Err(if lower.starts_with("nothing was written to 2c8.") {
            RunCallError::Rejected(text)
        } else if lower.starts_with("write blocked") {
            RunCallError::NotSent(text)
        } else if lower.contains("failed with 5") {
            // A server-side failure can have applied part of the change.
            RunCallError::Unknown(text)
        } else {
            RunCallError::Rejected(text)
        });
    }
    tool_result(name, result).map_err(|error| RunCallError::Unknown(error.to_string()))
}

/// The distribution root when `command` is the bundled launcher of this installation.
pub(crate) fn bundled_root(command: &Path) -> Option<PathBuf> {
    let root = crate::paths::distribution_root(&std::env::current_exe().ok()?)?;
    (crate::platform::layout::modelm8_launcher(&root) == command).then_some(root)
}

fn prepare_modelm8_command(command: &Path) -> Result<Command, McpError> {
    let launch =
        modelm8_launch(command, bundled_root(command).as_deref()).map_err(McpError::Rpc)?;
    let mut process = Command::new(&launch.program);
    process.args(&launch.args);
    apply_base_env(&mut process, EnvProfile::Modelm8);
    process.envs(launch.env.iter().map(|(name, value)| (name, value)));
    process.current_dir(&launch.cwd);
    for name in [
        "TWO_C8_BASE_URL",
        "TWO_C8_API_KEY",
        "KNOWLEDGE_DIR",
        "TWO_C8_ALLOW_WRITES",
        "TWO_C8_ALLOW_DELETES",
        "TWO_C8_WRITE_REQUIRE_LOCK",
        "TWO_C8_WRITE_AUTO_LOCK_ON_CREATE",
        "TWO_C8_WRITE_UNLOCK_MODE",
        "TWO_C8_WRITE_UNLOCK_PHRASE",
        "TWO_C8_WRITE_DENY_REPOSITORY_IDS",
        "TWO_C8_WRITE_DENY_REPOSITORY_NAMES",
    ] {
        if let Some(value) = std::env::var_os(name) {
            process.env(name, value);
        }
    }
    Ok(process)
}

/// The key a discovered tool keeps modelM8's activity marking under, beside its schema.
pub(crate) const BASE_FOR: &str = "baseFor";
const BASE_FOR_META: &str = "modelm8/baseFor";

fn strip_marks(tools: &mut Value) {
    for tool in tools.as_array_mut().into_iter().flatten() {
        if let Some(tool) = tool.as_object_mut() {
            tool.remove(BASE_FOR);
        }
    }
}

fn select_modelm8_tools(discovered: Vec<rmcp::model::Tool>) -> Result<Value, McpError> {
    let tools: Vec<Value> = discovered
        .into_iter()
        .map(|tool| {
            let mut entry = json!({"type": "function", "function": {
                "name": tool.name, "description": tool.description,
                "parameters": tool.input_schema
            }});
            if let Some(activities) = tool
                .meta
                .as_ref()
                .and_then(|meta| meta.0.get(BASE_FOR_META))
            {
                entry[BASE_FOR] = activities.clone();
            }
            entry
        })
        .collect();
    if !tools
        .iter()
        .any(|tool| tool["function"]["name"] == "list_repositories")
    {
        return Err(McpError::MissingRequiredTool);
    }
    Ok(Value::Array(tools))
}
fn text_from_content(content: &Value) -> Result<String, McpError> {
    if let Some(s) = content.as_str() {
        return Ok(s.to_string());
    }
    if let Some(arr) = content.as_array() {
        let parts: Vec<&str> = arr
            .iter()
            .filter(|item| item.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .collect();
        let text = parts.join("\n").trim().to_string();
        if !text.is_empty() {
            return Ok(text);
        }
    }
    serde_json::to_string_pretty(content).map_err(|e| McpError::Rpc(e.to_string()))
}

pub async fn call_modelm8_tool(
    config: &Config,
    name: &str,
    args: Value,
) -> Result<McpTextResult, McpError> {
    call_modelm8_tool_inner(config, name, args, false).await
}

pub(crate) async fn call_discovered_modelm8_tool(
    config: &Config,
    name: &str,
    args: Value,
) -> Result<McpTextResult, McpError> {
    call_modelm8_tool_inner(config, name, args, true).await
}

async fn call_modelm8_tool_inner(
    config: &Config,
    name: &str,
    args: Value,
    discovered: bool,
) -> Result<McpTextResult, McpError> {
    if !crate::debuglog::enabled() {
        return call_modelm8_tool_unlogged(config, name, args, discovered).await;
    }
    let target = config
        .modelm8_command
        .as_ref()
        .map(|command| format!("stdio: {}", command.display()))
        .unwrap_or_else(|| config.modelm8_url.clone());
    crate::debuglog::log(
        "modelm8.call",
        serde_json::json!({"tool": name, "discovered": discovered, "target": target, "args": args}),
    );
    let started = std::time::Instant::now();
    let result = call_modelm8_tool_unlogged(config, name, args, discovered).await;
    let ms = started.elapsed().as_millis() as u64;
    match &result {
        Ok(reply) => crate::debuglog::log(
            "modelm8.result",
            serde_json::json!({"tool": name, "ms": ms, "text": reply.text, "structured": reply.structured}),
        ),
        Err(error) => crate::debuglog::log(
            "modelm8.error",
            serde_json::json!({"tool": name, "ms": ms, "error": error.to_string()}),
        ),
    }
    result
}

async fn call_modelm8_tool_unlogged(
    config: &Config,
    name: &str,
    args: Value,
    discovered: bool,
) -> Result<McpTextResult, McpError> {
    let safe_name = trusted_tool_name(name);
    let arguments = args
        .as_object()
        .cloned()
        .ok_or_else(|| McpError::Rpc("Tool arguments must be an object".into()))?;
    let timeout = Duration::from_millis(config.mcp_timeout_ms);
    let operation = async {
        if let Some(manager) = &config.modelm8_process {
            let result = if discovered {
                manager.call_discovered_tool(name, arguments).await
            } else {
                manager.call_tool(name, arguments).await
            }
            .map_err(|error| {
                // The message shown to the user leaves out details; the debug log keeps them.
                crate::debuglog::log(
                    "modelm8.error.raw",
                    serde_json::json!({"tool": name, "error": format!("{error:?}")}),
                );
                error
            })
            .map_err(|error| match error {
                McpError::Transport { server, .. } => McpError::Transport {
                    server,
                    error: format!("tool {safe_name} failed (details omitted)"),
                },
                McpError::Rpc(_) if safe_name == "unknown tool" => {
                    McpError::Rpc("Tool is unavailable or not permitted".into())
                }
                other => other,
            })?;
            return tool_result(name, result);
        }
        if config.modelm8_command.is_some() {
            return Err(McpError::Rpc("modelM8 process is not initialized".into()));
        }
        let http_client = reqwest::Client::builder()
            .timeout(timeout)
            .build()
            .map_err(|_| McpError::Rpc("modelM8 HTTP client setup failed".into()))?;
        let transport = StreamableHttpClientTransport::with_client(
            http_client,
            StreamableHttpClientTransportConfig::with_uri(config.modelm8_url.clone()),
        );
        let client = client_info()
            .serve(transport)
            .await
            .map_err(|_| McpError::Rpc("modelM8 initialization failed (details omitted)".into()))?;
        let result = client
            .call_tool(CallToolRequestParams::new(name.to_string()).with_arguments(arguments))
            .await
            .map_err(|_| {
                McpError::Rpc(format!(
                    "modelM8 request failed for {safe_name} (details omitted)"
                ))
            });
        let close = client
            .cancel()
            .await
            .map_err(|_| McpError::Rpc("modelM8 client cleanup failed (details omitted)".into()))
            .and_then(|reason| match reason {
                QuitReason::JoinError(_) => Err(McpError::Rpc(
                    "modelM8 client cleanup failed (details omitted)".into(),
                )),
                QuitReason::Cancelled | QuitReason::Closed => Ok(()),
                _ => Err(McpError::Rpc(
                    "Unexpected modelM8 client shutdown (details omitted)".into(),
                )),
            });
        let result = match (result, close) {
            (Err(err), Err(close_err)) => {
                tracing::warn!("{close_err}");
                return Err(err);
            }
            (Err(err), _) | (_, Err(err)) => return Err(err),
            (Ok(result), Ok(_)) => result,
        };
        tool_result(name, result)
    };
    tokio::time::timeout(timeout, operation)
        .await
        .map_err(|_| McpError::Timeout(config.mcp_timeout_ms))?
}

pub(crate) async fn discover_modelm8_tools(config: &Config) -> Result<Value, McpError> {
    if let Some(manager) = &config.modelm8_process {
        return manager.all_tools();
    }
    if config.modelm8_command.is_some() {
        return Err(McpError::Rpc("modelM8 process is not initialized".into()));
    }
    let timeout = Duration::from_millis(config.mcp_timeout_ms);
    tokio::time::timeout(timeout, async {
        let http_client = reqwest::Client::builder()
            .timeout(timeout)
            .build()
            .map_err(|_| McpError::Rpc("modelM8 HTTP client setup failed".into()))?;
        let transport = StreamableHttpClientTransport::with_client(
            http_client,
            StreamableHttpClientTransportConfig::with_uri(config.modelm8_url.clone()),
        );
        let client = client_info()
            .serve(transport)
            .await
            .map_err(|_| McpError::Rpc("modelM8 initialization failed (details omitted)".into()))?;
        let result = client
            .list_all_tools()
            .await
            .map_err(|_| McpError::Rpc("modelM8 tool discovery failed (details omitted)".into()))
            .and_then(select_modelm8_tools);
        let close = client
            .cancel()
            .await
            .map_err(|_| McpError::Rpc("modelM8 client cleanup failed (details omitted)".into()));
        match (result, close) {
            (Err(error), _) => Err(error),
            (_, Err(error)) => Err(error),
            (Ok(mut tools), Ok(QuitReason::Cancelled | QuitReason::Closed)) => {
                strip_marks(&mut tools);
                Ok(tools)
            }
            _ => Err(McpError::Rpc(
                "modelM8 client cleanup failed (details omitted)".into(),
            )),
        }
    })
    .await
    .map_err(|_| McpError::Timeout(config.mcp_timeout_ms))?
}

fn tool_result(name: &str, result: rmcp::model::CallToolResult) -> Result<McpTextResult, McpError> {
    if result.is_error.unwrap_or(false) {
        return Err(modelm8_tool_error(name, &result));
    }
    let content =
        serde_json::to_value(&result.content).map_err(|e| McpError::Rpc(e.to_string()))?;
    let text = text_from_content(&content)?;
    Ok(McpTextResult {
        text,
        structured: result.structured_content,
    })
}

fn trusted_tool_name(name: &str) -> &'static str {
    crate::tools::CONSUME_TOOL_NAMES
        .iter()
        .copied()
        .find(|candidate| *candidate == name)
        .unwrap_or("unknown tool")
}

/// Field names from modelM8's "Invalid request body" check: the names the model sent and those the
/// endpoint allows. Only plain identifiers are passed on, anything else discards the whole message.
fn invalid_body_summary(text: &str) -> Option<String> {
    let rest = text.strip_prefix("Invalid request body for ")?;
    let (_, rest) = rest.split_once(": unknown field(s) ")?;
    let (unknown, rest) = rest.split_once(". Allowed top-level fields: ")?;
    let (allowed, _) = rest.split_once(". Nothing was sent to 2c8.")?;
    let names = |list: &str| -> Option<Vec<String>> {
        let names: Vec<String> = list.split(", ").map(str::to_owned).collect();
        (names.len() <= 40
            && names.iter().all(|name| {
                (1..=64).contains(&name.len())
                    && name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
            }))
        .then_some(names)
    };
    Some(format!(
        "unknown field(s) {}; allowed top-level fields: {}; nothing was sent to 2c8",
        names(unknown)?.join(", "),
        names(allowed)?.join(", ")
    ))
}

fn modelm8_tool_error(name: &str, result: &rmcp::model::CallToolResult) -> McpError {
    let name = trusted_tool_name(name);
    for content in &result.content {
        if let Some(summary) = content
            .as_text()
            .and_then(|text| invalid_body_summary(&text.text))
        {
            return McpError::Rpc(format!("modelM8 invalid request body in {name}: {summary}"));
        }
    }
    let mut class = "tool error";
    let mut status = None;
    for content in &result.content {
        if let Some(text) = content.as_text().map(|text| text.text.as_str()) {
            if text.to_ascii_lowercase().starts_with("write blocked") {
                class = "write blocked";
                break;
            }
            if let Some(rest) = text.strip_prefix("2c8 API ")
                && let Some((method, path)) = rest.split_once(' ')
                && ["GET", "POST", "PUT", "PATCH", "DELETE"].contains(&method)
                && path.starts_with('/')
                && let Some((_, suffix)) = path.split_once(" failed with ")
            {
                let bytes = suffix.as_bytes();
                if bytes.len() >= 4
                    && bytes[..3].iter().all(u8::is_ascii_digit)
                    && matches!(bytes[3], b':' | b' ')
                    && let Ok(code) = suffix[..3].parse::<u16>()
                    && (100..=599).contains(&code)
                {
                    class = "2c8 API error";
                    status = Some(code);
                    break;
                }
            }
        }
    }
    let status = status
        .map(|code| format!(" (HTTP {code}, reported)"))
        .unwrap_or_default();
    McpError::Rpc(format!(
        "modelM8 {class} in {name}{status}; details omitted"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn modelm8_error_boundary_discards_all_untrusted_content() {
        let secret = "synthetic-token-123";
        for (text, expected) in [
            (
                format!("2c8 API GET /repo/{secret} failed with 503: {secret}"),
                "2c8 API error in find_models (HTTP 503, reported)",
            ),
            (
                format!("Write blocked: {secret}"),
                "write blocked in find_models",
            ),
            (format!("other error {secret}"), "tool error in find_models"),
            (
                format!("2c8 API GET /repo failed with 999: {secret}"),
                "tool error in find_models",
            ),
            (
                format!("2c8 API GET /repo failed with 50é: {secret}"),
                "tool error in find_models",
            ),
            (String::new(), "tool error in find_models"),
            (
                "Invalid request body for POST /api/v1/repositories/{repositoryId}/languages: unknown field(s) locale. Allowed top-level fields: uuid, name, iso. Nothing was sent to 2c8.".into(),
                "invalid request body in find_models: unknown field(s) locale; allowed top-level fields: uuid, name, iso; nothing was sent to 2c8",
            ),
            (
                format!("Invalid request body for POST /x: unknown field(s) {secret} é. Allowed top-level fields: a. Nothing was sent to 2c8."),
                "tool error in find_models",
            ),
        ] {
            let result = serde_json::from_value(json!({
                "isError": true,
                "content": [{"type":"text","text":text}],
                "structuredContent": {"secret": secret}
            }))
            .unwrap();
            let error = tool_result("find_models", result).unwrap_err().to_string();
            assert!(error.contains(expected), "{error}");
            assert!(!error.contains(secret), "{error}");
        }
        let result = serde_json::from_value(json!({
            "isError": true, "content": [], "structuredContent": {"secret":secret}
        }))
        .unwrap();
        let error = tool_result(secret, result).unwrap_err().to_string();
        assert!(error.contains("unknown tool"));
        assert!(!error.contains(secret));
    }

    #[test]
    fn modelm8_success_preserves_text_and_structured_content() {
        let result = serde_json::from_value(json!({
            "isError": false,
            "content": [{"type":"text", "text":"2c8 API GET /x failed with 500: success data"}],
            "structuredContent": {"value":"synthetic-success"}
        }))
        .unwrap();
        let result = tool_result("find_models", result).unwrap();
        assert_eq!(result.text, "2c8 API GET /x failed with 500: success data");
        assert_eq!(
            result.structured,
            Some(json!({"value":"synthetic-success"}))
        );
    }

    #[test]
    fn restart_budget_resets_only_after_stable_uptime() {
        assert_eq!(attempts_after_uptime(3, Duration::from_millis(59_999)), 3);
        assert_eq!(attempts_after_uptime(3, Duration::from_secs(60)), 0);
    }

    fn mock_command() -> std::path::PathBuf {
        crate::test_support::mock_mcp()
    }

    fn stdio_config(command: &Path, manager: Arc<StdioManager>) -> Config {
        Config {
            logins: Default::default(),
            port: 0,
            agent_token: String::new(),
            cors_origin: None,
            modelm8_url: String::new(),
            modelm8_command: Some(command.to_path_buf()),
            modelm8_process: Some(manager),
            mcp_timeout_ms: 5000,
            ollama_base_url: String::new(),
            ollama_model: String::new(),
            ollama_timeout_ms: 50,
            use_llm: false,
            max_tool_rounds: 0,
            source_grounded: false,
            copilot: None,
        }
    }

    #[tokio::test]
    async fn modelm8_stdio_errors_are_redacted_before_return() {
        let command = mock_command();
        let manager = Arc::new(StdioManager::start(&command, 5000).await.unwrap());
        let config = stdio_config(&command, manager.clone());
        for (query, expected, secret) in [
            ("secret-error", "HTTP 403", "secret-stdio"),
            ("secret-rpc", "request failed", "secret-rpc"),
        ] {
            let error = call_modelm8_tool(&config, "list_repositories", json!({"query": query}))
                .await
                .unwrap_err()
                .to_string();
            assert!(error.contains(expected), "{error}");
            assert!(!error.contains(secret), "{error}");
        }
        manager.close().await.unwrap();
        std::fs::remove_dir_all(command.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    async fn modelm8_stdio_stderr_is_not_inherited() {
        const MARKER: &str = "JAINE_TEST_SECRET_STDERR_CHILD";
        if std::env::var_os(MARKER).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "mcp::tests::modelm8_stdio_stderr_is_not_inherited",
                    "--nocapture",
                ])
                .env(MARKER, "1")
                .output()
                .unwrap();
            assert!(output.status.success());
            assert!(
                !String::from_utf8_lossy(&output.stderr).contains("synthetic-server-stderr-secret")
            );
            assert!(
                !String::from_utf8_lossy(&output.stdout).contains("synthetic-server-stderr-secret")
            );
            return;
        }
        let command = mock_command();
        std::fs::write(command.parent().unwrap().join("secret-stderr"), "").unwrap();
        let manager = StdioManager::start(&command, 5000).await.unwrap();
        manager.close().await.unwrap();
        std::fs::remove_dir_all(command.parent().unwrap()).unwrap();
    }

    async fn wait_for_state(manager: &StdioManager, expected: &str, limit: Duration) {
        tokio::time::timeout(limit, async {
            while manager.status().state != expected {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("modelM8 state transition timed out");
    }

    #[tokio::test]
    async fn independent_process_policy_is_reapplied_after_restart() {
        fn prepare(command: &Path) -> Result<Command, McpError> {
            let mut process = Command::new(command);
            process.env_clear().env("PATH", "/usr/bin:/bin");
            Ok(process)
        }
        fn select(tools: Vec<rmcp::model::Tool>) -> Result<Value, McpError> {
            Ok(Value::Array(
                tools
                    .into_iter()
                    .filter(|tool| tool.name == "find_models")
                    .map(|tool| json!({"function":{"name":tool.name}}))
                    .collect(),
            ))
        }
        let command = mock_command();
        let dir = command.parent().unwrap();
        let manager = StdioManager::start_with_spec(
            StdioProcessSpec {
                name: "test-server",
                command: command.clone(),
                prepare,
                select_tools: select,
                redact_errors: false,
                web_key: None,
                web_settings: None,
                extra_env: Vec::new(),
            },
            5000,
        )
        .await
        .unwrap();
        assert_eq!(
            manager.tools().unwrap(),
            json!([{"function":{"name":"find_models"}}])
        );
        assert!(
            manager
                .call_tool("list_repositories", Default::default())
                .await
                .is_err()
        );
        let error_result = manager
            .call_tool(
                "find_models",
                json!({"query":"secret-error"}).as_object().unwrap().clone(),
            )
            .await
            .unwrap();
        assert_eq!(error_result.is_error, Some(true));
        assert!(
            error_result.content[0]
                .as_text()
                .unwrap()
                .text
                .contains("secret-stdio")
        );
        let rpc_error = manager
            .call_tool(
                "find_models",
                json!({"query":"secret-rpc"}).as_object().unwrap().clone(),
            )
            .await
            .unwrap_err();
        assert!(rpc_error.to_string().contains("secret-rpc"));
        let _ = manager
            .call_tool(
                "find_models",
                json!({"query":"exit"}).as_object().unwrap().clone(),
            )
            .await;
        wait_for_state(&manager, "restarting", Duration::from_secs(2)).await;
        wait_for_state(&manager, "running", Duration::from_secs(5)).await;
        assert_eq!(std::fs::read(dir.join("starts")).unwrap().len(), 2);
        assert!(
            manager
                .call_tool("find_models", Default::default())
                .await
                .is_ok()
        );
        assert!(
            manager
                .call_tool("delete_model", Default::default())
                .await
                .is_err()
        );
        assert!(
            manager
                .call_tool("list_repositories", Default::default())
                .await
                .is_err()
        );
        assert_eq!(std::fs::read(dir.join("calls")).unwrap().len(), 4);
        manager.close().await.unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn modelm8_policy_rejects_missing_required_tool() {
        let tools = serde_json::from_value(json!([
            {"name":"find_models","inputSchema":{"type":"object"}},
            {"name":"delete_model","inputSchema":{"type":"object"}}
        ]))
        .unwrap();
        assert!(matches!(
            select_modelm8_tools(tools),
            Err(McpError::MissingRequiredTool)
        ));
    }

    #[tokio::test]
    async fn experimental_catalog_can_call_discovered_write_without_changing_default_policy() {
        let command = mock_command();
        let dir = command.parent().unwrap();
        let manager = Arc::new(StdioManager::start(&command, 5000).await.unwrap());
        let config = stdio_config(&command, manager.clone());
        assert!(
            manager
                .all_tools()
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["function"]["name"] == "delete_model")
        );
        assert!(
            !manager
                .tools()
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["function"]["name"] == "delete_model")
        );
        assert!(
            call_modelm8_tool(&config, "delete_model", json!({}))
                .await
                .is_err()
        );
        assert!(
            call_discovered_modelm8_tool(&config, "delete_model", json!({}))
                .await
                .is_ok()
        );
        assert!(
            call_discovered_modelm8_tool(&config, "not_discovered", json!({}))
                .await
                .is_err()
        );
        manager.close().await.unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn web_test_ollama_uses_discovered_tools_and_blocks_secrets() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let command = mock_command();
        let dir = command.parent().unwrap();
        let manager = Arc::new(StdioManager::pending_web_key());
        manager
            .start_with_web_settings(
                &command,
                5000,
                "web-secret".into(),
                Some(("http://127.0.0.1:9".into(), true)),
            )
            .await
            .unwrap();
        wait_for_state(&manager, "running", Duration::from_secs(10)).await;
        assert_eq!(manager.web_test_writes(), Some(true));
        let count = Arc::new(AtomicUsize::new(0));
        let app = axum::Router::new()
            .route(
                "/api/tags",
                axum::routing::get(|| async {
                    axum::Json(json!({"models":[{"name":"test-model"}]}))
                }),
            )
            .route(
                "/api/chat",
                axum::routing::post({
                    let count = count.clone();
                    move |axum::Json(body): axum::Json<Value>| {
                        let count = count.clone();
                        async move {
                            assert!(
                                body["tools"]
                                    .as_array()
                                    .unwrap()
                                    .iter()
                                    .any(|tool| tool["function"]["name"] == "delete_model")
                            );
                            let reply = if count.fetch_add(1, Ordering::SeqCst) == 0 {
                                json!({"role":"assistant","content":"","tool_calls":[
                                {"function":{"name":"delete_model","arguments":{}}}]})
                            } else {
                                json!({"role":"assistant","content":"Klart"})
                            };
                            axum::Json(json!({"message":reply}))
                        }
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let mut config = stdio_config(&command, manager.clone());
        config.agent_token = "agent-secret".into();
        config.ollama_base_url = format!("http://{address}");
        config.ollama_model = "test-model".into();
        config.ollama_timeout_ms = 10_000;
        config.use_llm = true;
        config.max_tool_rounds = 3;
        config.source_grounded = true;
        let request = |session: &str, message: &str| {
            serde_json::from_value(json!({
                "sessionId":session, "message":message,
                "context":{"repositoryId":"aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"}
            }))
            .unwrap()
        };
        let blocked = crate::chat::handle_chat(
            &config,
            &request("web-secret-test", "web-secret"),
            None,
            None,
        )
        .await;
        assert!(blocked.error.is_some());
        assert_eq!(count.load(Ordering::SeqCst), 0);
        // The rejected secret must not stay in history and block later turns.
        assert!(
            crate::sessions::get_session_turns("web-secret-test")
                .unwrap()
                .is_empty()
        );
        let response = crate::chat::handle_chat(
            &config,
            &request("web-tools-test", "Ta bort modellen"),
            None,
            None,
        )
        .await;
        assert_eq!(response.error, None);
        assert_eq!(response.reply, "Klart");
        assert_eq!(response.tools_used, ["delete_model"]);
        assert_eq!(count.load(Ordering::SeqCst), 2);
        crate::sessions::clear_session("web-secret-test").unwrap();
        crate::sessions::clear_session("web-tools-test").unwrap();
        server.abort();
        manager.close().await.unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn modelm8_process_does_not_inherit_agent_token() {
        const CHILD: &str = "JAINE_TEST_ENV_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let output = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "mcp::tests::modelm8_process_does_not_inherit_agent_token",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .env("AGENT_TOKEN", "synthetic-secret")
                .output()
                .await
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let command = mock_command();
        let manager = Arc::new(StdioManager::start(&command, 5000).await.unwrap());
        let result = call_modelm8_tool(
            &stdio_config(&command, manager.clone()),
            "list_repositories",
            json!({}),
        )
        .await
        .unwrap();
        assert!(result.text.contains("agent_token:unset"));
        manager.close().await.unwrap();
        std::fs::remove_dir_all(command.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    async fn restart_refreshes_tools_without_replaying_interrupted_call() {
        let command = mock_command();
        let dir = command.parent().unwrap();
        let manager = Arc::new(StdioManager::start(&command, 5000).await.unwrap());
        let config = stdio_config(&command, manager.clone());
        assert!(
            call_modelm8_tool(&config, "list_repositories", json!({"query":"exit"}))
                .await
                .is_err()
        );
        wait_for_state(&manager, "restarting", Duration::from_secs(2)).await;
        let health = crate::health(axum::extract::State(Arc::new(crate::AppState {
            config: config.clone(),
            project_data: None,
            approvals: Default::default(),
            warmups: Default::default(),
        })))
        .await
        .0;
        assert_eq!(health["modelm8ProcessConnected"], false);
        assert_eq!(health["modelm8Process"]["state"], "restarting");
        let mut calls = Vec::new();
        for _ in 0..8 {
            let config = config.clone();
            calls.push(tokio::spawn(async move {
                call_modelm8_tool(&config, "list_repositories", json!({})).await
            }));
        }
        for call in calls {
            assert!(call.await.unwrap().is_err());
        }
        wait_for_state(&manager, "running", Duration::from_secs(5)).await;
        assert_eq!(std::fs::read(dir.join("starts")).unwrap().len(), 2);
        assert_eq!(std::fs::read(dir.join("calls")).unwrap().len(), 1);
        assert_eq!(
            manager.tools().unwrap()[0]["function"]["description"],
            "discovered schema 2"
        );
        assert!(
            call_modelm8_tool(&config, "delete_model", json!({}))
                .await
                .is_err()
        );
        assert!(
            call_modelm8_tool(&config, "list_repositories", json!({}))
                .await
                .is_ok()
        );
        assert_eq!(std::fs::read(dir.join("calls")).unwrap().len(), 2);
        manager.close().await.unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn interrupted_tool_stops_the_llm_loop_without_a_retry() {
        for (query, expected) in [
            ("exit", "modelM8 process request failed"),
            ("delay", "MCP request timed out"),
        ] {
            assert_llm_does_not_retry(query, expected).await;
        }
    }

    async fn assert_llm_does_not_retry(query: &'static str, expected: &str) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let command = mock_command();
        let dir = command.parent().unwrap();
        let manager = Arc::new(StdioManager::start(&command, 5000).await.unwrap());
        let requests = Arc::new(AtomicUsize::new(0));
        let chats = requests.clone();
        let router = axum::Router::new()
            .route(
                "/api/tags",
                axum::routing::get(|| async {
                    axum::Json(json!({"models":[{"name":"mock-model"}]}))
                }),
            )
            .route(
                "/api/chat",
                axum::routing::post(move || {
                    let chats = chats.clone();
                    async move {
                        chats.fetch_add(1, Ordering::SeqCst);
                        axum::Json(
                            json!({"message":{"role":"assistant","content":"","tool_calls":[{
                                "function":{"name":"find_models","arguments":{"query":query}}
                            }]}}),
                        )
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let mut config = stdio_config(&command, manager.clone());
        config.ollama_base_url = format!("http://{address}");
        config.ollama_model = "mock-model".into();
        config.ollama_timeout_ms = 5000;
        config.use_llm = true;
        config.max_tool_rounds = 3;
        if query == "delay" {
            config.mcp_timeout_ms = 50;
        }
        let request: crate::chat::ChatRequest = serde_json::from_value(json!({
            "message":"list models", "context":{"repositoryId":"12345678-1234-1234-1234-123456789abc"}
        })).unwrap();
        let response = crate::chat::handle_chat(&config, &request, None, None).await;
        assert!(response.error.unwrap().contains(expected));
        assert_eq!(requests.load(Ordering::SeqCst), 1);
        assert_eq!(std::fs::read(dir.join("calls")).unwrap().len(), 1);
        server.abort();
        manager.close().await.unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn repeated_restart_failures_stop_after_backoff_limit() {
        let command = mock_command();
        let dir = command.parent().unwrap();
        let manager = Arc::new(StdioManager::start(&command, 5000).await.unwrap());
        let config = stdio_config(&command, manager.clone());
        std::fs::write(dir.join("fail-start"), "").unwrap();
        let started = Instant::now();
        assert!(
            call_modelm8_tool(&config, "list_repositories", json!({"query":"exit"}))
                .await
                .is_err()
        );
        wait_for_state(&manager, "failed", Duration::from_secs(12)).await;
        assert!(started.elapsed() >= Duration::from_secs(7));
        let status = manager.status();
        assert_eq!(status.restart_attempts, 3);
        assert_eq!(status.last_error, Some("restart_initialization_failed"));
        assert_eq!(std::fs::read(dir.join("starts")).unwrap().len(), 4);
        assert!(manager.tools().is_err());
        assert!(
            call_modelm8_tool(&config, "list_repositories", json!({}))
                .await
                .is_err()
        );
        manager.close().await.unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn repeated_crashes_after_successful_handshake_are_bounded() {
        let command = mock_command();
        let dir = command.parent().unwrap();
        let manager = Arc::new(StdioManager::start(&command, 5000).await.unwrap());
        let config = stdio_config(&command, manager.clone());
        std::fs::write(dir.join("crash-after-init"), "").unwrap();
        assert!(
            call_modelm8_tool(&config, "list_repositories", json!({"query":"exit"}))
                .await
                .is_err()
        );
        wait_for_state(&manager, "failed", Duration::from_secs(12)).await;
        assert_eq!(manager.status().restart_attempts, 3);
        assert_eq!(std::fs::read(dir.join("starts")).unwrap().len(), 4);
        assert_eq!(std::fs::read(dir.join("calls")).unwrap().len(), 1);
        manager.close().await.unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn shutdown_cancels_backoff_and_does_not_restart() {
        let command = mock_command();
        let dir = command.parent().unwrap();
        let manager = Arc::new(StdioManager::start(&command, 5000).await.unwrap());
        let config = stdio_config(&command, manager.clone());
        assert!(
            call_modelm8_tool(&config, "list_repositories", json!({"query":"exit"}))
                .await
                .is_err()
        );
        wait_for_state(&manager, "restarting", Duration::from_secs(2)).await;
        tokio::time::timeout(Duration::from_millis(800), manager.close())
            .await
            .unwrap()
            .unwrap();
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert_eq!(manager.status().state, "stopped");
        assert_eq!(std::fs::read(dir.join("starts")).unwrap().len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn explicit_stop_denies_new_calls_and_survives_request_completion() {
        let command = mock_command();
        let dir = command.parent().unwrap();
        let manager = Arc::new(StdioManager::start(&command, 5000).await.unwrap());
        let mut config = stdio_config(&command, manager.clone());
        config.agent_token = "test-token".into();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server_config = config.clone();
        let server = tokio::spawn(async move {
            axum::serve(listener, crate::router(server_config))
                .await
                .unwrap()
        });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let url = format!("http://{address}/v1/modelm8/stop");
        let unauthorized = client.post(&url).send().await.unwrap();
        assert_eq!(unauthorized.status(), axum::http::StatusCode::UNAUTHORIZED);
        assert_eq!(
            unauthorized.headers()[axum::http::header::CACHE_CONTROL],
            "no-store"
        );
        assert_eq!(
            client
                .post(&url)
                .bearer_auth("test-token")
                .body("synthetic-secret")
                .send()
                .await
                .unwrap()
                .status(),
            axum::http::StatusCode::BAD_REQUEST
        );
        assert!(manager.connected());
        let in_flight = tokio::spawn(async move {
            call_modelm8_tool(&config, "list_repositories", json!({"query":"delay"})).await
        });
        tokio::time::timeout(Duration::from_secs(2), async {
            while !dir.join("calls").exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        let response = client
            .post(&url)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::ACCEPTED);
        assert_eq!(
            response.headers()[axum::http::header::CACHE_CONTROL],
            "no-store"
        );
        assert!(!response.text().await.unwrap().contains("test-token"));
        assert!(manager.tools().is_err());
        for _ in 0..8 {
            assert!(
                manager
                    .call_tool("list_repositories", Default::default())
                    .await
                    .is_err()
            );
        }
        assert_eq!(
            client
                .post(&url)
                .bearer_auth("test-token")
                .send()
                .await
                .unwrap()
                .status(),
            axum::http::StatusCode::ACCEPTED
        );
        let _ = in_flight.await.unwrap();
        wait_for_state(&manager, "stopped", Duration::from_secs(12)).await;
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert_eq!(std::fs::read(dir.join("starts")).unwrap().len(), 1);
        assert_eq!(std::fs::read(dir.join("calls")).unwrap().len(), 1);
        assert!(manager.tools().is_err());
        server.abort();
        manager.close().await.unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn explicit_stop_during_backoff_prevents_restart() {
        let command = mock_command();
        let dir = command.parent().unwrap();
        let manager = Arc::new(StdioManager::start(&command, 5000).await.unwrap());
        let config = stdio_config(&command, manager.clone());
        assert!(
            call_modelm8_tool(&config, "list_repositories", json!({"query":"exit"}))
                .await
                .is_err()
        );
        wait_for_state(&manager, "restarting", Duration::from_secs(2)).await;
        manager.begin_stop();
        assert!(manager.tools().is_err());
        wait_for_state(&manager, "stopped", Duration::from_secs(2)).await;
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert_eq!(std::fs::read(dir.join("starts")).unwrap().len(), 1);
        manager.close().await.unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn explicit_stop_during_hung_restart_reaps_child() {
        let command = mock_command();
        let dir = command.parent().unwrap();
        let manager = Arc::new(StdioManager::start(&command, 5000).await.unwrap());
        let config = stdio_config(&command, manager.clone());
        std::fs::write(dir.join("hang-start"), "").unwrap();
        assert!(
            call_modelm8_tool(&config, "list_repositories", json!({"query":"exit"}))
                .await
                .is_err()
        );
        let pidfile = dir.join("pid");
        tokio::time::timeout(Duration::from_secs(4), async {
            while !pidfile.exists() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        let pid = std::fs::read_to_string(pidfile).unwrap();
        manager.begin_stop();
        wait_for_state(&manager, "stopped", Duration::from_secs(3)).await;
        assert!(!crate::platform::process::is_alive(pid.parse().unwrap()));
        assert!(manager.tools().is_err());
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert_eq!(std::fs::read(dir.join("starts")).unwrap().len(), 2);
        manager.close().await.unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn web_key_start_is_one_shot_authenticated_and_preserved_on_restart() {
        let command = mock_command();
        let dir = command.parent().unwrap();
        let manager = Arc::new(StdioManager::pending_web_key());
        let mut config = stdio_config(&command, manager.clone());
        config.agent_token = "test-token".into();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server_config = config.clone();
        let server = tokio::spawn(async move {
            axum::serve(listener, crate::router(server_config))
                .await
                .unwrap()
        });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let url = format!("http://{address}/v1/modelm8/api-key");
        let unauthorized = client
            .post(&url)
            .json(&json!({"apiKey":"synthetic-key-one"}))
            .send()
            .await
            .unwrap();
        assert_eq!(unauthorized.status(), axum::http::StatusCode::UNAUTHORIZED);
        assert_eq!(
            unauthorized.headers()[axum::http::header::CACHE_CONTROL],
            "no-store"
        );
        let invalid = client
            .post(&url)
            .bearer_auth("test-token")
            .body(r#"{"apiKey":"bad\nkey"}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(invalid.status(), axum::http::StatusCode::BAD_REQUEST);
        assert_eq!(
            invalid.headers()[axum::http::header::CACHE_CONTROL],
            "no-store"
        );
        let oversized = client
            .post(&url)
            .bearer_auth("test-token")
            .body("x".repeat(9000))
            .send()
            .await
            .unwrap();
        assert_eq!(oversized.status(), axum::http::StatusCode::BAD_REQUEST);
        assert_eq!(
            oversized.headers()[axum::http::header::CACHE_CONTROL],
            "no-store"
        );
        assert!(!dir.join("starts").exists());
        assert_eq!(manager.status().state, "awaiting_key");
        assert!(manager.tools().is_err());
        let chat = client
            .post(format!("http://{address}/v1/chat"))
            .bearer_auth("test-token")
            .json(&json!({"message":"synthetic", "context":{"repositoryId":"12345678-1234-1234-1234-123456789abc"}}))
            .send()
            .await
            .unwrap();
        assert_eq!(chat.status(), axum::http::StatusCode::SERVICE_UNAVAILABLE);
        let request = |key| {
            client
                .post(&url)
                .bearer_auth("test-token")
                .json(&json!({"apiKey":key}))
                .send()
        };
        let (one, two) = tokio::join!(request("synthetic-key-one"), request("synthetic-key-two"));
        let (one, two) = (one.unwrap(), two.unwrap());
        let winning_marker = if one.status() == axum::http::StatusCode::ACCEPTED {
            assert_eq!(two.status(), axum::http::StatusCode::CONFLICT);
            "one"
        } else {
            assert_eq!(one.status(), axum::http::StatusCode::CONFLICT);
            assert_eq!(two.status(), axum::http::StatusCode::ACCEPTED);
            "two"
        };
        for response in [one, two] {
            assert_eq!(
                response.headers()[axum::http::header::CACHE_CONTROL],
                "no-store"
            );
            let body = response.text().await.unwrap();
            assert!(!body.contains("synthetic-key"));
        }
        wait_for_state(&manager, "running", Duration::from_secs(5)).await;
        assert!(!manager.web_key_gated());
        let planner_key = manager.web_key().unwrap();
        // A plain key start never enables the full test catalog.
        assert_eq!(manager.web_test_writes(), None);
        assert!(planner_key.contains_in(&format!("prompt synthetic-key-{winning_marker}")));
        assert!(!planner_key.contains_in("synthetic-nonmatching-key"));
        let replacement = client
            .post(&url)
            .bearer_auth("test-token")
            .json(&json!({"apiKey":"synthetic-replacement"}))
            .send()
            .await
            .unwrap();
        assert_eq!(replacement.status(), axum::http::StatusCode::CONFLICT);
        assert!(
            !replacement
                .text()
                .await
                .unwrap()
                .contains("synthetic-replacement")
        );
        let result = call_modelm8_tool(&config, "list_repositories", json!({"query":"key-check"}))
            .await
            .unwrap();
        assert_eq!(result.text, winning_marker);
        assert!(
            call_modelm8_tool(&config, "list_repositories", json!({"query":"exit"}))
                .await
                .is_err()
        );
        wait_for_state(&manager, "restarting", Duration::from_secs(2)).await;
        wait_for_state(&manager, "running", Duration::from_secs(5)).await;
        assert!(
            manager
                .web_key()
                .unwrap()
                .contains_in(&format!("synthetic-key-{winning_marker}"))
        );
        let result = call_modelm8_tool(&config, "list_repositories", json!({"query":"key-check"}))
            .await
            .unwrap();
        assert_eq!(result.text, winning_marker);
        assert_eq!(std::fs::read(dir.join("starts")).unwrap().len(), 2);
        let health: Value = client
            .get(format!("http://{address}/health"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(!health.to_string().contains("synthetic-key"));
        manager.close().await.unwrap();
        assert!(manager.web_key().is_none());
        assert!(manager.state.read().unwrap().web_key.is_none());
        server.abort();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn web_key_start_failure_and_stop_never_allow_a_second_key() {
        for stop_during_start in [false, true] {
            let command = mock_command();
            let dir = command.parent().unwrap();
            std::fs::write(
                dir.join(if stop_during_start {
                    "hang-start"
                } else {
                    "fail-start"
                }),
                "",
            )
            .unwrap();
            let manager = Arc::new(StdioManager::pending_web_key());
            manager
                .start_with_web_key(&command, 5000, "synthetic-key-one".into())
                .await
                .unwrap();
            if stop_during_start {
                let pidfile = dir.join("pid");
                tokio::time::timeout(Duration::from_secs(3), async {
                    while !pidfile.exists() {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                })
                .await
                .unwrap();
                let pid = std::fs::read_to_string(pidfile).unwrap();
                manager.begin_stop();
                wait_for_state(&manager, "stopped", Duration::from_secs(3)).await;
                crate::test_support::assert_gone(&pid);
            } else {
                wait_for_state(&manager, "failed", Duration::from_secs(3)).await;
            }
            assert!(manager.web_key_gated());
            assert!(
                manager
                    .start_with_web_key(&command, 5000, "synthetic-key-two".into())
                    .await
                    .is_err()
            );
            assert!(manager.tools().is_err());
            let _ = manager.close().await;
            assert_eq!(std::fs::read(dir.join("starts")).unwrap().len(), 1);
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[tokio::test]
    async fn web_key_cannot_replace_an_already_active_process() {
        let command = mock_command();
        let dir = command.parent().unwrap();
        let manager = Arc::new(StdioManager::start(&command, 5000).await.unwrap());
        let mut config = stdio_config(&command, manager.clone());
        config.agent_token = "test-token".into();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server_config = config.clone();
        let server = tokio::spawn(async move {
            axum::serve(listener, crate::router(server_config))
                .await
                .unwrap()
        });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let response = client
            .post(format!("http://{address}/v1/modelm8/api-key"))
            .bearer_auth("test-token")
            .json(&json!({"apiKey":"synthetic-key-one"}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::CONFLICT);
        assert!(!response.text().await.unwrap().contains("synthetic-key-one"));
        assert_eq!(std::fs::read(dir.join("starts")).unwrap().len(), 1);
        assert!(manager.connected());
        assert!(
            call_modelm8_tool(&config, "list_repositories", json!({}))
                .await
                .is_ok()
        );
        manager.close().await.unwrap();
        server.abort();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn web_key_is_redacted_from_process_spec_debug() {
        let mut spec = modelm8_process_spec(Path::new("/synthetic/launcher"));
        spec.web_key = Some(Arc::new(WebKey("synthetic-web-key".into())));
        assert!(!format!("{spec:?}").contains("synthetic-web-key"));
    }

    #[tokio::test]
    async fn shutdown_cancels_a_hung_restart_and_reaps_child() {
        let command = mock_command();
        let dir = command.parent().unwrap();
        let manager = Arc::new(StdioManager::start(&command, 5000).await.unwrap());
        let config = stdio_config(&command, manager.clone());
        std::fs::write(dir.join("hang-start"), "").unwrap();
        assert!(
            call_modelm8_tool(&config, "list_repositories", json!({"query":"exit"}))
                .await
                .is_err()
        );
        let pidfile = dir.join("pid");
        tokio::time::timeout(Duration::from_secs(4), async {
            while !pidfile.exists() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        let pid = std::fs::read_to_string(pidfile).unwrap();
        tokio::time::timeout(Duration::from_secs(2), manager.close())
            .await
            .unwrap()
            .unwrap();
        crate::test_support::assert_gone(&pid);
        assert_eq!(manager.status().state, "stopped");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn stdio_process_reuses_connection_enforces_policy_and_cleans_up() {
        let command = mock_command();
        let manager = std::sync::Arc::new(StdioManager::start(&command, 5000).await.unwrap());
        assert!(manager.connected());
        let tools = manager.tools().unwrap();
        let schemas = tools.as_array().unwrap();
        assert_eq!(schemas.len(), 2);
        assert_eq!(schemas[0]["function"]["description"], "discovered schema 1");
        assert_eq!(
            schemas[0]["function"]["parameters"]["properties"]["query"]["type"],
            "string"
        );
        let config = Config {
            logins: Default::default(),
            port: 0,
            agent_token: "do-not-inherit".into(),
            cors_origin: None,
            modelm8_url: String::new(),
            modelm8_command: Some(command.clone()),
            modelm8_process: Some(manager.clone()),
            mcp_timeout_ms: 5000,
            ollama_base_url: String::new(),
            ollama_model: String::new(),
            ollama_timeout_ms: 0,
            use_llm: false,
            max_tool_rounds: 0,
            source_grounded: false,
            copilot: None,
        };
        let first = call_modelm8_tool(&config, "list_repositories", json!({}))
            .await
            .unwrap();
        let second = call_modelm8_tool(&config, "list_repositories", json!({}))
            .await
            .unwrap();
        assert_eq!(first.text, second.text);
        assert!(first.text.contains("agent_token:unset"));
        assert!(
            call_modelm8_tool(&config, "delete_model", json!({}))
                .await
                .is_err()
        );
        manager.close().await.unwrap();
        assert!(!manager.connected());
        assert!(
            call_modelm8_tool(&config, "list_repositories", json!({}))
                .await
                .is_err()
        );
        std::fs::remove_dir_all(command.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    async fn stdio_timeout_and_unexpected_exit_are_reported() {
        let command = mock_command();
        let manager = std::sync::Arc::new(StdioManager::start(&command, 5000).await.unwrap());
        let mut config = Config {
            logins: Default::default(),
            port: 0,
            agent_token: String::new(),
            cors_origin: None,
            modelm8_url: String::new(),
            modelm8_command: Some(command.clone()),
            modelm8_process: Some(manager.clone()),
            mcp_timeout_ms: 50,
            ollama_base_url: String::new(),
            ollama_model: String::new(),
            ollama_timeout_ms: 0,
            use_llm: false,
            max_tool_rounds: 0,
            source_grounded: false,
            copilot: None,
        };
        assert!(matches!(
            call_modelm8_tool(&config, "list_repositories", json!({"query":"delay"})).await,
            Err(McpError::Timeout(50))
        ));
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert_eq!(
            std::fs::read(command.parent().unwrap().join("calls"))
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            std::fs::read(command.parent().unwrap().join("starts"))
                .unwrap()
                .len(),
            1
        );
        assert!(manager.connected());
        config.mcp_timeout_ms = 5000;
        assert!(
            call_modelm8_tool(&config, "list_repositories", json!({"query":"exit"}))
                .await
                .is_err()
        );
        assert!(
            call_modelm8_tool(&config, "list_repositories", json!({}))
                .await
                .is_err()
        );
        manager.close().await.unwrap();
        std::fs::remove_dir_all(command.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    async fn startup_timeout_terminates_the_child() {
        let command = mock_command();
        std::fs::write(command.parent().unwrap().join("hang-start"), "").unwrap();
        let child_command = command.clone();
        let startup = tokio::spawn(async move { StdioManager::start(&child_command, 2000).await });
        let pidfile = command.parent().unwrap().join("pid");
        tokio::time::timeout(Duration::from_millis(1500), async {
            while !pidfile.exists() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        let pid = std::fs::read_to_string(pidfile).unwrap();
        assert!(matches!(
            startup.await.unwrap(),
            Err(McpError::Timeout(2000))
        ));
        crate::test_support::assert_gone(&pid);
        std::fs::remove_dir_all(command.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    #[ignore = "requires JAINE_TEST_MODELM8_COMMAND pointing to an unpacked modelM8 package"]
    async fn packaged_web_key_start_with_local_backend() {
        const CHILD: &str = "JAINE_WEB_KEY_PACKAGED_TEST_CHILD";
        const KEY: &str = "synthetic-local-key";
        if std::env::var_os(CHILD).is_none() {
            use std::sync::atomic::{AtomicUsize, Ordering};
            let requests = Arc::new(AtomicUsize::new(0));
            let seen = requests.clone();
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let router = axum::Router::new().route(
                "/api/v1/repositories",
                axum::routing::get(move |headers: axum::http::HeaderMap| {
                    let seen = seen.clone();
                    async move {
                        if headers.get("x-api-key").and_then(|v| v.to_str().ok()) != Some(KEY) {
                            return (axum::http::StatusCode::FORBIDDEN, axum::Json(json!([])));
                        }
                        seen.fetch_add(1, Ordering::SeqCst);
                        (
                            axum::http::StatusCode::OK,
                            axum::Json(json!([{"uuid":"test-repo", "name":"Test Repo"}])),
                        )
                    }
                }),
            );
            let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            let output = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "mcp::tests::packaged_web_key_start_with_local_backend",
                    "--ignored",
                ])
                .env_clear()
                .env(CHILD, "1")
                .env(
                    "JAINE_TEST_MODELM8_COMMAND",
                    std::env::var_os("JAINE_TEST_MODELM8_COMMAND").unwrap(),
                )
                .env("TWO_C8_BASE_URL", format!("http://{address}"))
                .env("TWO_C8_API_KEY", "synthetic-obsolete-key")
                .output()
                .await
                .unwrap();
            server.abort();
            assert!(output.status.success(), "packaged web-key child failed");
            assert!(!String::from_utf8_lossy(&output.stdout).contains(KEY));
            assert!(!String::from_utf8_lossy(&output.stderr).contains(KEY));
            assert_eq!(requests.load(Ordering::SeqCst), 2);
            return;
        }
        let command =
            std::path::PathBuf::from(std::env::var_os("JAINE_TEST_MODELM8_COMMAND").unwrap());
        let manager = Arc::new(StdioManager::pending_web_key());
        let mut config = stdio_config(&command, manager.clone());
        config.agent_token = "test-token".into();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server_config = config.clone();
        let server = tokio::spawn(async move {
            axum::serve(listener, crate::router(server_config))
                .await
                .unwrap()
        });
        let response = reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .post(format!("http://{address}/v1/modelm8/api-key"))
            .bearer_auth("test-token")
            .json(&json!({"apiKey":KEY}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::ACCEPTED);
        assert!(!response.text().await.unwrap().contains(KEY));
        wait_for_state(&manager, "running", Duration::from_secs(10)).await;
        for iteration in 0..2 {
            let result = call_modelm8_tool(
                &config,
                "list_repositories",
                json!({"maxResults":"50", "projection":"SIMPLE"}),
            )
            .await
            .unwrap();
            assert!(!result.text.contains(KEY));
            if iteration == 0 {
                let pid = manager.state.read().unwrap().child_id.unwrap();
                assert!(crate::platform::process::kill_process(pid));
                wait_for_state(&manager, "restarting", Duration::from_secs(3)).await;
                wait_for_state(&manager, "running", Duration::from_secs(10)).await;
            }
        }
        manager.close().await.unwrap();
        server.abort();
    }

    #[tokio::test]
    #[ignore = "requires JAINE_TEST_MODELM8_COMMAND pointing to an unpacked modelM8 package"]
    async fn packaged_modelm8_stdio_with_mock_backend() {
        const CHILD: &str = "JAINE_PACKAGED_MCP_TEST_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let router = axum::Router::new().route(
                "/api/v1/repositories",
                axum::routing::get(|| async {
                    axum::Json(json!([{"uuid":"test-repo", "name":"Test Repo"}]))
                }),
            );
            let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            let output = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "mcp::tests::packaged_modelm8_stdio_with_mock_backend",
                    "--ignored",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .env("TWO_C8_BASE_URL", format!("http://{address}"))
                .env("TWO_C8_API_KEY", "synthetic-test-key")
                .output()
                .await
                .unwrap();
            server.abort();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let command =
            std::env::var_os("JAINE_TEST_MODELM8_COMMAND").expect("Set JAINE_TEST_MODELM8_COMMAND");
        let manager = std::sync::Arc::new(
            StdioManager::start(Path::new(&command), 10_000)
                .await
                .unwrap(),
        );
        assert!(
            manager
                .tools()
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["function"]["name"] == "list_repositories")
        );
        assert!(
            !manager
                .tools()
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["function"]["name"] == "delete_model")
        );
        let config = Config {
            logins: Default::default(),
            port: 0,
            agent_token: "integration-token".into(),
            cors_origin: None,
            modelm8_url: String::new(),
            modelm8_command: Some(command.into()),
            modelm8_process: Some(manager.clone()),
            mcp_timeout_ms: 10_000,
            ollama_base_url: String::new(),
            ollama_model: String::new(),
            ollama_timeout_ms: 0,
            use_llm: false,
            max_tool_rounds: 0,
            source_grounded: false,
            copilot: None,
        };
        for _ in 0..2 {
            let result = call_modelm8_tool(
                &config,
                "list_repositories",
                json!({
                    "maxResults": "50", "projection": "SIMPLE"
                }),
            )
            .await
            .unwrap();
            assert!(
                result.text.contains("Test Repo")
                    || result
                        .structured
                        .is_some_and(|v| v.to_string().contains("Test Repo"))
            );
        }
        let web_manager = Arc::new(StdioManager::pending_web_key());
        web_manager
            .start_with_web_settings(
                config.modelm8_command.as_ref().unwrap(),
                10_000,
                "synthetic-web-key".into(),
                Some((std::env::var("TWO_C8_BASE_URL").unwrap(), true)),
            )
            .await
            .unwrap();
        wait_for_state(&web_manager, "running", Duration::from_secs(10)).await;
        let all_tools = web_manager.all_tools().unwrap();
        for expected in ["create_process_model", "delete_model"] {
            assert!(
                all_tools
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|tool| { tool["function"]["name"] == expected })
            );
        }
        if std::env::var_os("JAINE_TEST_IMS_TOOLS").is_some() {
            for expected in [
                "run_ims_document_smoke",
                "link_documents_to_exclusive_model_symbol",
                "check_titles",
            ] {
                assert!(
                    all_tools
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|tool| tool["function"]["name"] == expected),
                    "packaged modelM8 lacks {expected}"
                );
            }
            let run_manager = start_run_process(
                &web_manager,
                config.modelm8_command.as_ref().unwrap(),
                10_000,
            )
            .await
            .unwrap();
            let run_tools = run_manager.all_tools().unwrap();
            assert!(
                run_tools
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|tool| tool["function"]["name"] == "run_ims_document_smoke")
            );
            assert!(
                !run_tools
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|tool| tool["function"]["name"] == "delete_model")
            );
            let method = run_manager
                .call_discovered_tool(
                    "get_methodology",
                    json!({"topic":"ims-pilot"}).as_object().unwrap().clone(),
                )
                .await
                .unwrap();
            assert_ne!(method.is_error, Some(true));
            assert!(
                method
                    .content
                    .iter()
                    .filter_map(|item| item.as_text())
                    .any(|part| part.text.contains("run_ims_document_smoke"))
            );
            run_manager.close().await.unwrap();
        }
        web_manager.close().await.unwrap();
        {
            let pid = manager.state.read().unwrap().child_id.unwrap();
            assert!(crate::platform::process::kill_process(pid));
            wait_for_state(&manager, "restarting", Duration::from_secs(5)).await;
            wait_for_state(&manager, "running", Duration::from_secs(10)).await;
            assert_ne!(manager.state.read().unwrap().child_id, Some(pid));
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server =
            tokio::spawn(
                async move { axum::serve(listener, crate::router(config)).await.unwrap() },
            );
        let response = reqwest::Client::new()
            .post(format!("http://{addr}/v1/chat"))
            .bearer_auth("integration-token")
            .json(&json!({"message":"lista repon", "context":{"repositoryId":"12345678-1234-1234-1234-123456789abc"}}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        let body: Value = response.json().await.unwrap();
        assert!(body["reply"].as_str().unwrap().contains("Test Repo"));
        assert_eq!(body["toolsUsed"], json!(["list_repositories"]));
        server.abort();
        manager.close().await.unwrap();
    }

    #[test]
    fn web_settings_keep_the_operator_lock_and_deny_settings() {
        let mut process = Command::new("modelm8");
        for name in [
            "TWO_C8_WRITE_REQUIRE_LOCK",
            "TWO_C8_WRITE_DENY_REPOSITORY_IDS",
            "TWO_C8_WRITE_DENY_REPOSITORY_NAMES",
        ] {
            process.env(name, "operator-choice");
        }
        apply_web_settings(&mut process, "https://example.test/mt-backend", false);
        let env: std::collections::HashMap<_, _> = process
            .as_std()
            .get_envs()
            .filter_map(|(name, value)| Some((name.to_str()?, value?.to_str()?)))
            .collect();
        assert_eq!(env["TWO_C8_WRITE_REQUIRE_LOCK"], "operator-choice");
        assert_eq!(env["TWO_C8_WRITE_DENY_REPOSITORY_IDS"], "operator-choice");
        assert_eq!(env["TWO_C8_WRITE_DENY_REPOSITORY_NAMES"], "operator-choice");
        assert_eq!(env["TWO_C8_ALLOW_WRITES"], "false");
        assert_eq!(env["TWO_C8_ALLOW_DELETES"], "false");
        assert!(!env.contains_key("TWO_C8_WRITE_MODE"));
    }

    #[test]
    fn text_from_content_extracts_text_parts() {
        let content = json!([
            {"type": "text", "text": "hello"},
            {"type": "text", "text": "world"},
            {"type": "image", "data": "..."},
        ]);
        assert_eq!(text_from_content(&content).unwrap(), "hello\nworld");
    }

    #[test]
    fn text_from_content_falls_back_to_json_for_non_text_and_empty_text() {
        for content in [
            json!({"foo": "bar"}),
            json!([{"type": "text", "text": " "}]),
        ] {
            assert_eq!(
                text_from_content(&content).unwrap(),
                serde_json::to_string_pretty(&content).unwrap()
            );
        }
    }

    #[tokio::test]
    #[ignore = "requires a running read-only modelM8 and MODELM8_SMOKE_URL"]
    async fn live_modelm8_process_tools() {
        let config = Config {
            logins: Default::default(),
            port: 0,
            agent_token: String::new(),
            cors_origin: None,
            modelm8_url: std::env::var("MODELM8_SMOKE_URL").expect("Set MODELM8_SMOKE_URL"),
            modelm8_command: None,
            modelm8_process: None,
            mcp_timeout_ms: 60_000,
            ollama_base_url: String::new(),
            ollama_model: String::new(),
            ollama_timeout_ms: 0,
            use_llm: false,
            max_tool_rounds: 0,
            source_grounded: false,
            copilot: None,
        };
        fn payload(result: McpTextResult) -> Value {
            result.structured.unwrap_or_else(|| {
                serde_json::from_str(&result.text).expect("Expected JSON tool result")
            })
        }
        let repositories = payload(
            call_modelm8_tool(
                &config,
                "list_repositories",
                json!({
                    "maxResults": "50", "projection": "SIMPLE"
                }),
            )
            .await
            .expect("list_repositories failed"),
        );
        let repos = repositories
            .as_array()
            .or_else(|| repositories["data"].as_array())
            .expect("Expected repository list");
        let mut selected = None;
        for repo in repos {
            let Some(repo_id) = repo["uuid"].as_str().or_else(|| repo["id"].as_str()) else {
                continue;
            };
            let models = payload(
                call_modelm8_tool(
                    &config,
                    "find_models",
                    json!({
                        "repositoryId": repo_id, "maxResults": "50"
                    }),
                )
                .await
                .expect("find_models failed"),
            );
            if let Some(model_id) = models["models"]
                .as_array()
                .and_then(|rows| rows.iter().find_map(|row| row["uuid"].as_str()))
            {
                selected = Some((repo_id.to_string(), model_id.to_string()));
                break;
            }
        }
        let (repository_id, model_id) =
            selected.expect("No process models available for smoke test");
        let args = json!({"repositoryId": repository_id, "modelId": model_id});
        let description = payload(
            call_modelm8_tool(&config, "describe_process", args.clone())
                .await
                .expect("describe_process failed"),
        );
        assert!(
            description.is_object(),
            "Expected process description object"
        );
        assert_eq!(description["overview"]["uuid"], model_id);
        assert!(
            description["summaryText"]
                .as_str()
                .is_some_and(|s| !s.is_empty())
        );
        assert!(
            description["overview"]["modelType"]
                .as_str()
                .is_some_and(|s| {
                    let model_type = s.to_lowercase();
                    ["process", "swimlane", "simbane"]
                        .iter()
                        .any(|kind| model_type.contains(kind))
                })
        );
        let review = payload(
            call_modelm8_tool(&config, "review_process_model", args)
                .await
                .expect("review_process_model failed"),
        );
        assert!(review["findings"].is_array(), "Expected review findings");
    }
}
