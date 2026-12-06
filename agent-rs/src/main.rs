mod approvals;
mod catalogue;
mod changes;
mod chat;
mod codex;
mod compatibility;
mod config;
mod copilot;
mod debuglog;
mod doctor;
mod doctor_modelm8;
mod grounded;
mod analysis_job;
mod folder_extract;
mod g2_smoke;
mod method;
mod expansion_job;
mod consolidation_job;
mod delivery_job;
mod l0_job;
mod pilot_build;
mod process_design;
mod phase_job;
mod pilot_job;
mod folder_import;
mod ims_run;
mod ims_workflow;
mod journal;
mod mcp;
mod ollama;
mod paths;
mod platform;
mod projects;
mod provider;
mod saved_chats;
mod session_disk;
mod sessions;
mod settings_store;
mod setup;
mod simple_web;
mod tools;
mod warmup;

#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod test_support;
mod timing;

use crate::provider::LlmProvider;
use axum::{
    Router,
    extract::{DefaultBodyLimit, Query, State},
    http::{HeaderMap, StatusCode, Uri, header},
    response::{IntoResponse, Json, Response},
    routing::{get, post},
};
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::Arc;
use tower_http::cors::CorsLayer;

#[derive(Clone)]
struct AppState {
    config: config::Config,
    project_data: Option<std::path::PathBuf>,
    approvals: approvals::Suspended<chat::ChatResponse>,
    warmups: warmup::Warmups,
}

fn auth_ok(header: Option<&str>, token: &str) -> bool {
    match header {
        Some(h) => h == format!("Bearer {}", token),
        None => false,
    }
}

fn browser_pat<'a>(headers: &'a HeaderMap, config: &config::Config) -> Result<Option<&'a str>, ()> {
    let mut values = headers.get_all("x-jaine-copilot-pat").iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err(());
    }
    let mut origins = headers.get_all(header::ORIGIN).iter();
    let mut hosts = headers.get_all(header::HOST).iter();
    let host = format!("127.0.0.1:{}", config.port);
    let origin = if config.port == 80 {
        "http://127.0.0.1".to_owned()
    } else {
        format!("http://{host}")
    };
    let valid_host = hosts
        .next()
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v == host || (config.port == 80 && v == "127.0.0.1"));
    let valid_origin = origins.next().and_then(|v| v.to_str().ok()) == Some(origin.as_str());
    if !valid_host
        || hosts.next().is_some()
        || !valid_origin
        || origins.next().is_some()
        || headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            != Some("application/json")
    {
        return Err(());
    }
    let value = value.to_str().map_err(|_| ())?;
    if !copilot::valid_pat(value, &config.agent_token) {
        return Err(());
    }
    Ok(Some(value))
}

async fn health(State(state): State<Arc<AppState>>) -> Json<Value> {
    let models = match provider::ollama(&state.config) {
        Ok(client) => client.list_models().await,
        Err(err) => Err(err),
    };
    let ollama = match models {
        Ok(models) => json!({
            "ok": models.contains(&state.config.ollama_model),
            "model": state.config.ollama_model,
            "models": models,
        }),
        Err(err) => {
            json!({ "ok": false, "model": state.config.ollama_model, "error": err.to_string() })
        }
    };
    let process = state
        .config
        .modelm8_process
        .as_ref()
        .map(|process| process.status());
    Json(json!({
        "ok": true,
        "useLlm": state.config.use_llm,
        "modelm8": state.config.modelm8_command.as_ref().map_or_else(
            || state.config.modelm8_url.clone(),
            |path| format!("stdio: {}", path.display()),
        ),
        "modelm8ProcessConnected": process.as_ref().map(|status| status.connected()),
        "modelm8Process": process,
        "ollama": ollama,
    }))
}

async fn providers_handler(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let auth = headers.get("authorization").and_then(|v| v.to_str().ok());
    if !auth_ok(auth, &state.config.agent_token) {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({ "error": "Unauthorized" })),
        )
            .into_response();
    }

    let mut providers = Vec::new();
    for registered in provider::registered_providers() {
        if registered.visible(&state.config) {
            providers.push(registered.overview(&state.config).await);
        }
    }
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({ "providers": providers })),
    )
        .into_response()
}

async fn capabilities_handler(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let auth = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    if !auth_ok(auth, &state.config.agent_token) {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({ "error": "Unauthorized" })),
        )
            .into_response();
    }
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({
            "version": 1,
            "projectCreation": { "idempotencyKey": projects::idempotency_supported() },
            "selectedProjectSourceChat": true,
            "modelm8": { "webKeyStart": state.config.modelm8_process.as_ref().is_some_and(|process| process.awaits_web_key()) },
            "providers": {
                "copilotChatOnly": {
                    "experimental": true,
                    "enabled": state.config.copilot.is_some(),
                    "serverTokenConfigured": state.config.copilot.as_ref().map(|config| config.has_server_token()),
                    "verification": "not_checked"
                }
            }
        })),
    )
        .into_response()
}

async fn stop_modelm8(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let auth = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    let (status, error) = if state.config.agent_token == "dev-change-me"
        || !auth_ok(auth, &state.config.agent_token)
    {
        (StatusCode::UNAUTHORIZED, Some("Unauthorized"))
    } else if !body.is_empty() {
        (StatusCode::BAD_REQUEST, Some("Request body must be empty"))
    } else if state.config.modelm8_command.is_none() {
        (
            StatusCode::CONFLICT,
            Some("HTTP modelM8 is not managed by the agent"),
        )
    } else if let Some(process) = &state.config.modelm8_process {
        process.begin_stop();
        (StatusCode::ACCEPTED, None)
    } else {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Some("modelM8 process is not initialized"),
        )
    };
    (
        status,
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({ "error": error })),
    )
        .into_response()
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WebModelm8Key {
    api_key: String,
}

async fn start_modelm8_with_key(
    State(state): State<Arc<AppState>>,
    request: axum::extract::Request,
) -> Response {
    let auth = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    let outcome = if state.config.agent_token == "dev-change-me"
        || !auth_ok(auth, &state.config.agent_token)
    {
        (StatusCode::UNAUTHORIZED, "Unauthorized")
    } else if let (Some(process), Some(command)) =
        (&state.config.modelm8_process, &state.config.modelm8_command)
    {
        if !process.awaits_web_key() {
            return (
                StatusCode::CONFLICT,
                [(header::CACHE_CONTROL, "no-store")],
                Json(json!({ "status": "web key start unavailable" })),
            )
                .into_response();
        }
        let body = axum::body::to_bytes(request.into_body(), 8192).await;
        match body
            .ok()
            .and_then(|body| serde_json::from_slice::<WebModelm8Key>(&body).ok())
        {
            Some(request)
                if !request.api_key.is_empty()
                    && request.api_key.len() <= 4096
                    && request
                        .api_key
                        .bytes()
                        .all(|byte| (0x21..=0x7e).contains(&byte)) =>
            {
                if process
                    .start_with_web_key(command, state.config.mcp_timeout_ms, request.api_key)
                    .await
                    .is_ok()
                {
                    (StatusCode::ACCEPTED, "start requested")
                } else {
                    (StatusCode::CONFLICT, "web key start unavailable")
                }
            }
            _ => (StatusCode::BAD_REQUEST, "invalid request"),
        }
    } else {
        (StatusCode::CONFLICT, "web key start unavailable")
    };
    (
        outcome.0,
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({ "status": outcome.1 })),
    )
        .into_response()
}

