//! Metadata by default when enabled. Content requires a separate, time-limited opt-in.
use serde_json::{Map, Value, json};
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

const FILE: &str = "debug.log";
const MAX_BYTES: u64 = 100 * 1024 * 1024;
/// Long enough for a whole system prompt or tool result; the point is to see the data.
const MAX_STRING: usize = 200_000;

static ACTIVE: OnceLock<LogState> = OnceLock::new();

struct LogState {
    path: Option<PathBuf>,
    enabled: bool,
    full_until: Option<std::time::Instant>,
    secrets: Mutex<Vec<String>>,
    write: Mutex<()>,
}

pub(crate) fn enabled() -> bool {
    ACTIVE.get().is_some_and(|active| active.enabled)
}

pub(crate) fn full() -> bool {
    ACTIVE.get().is_some_and(|active| {
        active
            .full_until
            .is_some_and(|until| std::time::Instant::now() < until)
    })
}

/// Sets up logging. A second call is ignored.
pub(crate) fn start(data: Option<&Path>) -> bool {
    let enabled =
        std::env::var("JAINE_DEBUG_LOG").is_ok_and(|value| matches!(value.as_str(), "1" | "true"));
    let _ = ACTIVE.set(LogState {
        path: data.map(|dir| dir.join(FILE)),
        enabled,
        full_until: std::env::var("JAINE_DEBUG_LOG_FULL")
            .is_ok_and(|value| matches!(value.as_str(), "1" | "true"))
            .then(|| std::time::Instant::now() + std::time::Duration::from_secs(900)),
        secrets: Mutex::new(Vec::new()),
        write: Mutex::new(()),
    });
    if enabled {
        log("agent.start", json!({"version": env!("CARGO_PKG_VERSION")}));
    }
    enabled
}

/// A value that must never be written, such as the agent token.
pub(crate) fn hide(secret: &str) {
    if !secret.is_empty()
        && let Some(active) = ACTIVE.get()
        && let Ok(mut secrets) = active.secrets.lock()
        && !secrets.iter().any(|known| known == secret)
    {
        secrets.push(secret.to_owned());
    }
}

pub(crate) fn path() -> Option<PathBuf> {
    ACTIVE.get().and_then(|active| active.path.clone())
}

fn secret_key(key: &str) -> bool {
    let lower = key.to_lowercase();
    [
        "apikey",
        "api_key",
        "api-key",
        "authorization",
        "token",
        "password",
        "secret",
        "credential",
    ]
    .iter()
    .any(|word| lower.contains(word))
}

fn clean(value: &Value, secrets: &[String]) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, inner)| {
                    let inner = if secret_key(key) && !inner.is_number() && !inner.is_boolean() {
                        json!("***")
                    } else {
                        clean(inner, secrets)
                    };
                    let key = if secrets.iter().any(|secret| key.contains(secret))
                        || key.to_ascii_lowercase().contains("bearer ")
                    {
                        "***".to_owned()
                    } else {
                        key.clone()
                    };
                    (key, inner)
                })
                .collect::<Map<_, _>>(),
        ),
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| clean(item, secrets)).collect())
        }
        Value::String(text) => {
            let mut text = text.clone();
            for secret in secrets {
                text = text.replace(secret.as_str(), "***");
            }
            let lower = text.to_ascii_lowercase();
            let mut output = String::new();
            let mut cursor = 0;
            while let Some(offset) = lower[cursor..].find("bearer ") {
                let at = cursor + offset;
                output.push_str(&text[cursor..at]);
                output.push_str("Bearer ***");
                let rest = text[at + 7..].trim_start();
                cursor =
                    text.len() - rest.len() + rest.find(char::is_whitespace).unwrap_or(rest.len());
            }
            output.push_str(&text[cursor..]);
            let text = output;
            Value::String(if text.chars().count() > MAX_STRING {
                let kept: String = text.chars().take(MAX_STRING).collect();
                format!("{kept}…[+{} tecken]", text.chars().count() - MAX_STRING)
            } else {
                text
            })
        }
        other => other.clone(),
    }
}

