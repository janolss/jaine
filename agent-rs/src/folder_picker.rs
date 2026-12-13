use crate::{AppState, auth_ok};
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Json, Response},
};
use serde_json::json;
use std::sync::Arc;
use uuid::Uuid;

fn reply(status: StatusCode, value: serde_json::Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(value)).into_response()
}

// Native folder dialog. The agent runs on the user's own machine, and a browser page
// cannot learn the real path of a chosen folder, so the agent opens the dialog.
// ---------------------------------------------------------------------------

static PICKER_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const PICKER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10 * 60);
static SELECTED_FOLDERS: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<String, String>>,
> = std::sync::OnceLock::new();

pub(crate) fn take_selected_folder(token: &str) -> Result<String, String> {
    SELECTED_FOLDERS
        .get_or_init(Default::default)
        .lock()
        .map_err(|_| "Mappvalet är inte tillgängligt".to_owned())?
        .remove(token)
        .ok_or_else(|| "Välj källmappen igen".to_owned())
}

enum Picked {
    Folder(String),
    Cancelled,
    Unavailable(String),
}

#[cfg(target_os = "macos")]
fn picker_commands() -> Vec<(&'static str, Vec<&'static str>)> {
    vec![(
        "osascript",
        vec![
            "-e",
            "tell application \"System Events\" to activate",
            "-e",
            "POSIX path of (choose folder with prompt \"Välj mappen med ert ledningssystem\")",
        ],
    )]
}

#[cfg(target_os = "windows")]
fn picker_commands() -> Vec<(&'static str, Vec<&'static str>)> {
    vec![(
        "powershell",
        vec![
            "-NoProfile",
            "-STA",
            "-Command",
            "Add-Type -AssemblyName System.Windows.Forms; \
             [Console]::OutputEncoding = [Text.Encoding]::UTF8; \
             $d = New-Object System.Windows.Forms.FolderBrowserDialog; \
             $d.Description = 'Välj mappen med ert ledningssystem'; \
             if ($d.ShowDialog() -eq 'OK') { $d.SelectedPath }",
        ],
    )]
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn picker_commands() -> Vec<(&'static str, Vec<&'static str>)> {
    vec![
        (
            "zenity",
            vec![
                "--file-selection",
                "--directory",
                "--title=Välj mappen med ert ledningssystem",
            ],
        ),
        ("kdialog", vec!["--getexistingdirectory", "."]),
    ]
}

fn run_picker() -> Picked {
    let mut last = String::from("Ingen mappväljare hittades på den här datorn");
    for (program, args) in picker_commands() {
        let child = std::process::Command::new(program)
            .args(&args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn();
        let mut child = match child {
            Ok(child) => child,
            Err(error) => {
                last = format!("{program}: {error}");
                continue;
            }
        };
        let started = std::time::Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if started.elapsed() > PICKER_TIMEOUT => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Picked::Cancelled;
                }
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(200)),
                Err(error) => return Picked::Unavailable(error.to_string()),
            }
        }
        let Ok(output) = child.wait_with_output() else {
            return Picked::Unavailable("Mappväljaren avslutades oväntat".into());
        };
        let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if output.status.success() && !text.is_empty() {
            let path = if text.len() > 1 {
                text.trim_end_matches(['/', '\\']).to_owned()
            } else {
                text
            };
            return Picked::Folder(if path.is_empty() { "/".into() } else { path });
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        // osascript reports -128 when the user cancels; zenity/kdialog exit 1 silently.
        if stderr.contains("-128") || stderr.trim().is_empty() {
            return Picked::Cancelled;
        }
        last = stderr.trim().lines().next().unwrap_or("").to_owned();
    }
    Picked::Unavailable(last)
}

pub async fn pick_folder(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let authorized = auth_ok(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
        &state.config.agent_token,
    );
    if !authorized {
        return reply(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    use std::sync::atomic::Ordering;
    if PICKER_OPEN.swap(true, Ordering::SeqCst) {
        return reply(
            StatusCode::CONFLICT,
            json!({"error": "En mappväljare är redan öppen"}),
        );
    }
    let picked = tokio::task::spawn_blocking(run_picker).await;
    PICKER_OPEN.store(false, Ordering::SeqCst);
    match picked {
        Ok(Picked::Folder(path)) => {
            let token = Uuid::new_v4().to_string();
            let selected = SELECTED_FOLDERS.get_or_init(Default::default);
            match selected.lock() {
                Ok(mut folders) => {
                    if folders.len() >= 16 {
                        folders.clear();
                    }
                    folders.insert(token.clone(), path.clone());
                    reply(
                        StatusCode::OK,
                        json!({"path": path, "selectionToken": token}),
                    )
                }
                Err(_) => reply(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    json!({"error":"Mappvalet är inte tillgängligt"}),
                ),
            }
        }
        Ok(Picked::Cancelled) => reply(StatusCode::OK, json!({"path": null})),
        Ok(Picked::Unavailable(message)) => reply(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": format!("Mappväljaren kunde inte öppnas: {message}")}),
        ),
        Err(_) => reply(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"error": "Mappväljaren avbröts"}),
        ),
    }
}