async fn chat_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let auth = headers.get("authorization").and_then(|v| v.to_str().ok());
    if !auth_ok(auth, &state.config.agent_token) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Unauthorized" })),
        )
            .into_response();
    }
    let value: Value = match serde_json::from_slice(&body) {
        Ok(p) => p,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "sessionId": "",
                    "reply": "",
                    "toolsUsed": [],
                    "error": format!("Invalid JSON: {}", e),
                })),
            )
                .into_response();
        }
    };

    let session_id = value
        .get("sessionId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let parsed: chat::ChatRequest = match serde_json::from_value(value) {
        Ok(p) => p,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "sessionId": session_id,
                    "reply": "",
                    "toolsUsed": [],
                    "error": format!("Invalid request: {}", e),
                })),
            )
                .into_response();
        }
    };

    let pat = match browser_pat(&headers, &state.config) {
        Ok(Some(pat))
            if parsed
                .expected_provider
                .as_deref()
                .is_some_and(sessions::is_copilot_provider) =>
        {
            Some(pat)
        }
        Ok(None) => None,
        _ => {
            return model_selection_response(
                StatusCode::BAD_REQUEST,
                json!({"error": "Invalid request"}),
            );
        }
    };
    if let (true, Some(session_id)) = (parsed.interactive_approval, parsed.session_id.clone()) {
        // The turn runs on its own task so it can wait for the user between requests.
        let owned = state.clone();
        let pat = pat.map(str::to_owned);
        let turn = state.approvals.start(
            session_id,
            approvals::APPROVAL_TIMEOUT,
            journal::Journal::in_directory(state.project_data.clone()),
            move |approver| async move {
                let mut parsed = parsed;
                parsed.approver = Some(approver);
                parsed.warmups = Some(owned.warmups.clone());
                chat::handle_chat(
                    &owned.config,
                    &parsed,
                    pat.as_deref(),
                    owned.project_data.clone(),
                )
                .await
            },
        );
        return follow_turn(&state, turn).await;
    }

    let mut parsed = parsed;
    parsed.warmups = Some(state.warmups.clone());
    let result = chat::handle_chat(&state.config, &parsed, pat, state.project_data.clone()).await;
    chat_response(result, Vec::new(), None)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WarmUp {
    session_id: String,
    /// As in `/v1/chat`.
    #[serde(default)]
    reasoning_effort: Option<String>,
}

/// Starts reading the prompt's start for a chat in the background, so its first
/// questions do not wait for it.
async fn warm_up_chat(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let auth = headers.get("authorization").and_then(|v| v.to_str().ok());
    if !auth_ok(auth, &state.config.agent_token) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Unauthorized" })),
        )
            .into_response();
    }
    let Some(request) = serde_json::from_slice::<WarmUp>(&body)
        .ok()
        .filter(|request| {
            request
                .reasoning_effort
                .as_deref()
                .is_none_or(chat::valid_reasoning_effort)
        })
    else {
        return model_selection_response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid request"}),
        );
    };
    let model = match sessions::read_model_selection(&request.session_id) {
        Ok(Some(Some(selection))) if selection.provider == "ollama" => selection.model,
        Ok(_) => {
            return model_selection_response(
                StatusCode::NOT_FOUND,
                json!({"error": "Ingen Ollama-chatt med det id:t."}),
            );
        }
        Err(_) => {
            return model_selection_response(
                StatusCode::SERVICE_UNAVAILABLE,
                json!({"error": "Session storage unavailable"}),
            );
        }
    };
    let thinking = request.reasoning_effort;
    let owned = state.clone();
    // Warming up now or when the answers in progress are done.
    let warming = state.config.use_llm && chat::uses_tool_loop(&state.config);
    if warming {
        state
            .warmups
            .start((model.clone(), thinking.clone()), |wanted| async move {
                chat::warm_up(&owned.config, &model, thinking.as_deref(), &wanted).await;
            });
    }
    model_selection_response(StatusCode::ACCEPTED, json!({"warming": warming}))
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ApprovalAnswer {
    session_id: String,
    approve: bool,
    /// Also approves the chat's later changes that allow it.
    #[serde(default)]
    for_session: bool,
}

async fn answer_approval(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let auth = headers.get("authorization").and_then(|v| v.to_str().ok());
    if !auth_ok(auth, &state.config.agent_token) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Unauthorized" })),
        )
            .into_response();
    }
    let (Ok(id), Ok(answer)) = (
        uuid::Uuid::parse_str(&id),
        serde_json::from_slice::<ApprovalAnswer>(&body),
    ) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Invalid request" })),
        )
            .into_response();
    };
    let reply = match (answer.approve, answer.for_session) {
        (true, true) => approvals::Answer::Session,
        (approve, false) => approve.into(),
        (false, true) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "Invalid request" })),
            )
                .into_response();
        }
    };
    match state.approvals.answer(id, &answer.session_id, reply) {
        Ok(turn) => follow_turn(&state, turn).await,
        Err(approvals::Rejected::Unknown) => (
            StatusCode::NOT_FOUND,
            Json(json!({
                "error": "Bekräftelsen har gått ut eller är redan besvarad. Kontrollera i 2c8 vad som har ändrats.",
            })),
        )
            .into_response(),
        Err(approvals::Rejected::OnlyOnce) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Det här anropet kan bara godkännas ett i taget." })),
        )
            .into_response(),
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SessionQuery {
    session_id: String,
}

/// How far the session's running answer has come, for clients to show.
async fn read_chat_progress(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    query: Result<axum::extract::Query<SessionQuery>, axum::extract::rejection::QueryRejection>,
) -> Response {
    let auth = headers.get("authorization").and_then(|v| v.to_str().ok());
    if !auth_ok(auth, &state.config.agent_token) {
        return model_selection_response(
            StatusCode::UNAUTHORIZED,
            json!({"error": "Unauthorized"}),
        );
    }
    let Ok(axum::extract::Query(request)) = query else {
        return model_selection_response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid request"}),
        );
    };
    let progress = state.approvals.progress(&request.session_id);
    let mut body = json!(progress);
    if progress.is_none() {
        body = json!({});
    }
    body["sessionId"] = json!(request.session_id);
    body["running"] = json!(progress.is_some());
    model_selection_response(StatusCode::OK, body)
}

/// Whether the chat's changes are approved in advance.
async fn read_session_approval(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    query: Result<axum::extract::Query<SessionQuery>, axum::extract::rejection::QueryRejection>,
) -> Response {
    let auth = headers.get("authorization").and_then(|v| v.to_str().ok());
    if !auth_ok(auth, &state.config.agent_token) {
        return model_selection_response(
            StatusCode::UNAUTHORIZED,
            json!({"error": "Unauthorized"}),
        );
    }
    let Ok(axum::extract::Query(request)) = query else {
        return model_selection_response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid request"}),
        );
    };
    let active = state.approvals.grants().is_active(&request.session_id);
    model_selection_response(
        StatusCode::OK,
        json!({"sessionId": request.session_id, "active": active}),
    )
}

#[derive(serde::Deserialize)]
struct ChangesQuery {
    since: Option<u64>,
    /// Seconds to wait for a change when there is none yet.
    wait: Option<u64>,
}

/// The changes made in 2c8 through the agent after `since`, from any chat. Waits for
/// one if there is none; without `since` it answers at once with the latest number,
/// so that a client starts from now.
async fn read_changes(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    query: Result<axum::extract::Query<ChangesQuery>, axum::extract::rejection::QueryRejection>,
) -> Response {
    let auth = headers.get("authorization").and_then(|v| v.to_str().ok());
    if !auth_ok(auth, &state.config.agent_token) {
        return model_selection_response(
            StatusCode::UNAUTHORIZED,
            json!({"error": "Unauthorized"}),
        );
    }
    let Ok(axum::extract::Query(request)) = query else {
        return model_selection_response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid request"}),
        );
    };
    let wait = std::time::Duration::from_secs(request.wait.unwrap_or(0)).min(changes::LONGEST_WAIT);
    let (latest, found) = match request.since {
        Some(since) => changes::wait_after(since, wait).await,
        None => (changes::latest(), Vec::new()),
    };
    model_selection_response(StatusCode::OK, json!({"latest": latest, "changes": found}))
}