fn fields_for_log(fields: &Value, secrets: &[String], content: bool) -> Value {
    if content {
        return clean(fields, secrets);
    }
    let mut meta = Map::new();
    for key in ["ms", "bytes", "status", "durationMs", "count", "elapsedMs"] {
        if let Some(n) = fields[key].as_u64() {
            meta.insert(key.into(), json!(n));
        }
    }
    for key in ["requestId", "runId", "toolCallId"] {
        if let Some(value) = fields[key].as_str() {
            use sha2::Digest;
            let hash = sha2::Sha256::digest(value.as_bytes());
            meta.insert(
                key.into(),
                json!(format!(
                    "{:016x}",
                    u64::from_be_bytes(hash[..8].try_into().unwrap())
                )),
            );
        }
    }
    Value::Object(meta)
}

#[test]
fn metadata_never_includes_free_text() {
    let v = json!({"body":"document Bearer one and bearer two", "ms":42});
    assert_eq!(fields_for_log(&v, &[], false), json!({"ms":42}));
    assert_eq!(
        fields_for_log(&v, &[], true)["body"],
        "document Bearer *** and Bearer ***"
    );
}

/// Writes one line. Does nothing when logging is off. Never fails the caller.
pub(crate) fn log(kind: &str, fields: Value) {
    let Some(active) = ACTIVE.get().filter(|active| active.enabled) else {
        return;
    };
    let Some(path) = &active.path else { return };
    let content = full();
    let mut entry = Map::new();
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    entry.insert("time".into(), json!(timestamp(millis)));
    entry.insert("source".into(), json!("agent"));
    entry.insert("kind".into(), json!(kind));
    let cleaned = if content && let Ok(secrets) = active.secrets.lock() {
        fields_for_log(&fields, &secrets, true)
    } else {
        fields_for_log(&fields, &[], false)
    };
    if let Value::Object(map) = cleaned {
        entry.extend(map);
    }
    let mut line = Value::Object(entry).to_string();
    line.push('\n');
    let _guard = active.write.lock();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::metadata(path).is_ok_and(|meta| meta.len() > MAX_BYTES) {
        let _ = std::fs::rename(path, path.with_extension("log.1"));
    }
    let open = || crate::platform::private_fs::open_private_append(path);
    // A file that others can reach is moved aside rather than written to.
    let file = open().or_else(|_| {
        let _ = std::fs::rename(path, path.with_extension("log.1"));
        open()
    });
    if let Ok(mut file) = file {
        let _ = file.write_all(line.as_bytes());
    }
}

/// UTC time as `YYYY-MM-DDTHH:MM:SS.mmmZ`.
fn timestamp(millis: u128) -> String {
    let secs = (millis / 1000) as i64;
    let (days, rest) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil-from-days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60,
        millis % 1000
    )
}

/// The last `max_bytes` of the log, from a whole line.
pub(crate) fn tail(max_bytes: u64) -> String {
    let Some(path) = path() else {
        return String::new();
    };
    let Ok(mut file) = std::fs::File::open(&path) else {
        return String::new();
    };
    use std::io::{Read, Seek, SeekFrom};
    let length = file.metadata().map(|m| m.len()).unwrap_or(0);
    let start = length.saturating_sub(max_bytes);
    let _ = file.seek(SeekFrom::Start(start));
    let mut bytes = Vec::new();
    let _ = file.read_to_end(&mut bytes);
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if start > 0 {
        text.split_once('\n')
            .map(|(_, rest)| rest.to_owned())
            .unwrap_or_default()
    } else {
        text
    }
}

/// Empties the log and removes the rotated one.
pub(crate) fn clear() -> bool {
    let Some(active) = ACTIVE.get() else {
        return false;
    };
    let _guard = active.write.lock();
    active.path.as_deref().is_some_and(clear_files)
}

fn clear_files(path: &Path) -> bool {
    let rotated = std::fs::remove_file(path.with_extension("log.1"));
    std::fs::write(path, b"").is_ok()
        && rotated.map_or_else(
            |error| error.kind() == std::io::ErrorKind::NotFound,
            |()| true,
        )
}

use axum::{
    extract::{Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Json, Response},
};
use std::sync::Arc;

