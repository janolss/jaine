use std::{path::Path, process::Stdio, sync::Arc, time::Duration};

use rmcp::{
    ServiceExt,
    model::{
        ClientCapabilities, ClientConfig, ErrorCode, Implementation, ProtocolVersion,
        ReadResourceRequestParams, ResourceContents,
    },
    service::{Peer, QuitReason, ServiceError},
    transport::{
        StreamableHttpClientTransport, async_rw::AsyncRwTransport,
        common::client_side_sse::SseRetryPolicy,
        streamable_http_client::StreamableHttpClientTransportConfig,
    },
};
use serde::Deserialize;
use tokio::process::Command;

use crate::{
    config::Config,
    platform::{
        layout::modelm8_launch,
        process::{EnvProfile, ProcessTree, apply_base_env},
    },
};

const URI: &str = "modelm8://diagnostics/capabilities";
const MAX_DECLARATION_BYTES: usize = 16 * 1024;
const MAX_MCP_MESSAGE_BYTES: usize = 64 * 1024;
const MAX_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug)]
struct NoSseRetry;

impl SseRetryPolicy for NoSseRetry {
    fn retry(&self, _current_times: usize) -> Option<Duration> {
        None
    }
}

#[derive(Debug)]
pub enum Error {
    Timeout,
    Start,
    Initialize,
    Unsupported,
    Read,
    Invalid,
    Cleanup,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Declaration {
    schema_version: u32,
    server: Server,
    diagnostics: Diagnostics,
    backend_redirects: Redirects,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Server {
    name: String,
    version: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Diagnostics {
    offline_doctor: OfflineDoctor,
    backend_check: BackendCheck,
    mcp_backend_check: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OfflineDoctor {
    interface: String,
    default: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BackendCheck {
    interface: String,
    opt_in: bool,
    method: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Redirects {
    scope: Vec<String>,
    fetch_mode: String,
    response: String,
}

fn valid_version(version: &str) -> bool {
    version.len() <= 64
        && version.split('.').count() == 3
        && version.split('.').all(|part| {
            !part.is_empty()
                && (part.len() == 1 || !part.starts_with('0'))
                && part.bytes().all(|byte| byte.is_ascii_digit())
        })
}

fn validate(text: &str, name: &str, version: &str) -> Result<String, Error> {
    if text.len() > MAX_DECLARATION_BYTES || name != "modelM8" || !valid_version(version) {
        return Err(Error::Invalid);
    }
    let value: Declaration = serde_json::from_str(text).map_err(|_| Error::Invalid)?;
    let d = value.diagnostics;
    let r = value.backend_redirects;
    if value.schema_version != 1
        || value.server.name != name
        || value.server.version != version
        || d.offline_doctor.interface != "cli"
        || !d.offline_doctor.default
        || d.backend_check.interface != "cli"
        || !d.backend_check.opt_in
        || d.backend_check.method != "GET"
        || d.mcp_backend_check
        || r.scope != ["2c8-api-client", "cli-backend-check"]
        || r.fetch_mode != "manual"
        || r.response != "reject-3xx"
    {
        return Err(Error::Invalid);
    }
    Ok(version.to_owned())
}

fn client_info() -> ClientConfig {
    ClientConfig::new(
        ClientCapabilities::default(),
        Implementation::new("jaine-agent-doctor", env!("CARGO_PKG_VERSION")),
    )
    .with_protocol_version(ProtocolVersion::V_2025_11_25)
}

async fn read_declaration(peer: &Peer<rmcp::RoleClient>) -> Result<String, Error> {
    let info = peer.peer_info().ok_or(Error::Invalid)?;
    let implementation = info.server_info.as_ref().ok_or(Error::Invalid)?;
    if info.capabilities.resources.is_none() {
        return Err(Error::Unsupported);
    }
    let result = peer
        .read_resource(ReadResourceRequestParams::new(URI))
        .await
        .map_err(|error| match error {
            ServiceError::McpError(error)
                if error.code == ErrorCode::RESOURCE_NOT_FOUND
                    || error.code == ErrorCode::METHOD_NOT_FOUND =>
            {
                Error::Unsupported
            }
            _ => Error::Read,
        })?;
    let [
        ResourceContents::TextResourceContents {
            uri,
            mime_type,
            text,
            ..
        },
    ] = result.contents.as_slice()
    else {
        return Err(Error::Invalid);
    };
    if uri != URI || mime_type.as_deref() != Some("application/json") {
        return Err(Error::Invalid);
    }
    validate(text, &implementation.name, &implementation.version)
}

fn check_close(reason: QuitReason) -> Result<(), Error> {
    match reason {
        QuitReason::Cancelled | QuitReason::Closed => Ok(()),
        _ => Err(Error::Cleanup),
    }
}

async fn http(url: &str) -> Result<String, Error> {
    let http_client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(MAX_TIMEOUT + Duration::from_secs(1))
        .build()
        .map_err(|_| Error::Start)?;
    let mut transport_config = StreamableHttpClientTransportConfig::with_uri(url.to_owned())
        .max_json_response_size(MAX_MCP_MESSAGE_BYTES)
        .max_sse_event_size(MAX_MCP_MESSAGE_BYTES)
        .max_error_response_size(4 * 1024)
        .reinit_on_expired_session(false);
    transport_config.retry_config = Arc::new(NoSseRetry);
    let transport = StreamableHttpClientTransport::with_client(http_client, transport_config);
    let client = client_info()
        .serve(transport)
        .await
        .map_err(|_| Error::Initialize)?;
    let result = read_declaration(client.peer()).await;
    check_close(client.cancel().await.map_err(|_| Error::Cleanup)?)?;
    result
}

async fn stdio(command: &Path, timeout: Duration) -> Result<String, Error> {
    let launch = modelm8_launch(command, crate::mcp::bundled_root(command).as_deref())
        .map_err(|_| Error::Start)?;
    let mut process = Command::new(&launch.program);
    process.args(&launch.args);
    apply_base_env(&mut process, EnvProfile::Diagnostics);
    process.envs(launch.env.iter().map(|(name, value)| (name, value)));
    ProcessTree::prepare(&mut process);
    process
        .env("TWO_C8_BASE_URL", "http://127.0.0.1:1")
        .env("TWO_C8_API_KEY", "jaine-doctor-placeholder")
        .env("TWO_C8_ALLOW_WRITES", "false")
        .env("TWO_C8_ALLOW_DELETES", "false")
        .current_dir(&launch.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = process.spawn().map_err(|_| Error::Start)?;
    let mut tree = ProcessTree::attach(&child).unwrap_or_else(|_| ProcessTree::empty());
    let stdout = child.stdout.take().ok_or(Error::Start)?;
    let stdin = child.stdin.take().ok_or(Error::Start)?;
    let operation = async {
        let transport =
            AsyncRwTransport::new_client(stdout, stdin).with_max_line_length(MAX_MCP_MESSAGE_BYTES);
        let client = client_info()
            .serve(transport)
            .await
            .map_err(|_| Error::Initialize)?;
        let result = read_declaration(client.peer()).await;
        check_close(client.cancel().await.map_err(|_| Error::Cleanup)?)?;
        result
    };
    let result = tokio::time::timeout(timeout, operation)
        .await
        .map_err(|_| Error::Timeout)
        .and_then(|result| result);
    let _ = tree.terminate();
    if child.try_wait().map_err(|_| Error::Cleanup)?.is_none() {
        child.kill().await.map_err(|_| Error::Cleanup)?;
    }
    result
}

pub async fn check(config: &Config) -> Result<String, Error> {
    let timeout = Duration::from_millis(config.mcp_timeout_ms).min(MAX_TIMEOUT);
    if timeout.is_zero() {
        return Err(Error::Timeout);
    }
    match &config.modelm8_command {
        Some(command) => stdio(command, timeout).await,
        None => tokio::time::timeout(timeout, http(&config.modelm8_url))
            .await
            .map_err(|_| Error::Timeout)?,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn declaration() -> Value {
        json!({
            "schemaVersion": 1,
            "server": {"name": "modelM8", "version": "2.0.2"},
            "diagnostics": {
                "offlineDoctor": {"interface": "cli", "default": true},
                "backendCheck": {"interface": "cli", "optIn": true, "method": "GET"},
                "mcpBackendCheck": false
            },
            "backendRedirects": {
                "scope": ["2c8-api-client", "cli-backend-check"],
                "fetchMode": "manual",
                "response": "reject-3xx"
            }
        })
    }

    #[test]
    fn declaration_requires_exact_schema_policy_and_matching_server_info() {
        let valid = declaration();
        assert_eq!(
            validate(&valid.to_string(), "modelM8", "2.0.2").unwrap(),
            "2.0.2"
        );
        assert!(validate(&valid.to_string(), "other", "2.0.2").is_err());
        assert!(validate(&valid.to_string(), "modelM8", "2.0.3").is_err());
        for (path, replacement) in [
            ("/schemaVersion", json!(2)),
            ("/server/version", json!("1.0.0")),
            ("/diagnostics/mcpBackendCheck", json!(true)),
            ("/diagnostics/backendCheck/optIn", json!(false)),
            ("/diagnostics/backendCheck/method", json!("POST")),
            ("/backendRedirects/fetchMode", json!("follow")),
            ("/backendRedirects/response", json!("follow-3xx")),
            ("/backendRedirects/scope", json!(["cli-backend-check"])),
        ] {
            let mut bad = valid.clone();
            *bad.pointer_mut(path).unwrap() = replacement;
            assert!(validate(&bad.to_string(), "modelM8", "2.0.2").is_err());
        }
        let mut extra = valid.clone();
        extra["unexpected"] = json!(true);
        assert!(validate(&extra.to_string(), "modelM8", "2.0.2").is_err());
        assert!(validate(&"x".repeat(MAX_DECLARATION_BYTES + 1), "modelM8", "2.0.2").is_err());
        for version in [
            "",
            "2.0",
            "02.0.2",
            "2.0.2\nsecret",
            "2.0.2-beta",
            "1.2.3.4",
        ] {
            assert!(!valid_version(version));
        }
    }
}