/// Makes the chat ask about every change again.
async fn revoke_session_approval(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let auth = headers.get("authorization").and_then(|v| v.to_str().ok());
    if !auth_ok(auth, &state.config.agent_token) {
        return model_selection_response(
            StatusCode::UNAUTHORIZED,
            json!({"error": "Unauthorized"}),
        );
    }
    let Ok(request) = serde_json::from_slice::<SessionQuery>(&body) else {
        return model_selection_response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid request"}),
        );
    };
    let revoked = end_session_approval(&state, &request.session_id).await;
    model_selection_response(StatusCode::OK, json!({"revoked": revoked}))
}

async fn end_session_approval(state: &AppState, session_id: &str) -> bool {
    // Revoking never depends on the journal: asking again is the safe direction.
    let revoked = state.approvals.grants().revoke(session_id);
    if revoked {
        let entry = serde_json::Map::from_iter([
            ("event".to_string(), json!("sessionApprovalRevoked")),
            ("sessionId".to_string(), json!(session_id)),
        ]);
        let journal = journal::Journal::in_directory(state.project_data.clone());
        if let Err(error) = journal.append(entry).await {
            tracing::warn!(error, "could not record a revoked session approval");
        }
    }
    revoked
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StopChat {
    session_id: String,
}

async fn stop_chat(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let auth = headers.get("authorization").and_then(|v| v.to_str().ok());
    if !auth_ok(auth, &state.config.agent_token) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Unauthorized" })),
        )
            .into_response();
    }
    let Ok(request) = serde_json::from_slice::<StopChat>(&body) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Invalid request" })),
        )
            .into_response();
    };
    if state.approvals.stop(&request.session_id) {
        (StatusCode::ACCEPTED, Json(json!({ "stopping": true }))).into_response()
    } else {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Det finns inget pågående svar att avbryta." })),
        )
            .into_response()
    }
}

/// Follows a turn until it asks something or finishes, and reports which.
async fn follow_turn(state: &AppState, turn: approvals::Turn<chat::ChatResponse>) -> Response {
    let step = state.approvals.advance(turn).await;
    let grants = state.approvals.grants();
    match step {
        approvals::Step::Ask { session_id, call } => Json(json!({
            "sessionId": session_id,
            "reply": "",
            "toolsUsed": [],
            "error": null,
            "approval": call,
            "sessionApproval": grants.is_active(&session_id),
        }))
        .into_response(),
        approvals::Step::Done {
            result: Ok(result),
            decisions,
        } => {
            let active = grants.is_active(&result.session_id);
            chat_response(result, decisions, Some(active))
        }
        approvals::Step::Done { result: Err(_), .. } => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "Chat execution failed" })),
        )
            .into_response(),
    }
}

fn chat_response(
    result: chat::ChatResponse,
    decisions: Vec<approvals::Record>,
    session_approval: Option<bool>,
) -> Response {
    if let Some(err) = &result.error
        && let Some(msg) = err.strip_prefix("__VALIDATION__:")
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "sessionId": result.session_id,
                "reply": "",
                "toolsUsed": [],
                "error": msg,
            })),
        )
            .into_response();
    }

    if let Some(err) = &result.error
        && let Some(msg) = err.strip_prefix("__SESSION_CONFLICT__:")
    {
        return (
            StatusCode::CONFLICT,
            Json(json!({
                "sessionId": result.session_id,
                "reply": "",
                "toolsUsed": [],
                "error": msg,
            })),
        )
            .into_response();
    }

    if let Some(err) = &result.error
        && let Some(msg) = err.strip_prefix("__SOURCE_NOT_FOUND__:")
    {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({
                "sessionId": result.session_id,
                "reply": "",
                "toolsUsed": [],
                "error": msg,
            })),
        )
            .into_response();
    }

    let mut body = json!({
        "sessionId": result.session_id,
        "reply": result.reply,
        "toolsUsed": result.tools_used,
        "error": result.error,
    });
    if let Some(code) = result
        .error
        .as_deref()
        .and_then(copilot::grounded_failure_code)
    {
        body["errorCode"] = json!(code);
    }
    // Also reported with errors: an approved call may already have changed 2c8.
    if !decisions.is_empty() {
        body["approvals"] = json!(decisions);
    }
    if let Some(active) = session_approval {
        body["sessionApproval"] = json!(active);
    }

    if result.error.is_some() {
        return (StatusCode::SERVICE_UNAVAILABLE, Json(body)).into_response();
    }

    Json(body).into_response()
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SelectModelRequest {
    session_id: String,
    provider: String,
    model: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CreateCopilotRequest {
    repository_id: String,
    model: Option<String>,
    auth_mode: Option<String>,
    provider: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CreateProviderSessionRequest {
    repository_id: String,
    provider: String,
    model: String,
    auth_mode: Option<String>,
}

async fn create_provider_session(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !auth_ok(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
        &state.config.agent_token,
    ) {
        return model_selection_response(
            StatusCode::UNAUTHORIZED,
            json!({"error": "Unauthorized"}),
        );
    }
    let Ok(request) = serde_json::from_slice::<CreateProviderSessionRequest>(&body) else {
        return model_selection_response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid request"}),
        );
    };
    let selection = sessions::ModelSelection {
        provider: request.provider,
        model: request.model,
    };
    if selection.validate().is_err()
        || (!state.config.agent_token.is_empty()
            && selection.model.contains(&state.config.agent_token))
        || state
            .config
            .copilot
            .as_ref()
            .is_some_and(|copilot| copilot.contains_token(&selection.model))
    {
        return model_selection_response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid request"}),
        );
    }
    let Ok(repository) = uuid::Uuid::parse_str(&request.repository_id) else {
        return model_selection_response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid repositoryId"}),
        );
    };
    let Some(registered) = provider::registered_provider(&selection.provider) else {
        return model_selection_response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Unknown provider"}),
        );
    };
    if selection.provider == "codex" && !registered.visible(&state.config) {
        return model_selection_response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Unknown provider"}),
        );
    }
    let credential = match browser_pat(&headers, &state.config) {
        Ok(credential) => credential,
        Err(_) => {
            return model_selection_response(
                StatusCode::BAD_REQUEST,
                json!({"error": "Invalid request"}),
            );
        }
    };
    if credential.is_some_and(|credential| selection.model.contains(credential)) {
        return model_selection_response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid request"}),
        );
    }
    let repository = repository.to_string();
    let authentication = provider::SessionAuthentication {
        mode: request.auth_mode.as_deref(),
        credential,
    };
    match registered
        .open_session(&state.config, &repository, &selection.model, authentication)
        .await
    {
        Ok(id) => model_selection_response(
            StatusCode::CREATED,
            json!({
                "sessionId": id, "provider": selection.provider, "model": selection.model
            }),
        ),
        Err(provider::AccessError::Invalid) => model_selection_response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid provider authentication"}),
        ),
        Err(provider::AccessError::ModelUnavailable) => model_selection_response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Model unavailable"}),
        ),
        Err(provider::AccessError::Unavailable) => model_selection_response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Session unavailable"}),
        ),
    }
}