/// Logs every request to the agent: method, path, status and time. Bodies are not logged here;
/// what leaves the agent (modelM8, Ollama) is logged where it is sent.
pub(crate) async fn requests(request: Request, next: Next) -> Response {
    if !enabled() {
        return next.run(request).await;
    }
    let method = request.method().to_string();
    let path = request.uri().path().to_owned();
    let length = request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok().map(str::to_owned));
    let started = std::time::Instant::now();
    let response = next.run(request).await;
    let ms = started.elapsed().as_millis() as u64;
    if !path.starts_with("/v1/debug-log")
        && (full() || !routine_poll(&method, &path, response.status(), ms))
    {
        log(
            "agent.request",
            json!({"method": method, "path": path, "bodyBytes": length,
                "status": response.status().as_u16(), "ms": ms}),
        );
    }
    response
}

fn routine_poll(method: &str, path: &str, status: StatusCode, ms: u64) -> bool {
    if method != "GET" || status != StatusCode::OK || ms >= 250 {
        return false;
    }
    let Some(rest) = path.strip_prefix("/v1/ims/runs/") else {
        return false;
    };
    let (run, suffix) = rest.split_once('/').unwrap_or((rest, ""));
    !run.is_empty() && matches!(suffix, "" | "events")
}

/// `GET /v1/debug-log?bytes=N`: whether logging is on, where the file is and its end.
pub(crate) async fn get_log(
    State(state): State<Arc<crate::AppState>>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Response {
    if !crate::auth_ok(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
        &state.config.agent_token,
    ) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error": "Unauthorized"})),
        )
            .into_response();
    }
    let bytes = query
        .get("bytes")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(200_000)
        .clamp(1_000, 2_000_000);
    let text = tail(bytes);
    (
        StatusCode::OK,
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({
            "enabled": enabled(),
            "path": path().map(|p| p.display().to_string()),
            "text": text,
        })),
    )
        .into_response()
}

pub(crate) async fn delete_log(
    State(state): State<Arc<crate::AppState>>,
    headers: HeaderMap,
) -> Response {
    if !crate::auth_ok(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
        &state.config.agent_token,
    ) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error": "Unauthorized"})),
        )
            .into_response();
    }
    let cleared = clear();
    (StatusCode::OK, Json(json!({"cleared": cleared}))).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_and_long_values_are_cleaned() {
        let value = json!({
            "apiKey": "abc", "args": {"authorization": "Bearer xyz", "text": "token=hemligt-123456 här", "n": 1},
            "long": "å".repeat(MAX_STRING + 5), "header": "Authorization: Bearer abc.def ok",
        });
        let cleaned = clean(&value, &["hemligt-123456".to_owned()]);
        assert_eq!(cleaned["apiKey"], "***");
        assert_eq!(cleaned["args"]["authorization"], "***");
        assert_eq!(cleaned["args"]["text"], "token=*** här");
        assert_eq!(cleaned["args"]["n"], 1);
        assert!(cleaned["long"].as_str().unwrap().ends_with("[+5 tecken]"));
        assert_eq!(cleaned["header"], "Authorization: Bearer *** ok");
    }

    #[test]
    fn clearing_removes_the_rotated_log_too() {
        let dir = std::env::temp_dir().join(format!("jaine-log-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE);
        std::fs::write(&path, "rad").unwrap();
        std::fs::write(path.with_extension("log.1"), "äldre").unwrap();
        assert!(clear_files(&path));
        assert_eq!(std::fs::read(&path).unwrap(), b"");
        assert!(!path.with_extension("log.1").exists());
        assert!(clear_files(&path), "nothing rotated is fine");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn timestamps_are_utc() {
        assert_eq!(timestamp(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(timestamp(1_700_000_000_123), "2023-11-14T22:13:20.123Z");
    }
}

#[cfg(test)]
mod polling_tests {
    use super::*;

    #[test]
    fn only_fast_successful_ims_status_and_event_requests_are_routine() {
        let status = "/v1/ims/runs/run-1";
        let events = "/v1/ims/runs/run-1/events";
        assert!(routine_poll("GET", status, StatusCode::OK, 249));
        assert!(routine_poll("GET", events, StatusCode::OK, 5));
        assert!(!routine_poll("GET", events, StatusCode::OK, 250));
        assert!(!routine_poll("GET", events, StatusCode::UNAUTHORIZED, 5));
        assert!(!routine_poll("GET", "/v1/ims/runs", StatusCode::OK, 5));
        assert!(!routine_poll(
            "GET",
            "/v1/ims/runs/run-1/artifacts/a",
            StatusCode::OK,
            5
        ));
        assert!(!routine_poll("POST", status, StatusCode::OK, 5));
    }
}