async fn create_copilot_session(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !auth_ok(
        headers.get("authorization").and_then(|v| v.to_str().ok()),
        &state.config.agent_token,
    ) {
        return model_selection_response(
            StatusCode::UNAUTHORIZED,
            json!({"error": "Unauthorized"}),
        );
    }
    let Some(copilot) = &state.config.copilot else {
        return model_selection_response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Copilot chat is not enabled"}),
        );
    };
    let Ok(request) = serde_json::from_slice::<CreateCopilotRequest>(&body) else {
        return model_selection_response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid request"}),
        );
    };
    let provider = request.provider.as_deref().unwrap_or("copilot-chat-only");
    if !sessions::is_copilot_provider(provider)
        || (provider == "copilot-2c8-grounded" && !copilot.grounded_2c8_enabled())
    {
        return model_selection_response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Copilot provider unavailable"}),
        );
    }
    let pat = match browser_pat(&headers, &state.config) {
        Ok(pat) => pat,
        Err(_) => {
            return model_selection_response(
                StatusCode::BAD_REQUEST,
                json!({"error": "Invalid request"}),
            );
        }
    };
    let binding = match (request.auth_mode.as_deref(), pat) {
        (None | Some("server"), None) if copilot.has_server_token() => {
            sessions::ProviderBinding::Server(copilot.identity())
        }
        (Some("pat"), Some(pat)) => sessions::ProviderBinding::Credential(
            copilot.identity(),
            copilot::pat_fingerprint(copilot.identity(), pat),
        ),
        _ => {
            return model_selection_response(
                StatusCode::BAD_REQUEST,
                json!({"error": "Invalid request"}),
            );
        }
    };
    let Ok(repo) = uuid::Uuid::parse_str(&request.repository_id) else {
        return model_selection_response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid repositoryId"}),
        );
    };
    let model = request.model.as_deref().unwrap_or_else(|| copilot.model());
    if pat.is_some_and(|pat| model.contains(pat))
        || (sessions::ModelSelection {
            provider: provider.into(),
            model: model.into(),
        })
        .validate()
        .is_err()
    {
        return model_selection_response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid model"}),
        );
    }
    match sessions::create_copilot_session_with_provider(
        &repo.to_string(),
        model,
        binding,
        provider,
    ) {
        Ok(id) => model_selection_response(
            StatusCode::CREATED,
            json!({"sessionId": id, "provider": provider, "model": model}),
        ),
        Err(_) => model_selection_response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Session unavailable"}),
        ),
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ClearCopilotRequest {
    session_id: String,
    repository_id: String,
}

async fn clear_copilot_session(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !auth_ok(
        headers.get("authorization").and_then(|v| v.to_str().ok()),
        &state.config.agent_token,
    ) {
        return model_selection_response(
            StatusCode::UNAUTHORIZED,
            json!({"error": "Unauthorized"}),
        );
    }
    let Ok(request) = serde_json::from_slice::<ClearCopilotRequest>(&body) else {
        return model_selection_response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid request"}),
        );
    };
    let (Ok(id), Ok(repo)) = (
        uuid::Uuid::parse_str(&request.session_id),
        uuid::Uuid::parse_str(&request.repository_id),
    ) else {
        return model_selection_response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid request"}),
        );
    };
    match sessions::clear_copilot_config(&id.to_string(), &repo.to_string()) {
        Ok(true) => {
            end_session_approval(&state, &request.session_id).await;
            if let Some(copilot) = &state.config.copilot {
                copilot.end_session(&id.to_string()).await;
            }
            model_selection_response(StatusCode::OK, json!({"cleared": true}))
        }
        Ok(false) => model_selection_response(
            StatusCode::NOT_FOUND,
            json!({"error": "Session unavailable"}),
        ),
        Err(_) => model_selection_response(
            StatusCode::CONFLICT,
            json!({"error": "Session unavailable or busy"}),
        ),
    }
}

fn model_selection_response(status: StatusCode, body: Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReviewProcessRequest {
    session_id: String,
    repository_id: String,
    model_id: String,
}

async fn review_process(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !auth_ok(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
        &state.config.agent_token,
    ) {
        return model_selection_response(
            StatusCode::UNAUTHORIZED,
            json!({"error": "Unauthorized"}),
        );
    }
    let Ok(request) = serde_json::from_slice::<ReviewProcessRequest>(&body) else {
        return model_selection_response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid request"}),
        );
    };
    let (Ok(session_id), Ok(repository_id), Ok(model_id)) = (
        uuid::Uuid::parse_str(&request.session_id),
        uuid::Uuid::parse_str(&request.repository_id),
        uuid::Uuid::parse_str(&request.model_id),
    ) else {
        return model_selection_response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid request"}),
        );
    };
    if state
        .config
        .modelm8_process
        .as_ref()
        .is_some_and(|process| process.web_key_gated())
    {
        return model_selection_response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Review unavailable"}),
        );
    }
    let session_id = session_id.to_string();
    let repository_id = repository_id.to_string();
    let model_id = model_id.to_string();
    let _lease = match sessions::bind_existing_process_review(&session_id, &repository_id) {
        Ok(Some(lease)) => lease,
        Ok(None) => {
            return model_selection_response(
                StatusCode::CONFLICT,
                json!({"error": "Session unavailable or busy"}),
            );
        }
        Err(_) => {
            return model_selection_response(
                StatusCode::SERVICE_UNAVAILABLE,
                json!({"error": "Review unavailable"}),
            );
        }
    };
    let source = sessions::Source {
        repository_id: repository_id.clone(),
        kind: sessions::SourceKind::Process,
        id: model_id.clone(),
        title: String::new(),
    };
    let mut tools_used = Vec::new();
    match grounded::render_review(&state.config, source, &mut tools_used).await {
        Ok((reply, _)) => model_selection_response(
            StatusCode::OK,
            json!({
                "sessionId": session_id, "repositoryId": repository_id, "modelId": model_id,
                "reply": reply, "toolsUsed": tools_used
            }),
        ),
        Err(_) => model_selection_response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Review unavailable"}),
        ),
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReadModelRequest {
    session_id: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReadRepositoryHistoryRequest {
    session_id: String,
    repository_id: String,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReadRepositoryHistoryPageRequest {
    session_id: String,
    repository_id: String,
    after: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DiscoverSessionsRequest {
    repository_id: String,
    after: Option<String>,
}

async fn discover_repository_sessions(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if !auth_ok(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
        &state.config.agent_token,
    ) {
        return model_selection_response(
            StatusCode::UNAUTHORIZED,
            json!({"error": "Unauthorized"}),
        );
    }
    let request = match Query::<DiscoverSessionsRequest>::try_from_uri(&uri) {
        Ok(Query(request)) => request,
        _ => {
            return model_selection_response(
                StatusCode::BAD_REQUEST,
                json!({"error": "Invalid request"}),
            );
        }
    };
    let repository_id = match uuid::Uuid::parse_str(&request.repository_id) {
        Ok(id) => id.to_string(),
        Err(_) => {
            return model_selection_response(
                StatusCode::BAD_REQUEST,
                json!({"error": "Invalid repositoryId"}),
            );
        }
    };
    if request
        .after
        .as_ref()
        .is_some_and(|id| !uuid::Uuid::parse_str(id).is_ok_and(|parsed| parsed.to_string() == *id))
    {
        return model_selection_response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid cursor"}),
        );
    }
    match sessions::discover_repository_sessions(&repository_id, request.after.as_deref()) {
        Ok((ids, next)) => model_selection_response(
            StatusCode::OK,
            json!({
                "repositoryId": repository_id, "sessionIds": ids, "nextCursor": next
            }),
        ),
        Err(error) => {
            model_selection_response(StatusCode::SERVICE_UNAVAILABLE, json!({"error": error}))
        }
    }
}

async fn read_repository_history(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if !auth_ok(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
        &state.config.agent_token,
    ) {
        return model_selection_response(
            StatusCode::UNAUTHORIZED,
            json!({"error": "Unauthorized"}),
        );
    }
    let request = match Query::<ReadRepositoryHistoryRequest>::try_from_uri(&uri) {
        Ok(Query(request)) if !request.session_id.is_empty() => request,
        _ => {
            return model_selection_response(
                StatusCode::BAD_REQUEST,
                json!({"error": "Invalid request"}),
            );
        }
    };
    let repository_id = match uuid::Uuid::parse_str(&request.repository_id) {
        Ok(id) => id.to_string(),
        Err(_) => {
            return model_selection_response(
                StatusCode::BAD_REQUEST,
                json!({"error": "Invalid repositoryId"}),
            );
        }
    };
    match sessions::read_repository_turns(&request.session_id, &repository_id) {
        Ok(Some(turns)) => {
            let turns: Vec<_> = turns
                .into_iter()
                .map(|turn| {
                    let role = match turn.role {
                        sessions::TurnRole::User => "user",
                        sessions::TurnRole::Assistant => "assistant",
                    };
                    json!({"role": role, "content": turn.content})
                })
                .collect();
            model_selection_response(
                StatusCode::OK,
                json!({
                    "sessionId": request.session_id, "repositoryId": repository_id, "turns": turns
                }),
            )
        }
        Ok(None) => {
            model_selection_response(StatusCode::NOT_FOUND, json!({"error": "Session not found"}))
        }
        Err(error) => {
            model_selection_response(StatusCode::SERVICE_UNAVAILABLE, json!({"error": error}))
        }
    }
}

async fn read_repository_history_page(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if !auth_ok(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
        &state.config.agent_token,
    ) {
        return model_selection_response(
            StatusCode::UNAUTHORIZED,
            json!({"error": "Unauthorized"}),
        );
    }
    let request = match Query::<ReadRepositoryHistoryPageRequest>::try_from_uri(&uri) {
        Ok(Query(request)) if !request.session_id.is_empty() => request,
        _ => {
            return model_selection_response(
                StatusCode::BAD_REQUEST,
                json!({"error": "Invalid request"}),
            );
        }
    };
    let repository_id = match uuid::Uuid::parse_str(&request.repository_id) {
        Ok(id) => id.to_string(),
        Err(_) => {
            return model_selection_response(
                StatusCode::BAD_REQUEST,
                json!({"error": "Invalid repositoryId"}),
            );
        }
    };
    match sessions::read_repository_history_page(
        &request.session_id,
        &repository_id,
        request.after.as_deref(),
    ) {
        Ok(sessions::HistoryPage::Page(turns, next)) => {
            let turns: Vec<_> = turns
                .into_iter()
                .map(|turn| {
                    let role = match turn.role {
                        sessions::TurnRole::User => "user",
                        sessions::TurnRole::Assistant => "assistant",
                    };
                    json!({"role": role, "content": turn.content})
                })
                .collect();
            model_selection_response(
                StatusCode::OK,
                json!({
                    "sessionId": request.session_id, "repositoryId": repository_id,
                    "turns": turns, "nextCursor": next
                }),
            )
        }
        Ok(sessions::HistoryPage::Missing) => {
            model_selection_response(StatusCode::NOT_FOUND, json!({"error": "Session not found"}))
        }
        Ok(sessions::HistoryPage::InvalidCursor) => {
            model_selection_response(StatusCode::BAD_REQUEST, json!({"error": "Invalid cursor"}))
        }
        Err(error) => {
            model_selection_response(StatusCode::SERVICE_UNAVAILABLE, json!({"error": error}))
        }
    }
}

async fn read_session_history(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if !auth_ok(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
        &state.config.agent_token,
    ) {
        return model_selection_response(
            StatusCode::UNAUTHORIZED,
            json!({"error": "Unauthorized"}),
        );
    }
    let request = match Query::<ReadModelRequest>::try_from_uri(&uri) {
        Ok(Query(request)) if !request.session_id.is_empty() => request,
        _ => {
            return model_selection_response(
                StatusCode::BAD_REQUEST,
                json!({"error": "Invalid sessionId"}),
            );
        }
    };
    match sessions::read_session_turns(&request.session_id) {
        Ok(Some(turns)) => {
            let turns: Vec<_> = turns
                .into_iter()
                .map(|turn| {
                    let role = match turn.role {
                        sessions::TurnRole::User => "user",
                        sessions::TurnRole::Assistant => "assistant",
                    };
                    json!({"role": role, "content": turn.content})
                })
                .collect();
            model_selection_response(
                StatusCode::OK,
                json!({"sessionId": request.session_id, "turns": turns}),
            )
        }
        Ok(None) => {
            model_selection_response(StatusCode::NOT_FOUND, json!({"error": "Session not found"}))
        }
        Err(error) => {
            model_selection_response(StatusCode::SERVICE_UNAVAILABLE, json!({"error": error}))
        }
    }
}

async fn read_model(State(state): State<Arc<AppState>>, headers: HeaderMap, uri: Uri) -> Response {
    if !auth_ok(
        headers.get("authorization").and_then(|v| v.to_str().ok()),
        &state.config.agent_token,
    ) {
        return model_selection_response(
            StatusCode::UNAUTHORIZED,
            json!({"error": "Unauthorized"}),
        );
    }
    let request = match Query::<ReadModelRequest>::try_from_uri(&uri) {
        Ok(Query(request)) if !request.session_id.is_empty() => request,
        _ => {
            return model_selection_response(
                StatusCode::BAD_REQUEST,
                json!({"error": "Invalid sessionId"}),
            );
        }
    };
    match sessions::read_model_selection(&request.session_id) {
        Ok(Some(selection)) => {
            let (provider, model) = selection
                .map(|s| (Some(s.provider), Some(s.model)))
                .unwrap_or((None, None));
            model_selection_response(
                StatusCode::OK,
                json!({"sessionId": request.session_id, "provider": provider, "model": model}),
            )
        }
        Ok(None) => {
            model_selection_response(StatusCode::NOT_FOUND, json!({"error": "Session not found"}))
        }
        Err(error) => {
            model_selection_response(StatusCode::SERVICE_UNAVAILABLE, json!({"error": error}))
        }
    }
}

async fn select_model(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !auth_ok(
        headers.get("authorization").and_then(|v| v.to_str().ok()),
        &state.config.agent_token,
    ) {
        return model_selection_response(
            StatusCode::UNAUTHORIZED,
            json!({"error": "Unauthorized"}),
        );
    }
    let request: SelectModelRequest = match serde_json::from_slice(&body) {
        Ok(request) => request,
        Err(_) => {
            return model_selection_response(
                StatusCode::BAD_REQUEST,
                json!({"error": "Invalid request"}),
            );
        }
    };
    if request.session_id.is_empty() {
        return model_selection_response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid sessionId"}),
        );
    }
    let selection = sessions::ModelSelection {
        provider: request.provider,
        model: request.model,
    };
    if let Err(error) = selection.validate() {
        return model_selection_response(StatusCode::BAD_REQUEST, json!({"error": error}));
    }
    let registered =
        provider::registered_provider(&selection.provider).expect("validated provider");
    let credential = match browser_pat(&headers, &state.config) {
        Ok(credential) => credential,
        Err(_) => {
            return model_selection_response(
                StatusCode::BAD_REQUEST,
                json!({"error": "Invalid request"}),
            );
        }
    };
    if (!state.config.agent_token.is_empty() && selection.model.contains(&state.config.agent_token))
        || state
            .config
            .copilot
            .as_ref()
            .is_some_and(|copilot| copilot.contains_token(&selection.model))
        || credential.is_some_and(|credential| selection.model.contains(credential))
    {
        return model_selection_response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid request"}),
        );
    }
    let binding = registered.session_binding(&state.config, credential);
    if registered.requires_binding() {
        let matches = match binding.as_ref() {
            Some(binding) => sessions::provider_binding_matches(&request.session_id, binding),
            None => Ok(false),
        };
        match matches {
            Ok(true) => {}
            Ok(false) => {
                return model_selection_response(
                    StatusCode::CONFLICT,
                    json!({"error": "Session authentication unavailable"}),
                );
            }
            Err(_) => {
                return model_selection_response(
                    StatusCode::SERVICE_UNAVAILABLE,
                    json!({"error": "Session storage unavailable"}),
                );
            }
        }
    }
    match registered.session_models(&state.config, credential).await {
        Ok(models)
            if !models
                .iter()
                .any(|model| model["id"].as_str() == Some(&selection.model)) =>
        {
            return model_selection_response(
                StatusCode::BAD_REQUEST,
                json!({"error": "Model not available"}),
            );
        }
        Err(_) => {
            return model_selection_response(
                StatusCode::SERVICE_UNAVAILABLE,
                json!({"error": "Provider model list unavailable"}),
            );
        }
        _ => {}
    }
    if let Err(error) = sessions::set_model_selection_authenticated(
        &request.session_id,
        selection.clone(),
        binding.as_ref(),
    ) {
        let status = if matches!(
            error.as_str(),
            "Changing provider requires a new session"
                | "Session authentication unavailable"
                | "Session busy"
        ) {
            StatusCode::CONFLICT
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        };
        return model_selection_response(status, json!({"error": error}));
    }
    model_selection_response(
        StatusCode::OK,
        json!({"sessionId": request.session_id, "provider": selection.provider, "model": selection.model}),
    )
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BindProjectRequest {
    session_id: String,
    project_id: String,
    #[serde(default)]
    run_id: Option<String>,
    #[serde(default)]
    phase: Option<String>,
}

async fn read_session_project(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    if !auth_ok(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
        &state.config.agent_token,
    ) {
        return model_selection_response(StatusCode::UNAUTHORIZED, json!({"error":"Unauthorized"}));
    }
    let request = match Query::<ReadModelRequest>::try_from_uri(&uri) {
        Ok(Query(request)) if !request.session_id.is_empty() => request,
        _ => {
            return model_selection_response(
                StatusCode::BAD_REQUEST,
                json!({"error":"Invalid sessionId"}),
            );
        }
    };
    match sessions::read_project(&request.session_id) {
        Ok(Some((_, project_id))) => model_selection_response(
            StatusCode::OK,
            json!({"sessionId":request.session_id,"projectId":project_id}),
        ),
        Ok(None) => {
            model_selection_response(StatusCode::NOT_FOUND, json!({"error":"Session not found"}))
        }
        Err(_) => model_selection_response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error":"Session storage unavailable"}),
        ),
    }
}

async fn bind_session_project(
    State(state): State<Arc<AppState>>,
    request: axum::extract::Request,
) -> Response {
    if !auth_ok(
        request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
        &state.config.agent_token,
    ) {
        return model_selection_response(StatusCode::UNAUTHORIZED, json!({"error":"Unauthorized"}));
    }
    let body = match axum::body::to_bytes(request.into_body(), 32 * 1024).await {
        Ok(body) => body,
        Err(_) => {
            return model_selection_response(
                StatusCode::PAYLOAD_TOO_LARGE,
                json!({"error":"Invalid request body"}),
            );
        }
    };
    let request: BindProjectRequest = match serde_json::from_slice(&body) {
        Ok(request) => request,
        Err(_) => {
            return model_selection_response(
                StatusCode::BAD_REQUEST,
                json!({"error":"Invalid request"}),
            );
        }
    };
    if request.session_id.is_empty() {
        return model_selection_response(
            StatusCode::BAD_REQUEST,
            json!({"error":"Invalid sessionId"}),
        );
    }
    let project_id = match uuid::Uuid::parse_str(&request.project_id) {
        Ok(id) if id.to_string() == request.project_id => id,
        _ => {
            return model_selection_response(
                StatusCode::BAD_REQUEST,
                json!({"error":"Invalid project ID"}),
            );
        }
    };
    let generation = match sessions::read_project(&request.session_id) {
        Ok(Some((generation, _))) => generation,
        Ok(None) => {
            return model_selection_response(
                StatusCode::NOT_FOUND,
                json!({"error":"Session not found"}),
            );
        }
        Err(_) => {
            return model_selection_response(
                StatusCode::SERVICE_UNAVAILABLE,
                json!({"error":"Session storage unavailable"}),
            );
        }
    };
    let Some(data) = state.project_data.clone() else {
        return model_selection_response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error":"Project storage unavailable"}),
        );
    };
    let session_id = request.session_id;
    let canonical_id = request.project_id;
    let run_id = request.run_id;
    let phase = request.phase;
    let outcome = tokio::task::spawn_blocking(move || {
        match projects::lookup(&data, project_id) {
            projects::ProjectLookup::Found => {}
            projects::ProjectLookup::NotFound => {
                return (StatusCode::NOT_FOUND, json!({"error":"Project not found"}));
            }
            projects::ProjectLookup::Corrupt => {
                return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    json!({"error":"Project data is corrupt"}),
                );
            }
            projects::ProjectLookup::Unavailable => {
                return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    json!({"error":"Project storage unavailable"}),
                );
            }
        }
        let binding = if let (Some(run_id), Some(phase)) = (run_id.as_deref(), phase.as_deref()) {
            if !uuid::Uuid::parse_str(run_id).is_ok_and(|id| id.to_string() == run_id) {
                return (
                    StatusCode::BAD_REQUEST,
                    json!({"error":"Invalid IMS run ID"}),
                );
            }
            match ims_workflow::workflow_session_binding(&data, &canonical_id, run_id) {
                Ok(Some(binding)) if binding.phase == phase => Some(binding),
                Ok(_) => {
                    return (
                        StatusCode::CONFLICT,
                        json!({"error":"IMS run or phase is not active"}),
                    );
                }
                Err(_) => {
                    return (
                        StatusCode::SERVICE_UNAVAILABLE,
                        json!({"error":"IMS run state unavailable"}),
                    );
                }
            }
        } else if run_id.is_some() || phase.is_some() {
            return (
                StatusCode::BAD_REQUEST,
                json!({"error":"Run ID and phase must be provided together"}),
            );
        } else {
            None
        };
        match sessions::bind_project_workflow(&session_id, generation, &canonical_id, binding) {
            Ok(sessions::BindProject::Bound) => (
                StatusCode::OK,
                json!({"sessionId":session_id,"projectId":canonical_id}),
            ),
            Ok(sessions::BindProject::NotFound) => {
                (StatusCode::NOT_FOUND, json!({"error":"Session not found"}))
            }
            Ok(sessions::BindProject::Conflict) => (
                StatusCode::CONFLICT,
                json!({"error":"Session already bound to another project"}),
            ),
            Err(_) => (
                StatusCode::SERVICE_UNAVAILABLE,
                json!({"error":"Session storage unavailable; outcome may be unknown"}),
            ),
        }
    })
    .await;
    match outcome {
        Ok((status, body)) => model_selection_response(status, body),
        Err(_) => model_selection_response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error":"Session project operation failed; outcome may be unknown"}),
        ),
    }
}

async fn session_project_no_store(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let project_route = request.uri().path() == "/v1/session/project"
        || request.uri().path().starts_with("/v1/projects/");
    let mut response = next.run(request).await;
    if project_route {
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static("no-store"),
        );
    }
    response
}

fn router(config: config::Config) -> Router {
    router_with_project_data(config, paths::user_directories().data)
}

fn router_with_project_data(
    config: config::Config,
    project_data: Option<std::path::PathBuf>,
) -> Router {
    let mut cors = CorsLayer::new();
    if let Some(origin) = config.cors_origin.clone() {
        cors = cors
            .allow_origin(origin)
            .allow_methods([
                axum::http::Method::GET,
                axum::http::Method::POST,
                axum::http::Method::PUT,
            ])
            .allow_headers([
                header::AUTHORIZATION,
                header::CONTENT_TYPE,
                header::HeaderName::from_static("idempotency-key"),
            ]);
    }
    ims_run::install(&config, project_data.as_deref());
    let provider_routes = simple_web::provider_router(config.clone());
    let state = Arc::new(AppState {
        config,
        project_data,
        approvals: Default::default(),
        warmups: Default::default(),
    });
    Router::new()
        .route("/health", get(health))
        .route("/v1/capabilities", get(capabilities_handler))
        .route("/v1/debug-log", get(debuglog::get_log).delete(debuglog::delete_log))
        .route("/v1/modelm8/stop", post(stop_modelm8))
        .route("/v1/modelm8/api-key", post(start_modelm8_with_key))
        .route("/v1/providers", get(providers_handler))
        .route("/v1/chat", post(chat_handler))
        .route("/v1/approvals/{id}", post(answer_approval))
        .route("/v1/session/approval", get(read_session_approval))
        .route("/v1/session/approval/revoke", post(revoke_session_approval))
        .route("/v1/changes", get(read_changes))
        .route("/v1/chat/stop", post(stop_chat))
        .route("/v1/chat/warmup", post(warm_up_chat))
        .route("/v1/chat/progress", get(read_chat_progress))
        .route("/v1/sessions", post(create_provider_session))
        .route("/v1/process-model/review", post(review_process))
        .route("/v1/copilot/sessions", post(create_copilot_session))
        .route("/v1/copilot/sessions/clear", post(clear_copilot_session))
        .route("/v1/session/model", post(select_model).get(read_model))
        .route("/v1/session/history", get(read_session_history))
        .route(
            "/v1/session/repository-sessions",
            get(discover_repository_sessions),
        )
        .route(
            "/v1/session/repository-history",
            get(read_repository_history),
        )
        .route(
            "/v1/session/repository-history-pages",
            get(read_repository_history_page),
        )
        .route(
            "/v1/session/project",
            post(bind_session_project).get(read_session_project),
        )
        .route("/v1/projects", post(projects::create).get(projects::list))
        .route("/v1/ims/runs", post(ims_run::routes::create).get(ims_run::routes::list))
        .route("/v1/ims/runs/{run_id}", get(ims_run::routes::get))
        .route("/v1/ims/runs/{run_id}/events", get(ims_run::routes::events))
        .route("/v1/ims/runs/{run_id}/commands", post(ims_run::routes::command))
        .route("/v1/ims/runs/{run_id}/messages", post(ims_run::routes::message))
        .route(
            "/v1/ims/runs/{run_id}/artifacts/{artifact_id}",
            get(ims_run::routes::artifact),
        )
        .route(
            "/v1/projects/{id}/ims/runs",
            post(ims_workflow::create_run).get(ims_workflow::list_runs),
        )
        .route(
            "/v1/projects/{id}/ims/runs/{run_id}",
            get(ims_workflow::get_run)
                .patch(ims_workflow::update_checkpoint)
                .layer(DefaultBodyLimit::max(64 * 1024)),
        )
        .route(
            "/v1/projects/{id}/ims/runs/{run_id}/tool-events",
            get(ims_workflow::list_tool_events),
        )
        .route(
            "/v1/projects/{id}/ims/runs/{run_id}/recovery-decisions",
            post(ims_workflow::record_recovery_decision).layer(DefaultBodyLimit::max(32 * 1024)),
        )
        .route(
            "/v1/projects/{id}/ims/runs/{run_id}/active-area",
            post(ims_workflow::set_active_area).layer(DefaultBodyLimit::max(4 * 1024)),
        )
        .route("/v1/project-pages", get(projects::list_page))
        .route("/v1/projects/{id}", get(projects::get).delete(projects::delete))
        .route("/v1/projects/{id}/artifacts", get(projects::list_artifacts))
        .route(
            "/v1/projects/{id}/artifact-pages",
            get(projects::list_artifact_page),
        )
        .route(
            "/v1/projects/{id}/artifacts/{name}",
            get(projects::get_artifact)
                .put(projects::put_artifact)
                .layer(DefaultBodyLimit::max(projects::MAX_ARTIFACT_BODY_BYTES)),
        )
        .route(
            "/v1/projects/{id}/artifacts/{name}/revisions",
            get(projects::list_artifact_history),
        )
        .route(
            "/v1/projects/{id}/artifacts/{name}/revisions/{revision}",
            get(projects::get_artifact_revision),
        )
        .route("/v1/system/pick-folder", post(folder_import::pick_folder))
        .route(
            "/v1/projects/{id}/ims/runs/{run_id}/pilot-run",
            post(pilot_job::run).layer(DefaultBodyLimit::max(4096)).get(pilot_job::status),
        )
        .route(
            "/v1/projects/{id}/ims/runs/{run_id}/expansion-run",
            post(expansion_job::run).layer(DefaultBodyLimit::max(4096)).get(expansion_job::status),
        )
        .route(
            "/v1/projects/{id}/ims/runs/{run_id}/l0-run",
            post(l0_job::run).layer(DefaultBodyLimit::max(4096)).get(l0_job::status),
        )
        .route(
            "/v1/projects/{id}/ims/runs/{run_id}/consolidation-run",
            post(consolidation_job::run).layer(DefaultBodyLimit::max(4096)).get(consolidation_job::status),
        )
        .route(
            "/v1/projects/{id}/ims/runs/{run_id}/delivery-run",
            post(delivery_job::run).layer(DefaultBodyLimit::max(4096)).get(delivery_job::status),
        )
        .route(
            "/v1/projects/{id}/ims/runs/{run_id}/g2-check",
            post(g2_smoke::check),
        )
        .route(
            "/v1/projects/{id}/ims/runs/{run_id}/g2-smoke",
            post(g2_smoke::smoke).layer(DefaultBodyLimit::max(1024)),
        )
        .route(
            "/v1/projects/{id}/ims/runs/{run_id}/analysis",
            post(analysis_job::start)
                .get(analysis_job::status)
                .layer(DefaultBodyLimit::max(4 * 1024)),
        )
        .route(
            "/v1/projects/{id}/ims/runs/{run_id}/analysis/stop",
            post(analysis_job::stop),
        )
        .route(
            "/v1/projects/{id}/ims/folder-import",
            post(folder_import::folder_import).layer(DefaultBodyLimit::max(8 * 1024)),
        )
        .route("/v1/projects/{id}/sources", get(projects::list_source_page))
        .route(
            "/v1/projects/{id}/sources/{source_id}",
            get(projects::get_source)
                .put(projects::put_source)
                .layer(DefaultBodyLimit::max(projects::MAX_SOURCE_BYTES)),
        )
        .with_state(state)
        .merge(provider_routes)
        .layer(DefaultBodyLimit::max(32 * 1024))
        .layer(cors)
        .layer(axum::middleware::from_fn(session_project_no_store))
        .layer(axum::middleware::from_fn(debuglog::requests))
}

/// `web`, optionally followed by `--no-browser` and `--stop-on-stdin-close` (each at most once, in
/// any order). Returns what was given, or `None` if the arguments are not a web start.
fn web_flags(args: &[std::ffi::OsString]) -> Option<(bool, bool)> {
    if args.first()? != "web" || args.len() > 3 {
        return None;
    }
    let (mut no_browser, mut stop_on_stdin_close) = (false, false);
    for flag in &args[1..] {
        let seen = if flag == "--no-browser" {
            &mut no_browser
        } else if flag == "--stop-on-stdin-close" {
            &mut stop_on_stdin_close
        } else {
            return None;
        };
        if std::mem::replace(seen, true) {
            return None;
        }
    }
    Some((no_browser, stop_on_stdin_close))
}

#[tokio::main]
async fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    // `--no-browser` lets a supervising app start the web agent without a browser tab.
    // `--stop-on-stdin-close` makes the agent end when its standard input is closed, which is
    // how a supervising app without a console stops it, and how it ends if that app is killed.
    let web = web_flags(&args);
    let simple = web.is_some();
    let (no_browser_flag, stop_on_stdin_close) = web.unwrap_or_default();
    let open_browser = !no_browser_flag
        && std::env::var_os("JAINE_NO_BROWSER").is_none_or(|value| value.is_empty());
    platform::process::init();
    if !args.is_empty() && !simple {
        match args.as_slice() {
            [arg] if arg == "setup" => {
                if let Err(error) = setup::run() {
                    eprintln!("jaine-agent: setup: {error}");
                    std::process::exit(1);
                }
            }
            [arg] if arg == "doctor" => {
                if !doctor::run(false, false).await {
                    std::process::exit(1);
                }
            }
            [arg, flag] if arg == "doctor" && flag == "--ollama" => {
                if !doctor::run(true, false).await {
                    std::process::exit(1);
                }
            }
            [arg, flag] if arg == "doctor" && flag == "--modelm8" => {
                if !doctor::run(false, true).await {
                    std::process::exit(1);
                }
            }
            [arg] if arg == "--help" || arg == "-h" => {
                println!(
                    "Usage: jaine-agent [web [--no-browser] [--stop-on-stdin-close]|setup|doctor [--ollama|--modelm8]]\n\nWithout arguments, start the agent. Doctor is offline unless a diagnostic option is specified."
                );
            }
            _ => {
                eprintln!(
                    "Usage: jaine-agent [web [--no-browser] [--stop-on-stdin-close]|setup|doctor [--ollama|--modelm8]]"
                );
                std::process::exit(2);
            }
        }
        return;
    }
    if simple
        && let Some(data) = paths::user_directories().data
        && let Some(url) = settings_store::running_agent(&data)
    {
        eprintln!("jaine-agent: JAIne körs redan på {url}. Avsluta den först.");
        std::process::exit(1);
    }
    let mut config = if simple {
        config::simple_web().unwrap_or_else(|e| {
            eprintln!("jaine-agent: {e}");
            std::process::exit(1);
        })
    } else {
        config::load().unwrap_or_else(|e| {
            eprintln!("jaine-agent: config error: {}", e);
            std::process::exit(1);
        })
    };

    if debuglog::start(paths::user_directories().data.as_deref()) {
        debuglog::hide(&config.agent_token);
        if let Ok(key) = std::env::var("TWO_C8_API_KEY") {
            debuglog::hide(&key);
        }
    }

    match if simple {
        Ok(false)
    } else {
        config::persist_sessions_enabled()
    } {
        Ok(false) => {}
        Ok(true) => {
            let data = paths::user_directories().data.unwrap_or_else(|| {
                eprintln!("jaine-agent: session storage: OS data directory unavailable");
                std::process::exit(1);
            });
            let extended = config::extended_session_history_enabled().unwrap_or_else(|e| {
                eprintln!("jaine-agent: config error: {e}");
                std::process::exit(1);
            });
            sessions::enable_persistence(&data, extended).unwrap_or_else(|e| {
                eprintln!("jaine-agent: session storage: {e}");
                std::process::exit(1);
            });
        }
        Err(()) => {
            eprintln!("jaine-agent: invalid JAINE_PERSIST_SESSIONS (expected true or false)");
            std::process::exit(1);
        }
    }

    use tracing_subscriber::prelude::*;
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::builder()
                .with_default_directive(tracing::level_filters::LevelFilter::INFO.into())
                .from_env_lossy(),
        )
        .with(
            tracing_subscriber::fmt::layer().with_filter(tracing_subscriber::filter::filter_fn(
                |metadata| !metadata.target().starts_with("rmcp"),
            )),
        )
        .init();

    if let Some(command) = &config.modelm8_command {
        let executable = std::env::current_exe().unwrap_or_else(|e| {
            eprintln!("jaine-agent: cannot locate executable: {e}");
            std::process::exit(1);
        });
        compatibility::validate_bundled(command, &executable).unwrap_or_else(|e| {
            eprintln!("jaine-agent: modelM8 compatibility error: {e}");
            std::process::exit(1);
        });
        let process =
            if simple || config::web_modelm8_key_enabled().expect("validated web key option") {
                mcp::StdioManager::pending_web_key()
            } else {
                mcp::StdioManager::start(command, config.mcp_timeout_ms)
                    .await
                    .unwrap_or_else(|e| {
                        eprintln!("jaine-agent: modelM8 startup error: {e}");
                        std::process::exit(1);
                    })
            };
        let process = Arc::new(process);
        // The settings saved by the web view connect again without being typed.
        if simple
            && let Some(data) = paths::user_directories().data
            && let Some(saved) = settings_store::load(&data)
            && config::safe_web_key_backend(&saved.base_url)
            && process
                .start_with_web_settings(
                    command,
                    config.mcp_timeout_ms,
                    saved.api_key,
                    Some((saved.base_url, saved.allow_writes)),
                )
                .await
                .is_err()
        {
            tracing::warn!("the saved 2c8 settings could not be used");
        }
        config.modelm8_process = Some(process);
    }

    let addr = SocketAddr::from(([127, 0, 0, 1], config.port));
    let listener = tokio::net::TcpListener::bind(addr).await.expect("bind");
    let bound_addr = listener.local_addr().expect("listener address");
    config.port = bound_addr.port();
    let app = if simple {
        router(config.clone()).merge(simple_web::router(
            config.clone(),
            paths::user_directories().data,
        ))
    } else {
        router(config.clone())
    };
    tracing::info!("JAIne agent on http://{}", bound_addr);
    if let Some(command) = &config.modelm8_command {
        tracing::info!("modelM8 → stdio: {}", command.display());
    } else {
        tracing::info!("modelM8 → {}", config.modelm8_url);
    }
    let data_directory = if simple {
        paths::user_directories().data
    } else {
        None
    };
    if let Some(data) = &data_directory
        && let Err(error) = settings_store::write_agent_file(
            data,
            &format!("http://{bound_addr}"),
            &config.agent_token,
        )
    {
        tracing::warn!(%error, "could not tell the plugin where the agent is");
    }
    if simple {
        let url = format!("http://{bound_addr}/simple/#{}", config.agent_token);
        println!("Öppna JAIne: {url}");
        if open_browser && let Err(error) = platform::shell::open_browser(&url) {
            eprintln!("Kunde inte öppna webbläsaren: {error}. Använd länken ovan.");
        }
    } else {
        tracing::info!(
            "ollama → konfigurerad model={} useLlm={}",
            config.ollama_model,
            config.use_llm
        );
    }

    let copilot = config.copilot.clone();
    let result = axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            platform::shell::shutdown_signal(simple, stop_on_stdin_close).await;
            // Idle runtimes stop at once, not after the running requests.
            if let Some(copilot) = copilot {
                copilot.shut_down().await;
            }
        })
        .await;
    if let Some(data) = &data_directory {
        settings_store::remove_agent_file(data, &config.agent_token);
    }
    if let Some(copilot) = &config.copilot {
        copilot.shut_down().await;
    }
    if let Some(process) = &config.modelm8_process
        && let Err(error) = process.close().await
    {
        tracing::error!("{error}");
    }
    result.expect("serve");
}
