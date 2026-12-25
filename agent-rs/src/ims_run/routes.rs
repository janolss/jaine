//! HTTP surface of IMS runs: `/v1/ims/runs…`. The browser reads server projections and
//! sends commands; it never sets a state or grants a mandate.

// The handlers' helpers return the ready HTTP response as their error.
#![allow(clippy::result_large_err)]

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path as ApiPath, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Json, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::engine::{self, Engine};
use super::{Command, RunView, StoreError};
use crate::AppState;

fn respond(status: StatusCode, value: Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(value)).into_response()
}

fn authorized(headers: &HeaderMap, state: &AppState) -> bool {
    crate::auth_ok(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
        &state.config.agent_token,
    )
}

fn engine_for(state: &AppState) -> Result<Arc<Engine>, Response> {
    let Some(data) = state.project_data.as_deref() else {
        return Err(respond(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage unavailable"}),
        ));
    };
    let engine = engine::for_data(data).map_err(|error| {
        tracing::warn!(%error, "IMS run storage unavailable");
        respond(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Run storage unavailable"}),
        )
    })?;
    super::install(&state.config, Some(data));
    Ok(engine)
}

fn canonical_uuid(text: &str) -> Option<Uuid> {
    Uuid::parse_str(text)
        .ok()
        .filter(|id| id.to_string() == text)
}

/// The caller may see a run only while its project still exists.
async fn project_exists(state: &AppState, project_id: &str) -> Result<(), Response> {
    let (Some(data), Some(id)) = (state.project_data.clone(), canonical_uuid(project_id)) else {
        return Err(respond(
            StatusCode::NOT_FOUND,
            json!({"error": "Project not found"}),
        ));
    };
    match tokio::task::spawn_blocking(move || crate::projects::lookup(&data, id)).await {
        Ok(crate::projects::ProjectLookup::Found) => Ok(()),
        Ok(crate::projects::ProjectLookup::NotFound) => Err(respond(
            StatusCode::NOT_FOUND,
            json!({"error": "Project not found"}),
        )),
        _ => Err(respond(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage failed"}),
        )),
    }
}

fn error_response(error: StoreError, current: Option<RunView>) -> Response {
    match error {
        StoreError::NotFound => respond(StatusCode::NOT_FOUND, json!({"error": "Run not found"})),
        StoreError::Stale => respond(
            StatusCode::CONFLICT,
            json!({"error": "stale", "message": "Körningen har ändrats. Ladda om.", "run": current}),
        ),
        StoreError::KeyReused => respond(
            StatusCode::UNPROCESSABLE_ENTITY,
            json!({"error": "idempotency-key-reused"}),
        ),
        StoreError::Invalid(why) => respond(StatusCode::BAD_REQUEST, json!({"error": why})),
        StoreError::Reserved(_) => respond(
            StatusCode::CONFLICT,
            json!({"error": "repository-reserved", "message": "Repot används av en annan körning."}),
        ),
        StoreError::Storage(why) => {
            tracing::warn!(error = %why, "IMS run storage failed");
            respond(
                StatusCode::SERVICE_UNAVAILABLE,
                json!({"error": "Run storage failed"}),
            )
        }
    }
}

/// Loads a run and checks that its project is still there.
async fn visible_run(
    state: &AppState,
    engine: &Arc<Engine>,
    run_id: &str,
) -> Result<RunView, Response> {
    if canonical_uuid(run_id).is_none() {
        return Err(respond(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid run ID"}),
        ));
    }
    let store = engine.store.clone();
    let id = run_id.to_owned();
    let view = tokio::task::spawn_blocking(move || store.view(&id))
        .await
        .map_err(|_| {
            respond(
                StatusCode::SERVICE_UNAVAILABLE,
                json!({"error": "Run storage failed"}),
            )
        })?
        .map_err(|error| error_response(error, None))?
        .ok_or_else(|| error_response(StoreError::NotFound, None))?;
    project_exists(state, &view.project_id).await?;
    Ok(view)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CreateBody {
    new_repository_name: Option<String>,
    project_id: String,
    idempotency_key: String,
    source_manifest_id: String,
    #[serde(default)]
    instruction_version: Option<String>,
    provider: String,
    model: String,
    #[serde(default)]
    reasoning_effort: Option<String>,
    #[serde(default)]
    reasoning_by_phase: std::collections::BTreeMap<String, String>,
}

/// Identifies the embedded IMS work plan used by new runs.
fn default_instruction_version() -> String {
    "ims-plan-v3".into()
}

/// Why a per-phase reasoning table cannot be used, if it cannot.
fn invalid_phase_levels(levels: &std::collections::BTreeMap<String, String>) -> Option<String> {
    levels.iter().find_map(|(role, level)| {
        if !super::REASONING_ROLES.contains(&role.as_str()) {
            Some(format!(
                "Unknown reasoningByPhase key {role}; use one of {}",
                super::REASONING_ROLES.join(", ")
            ))
        } else if !crate::chat::valid_reasoning_effort(level) {
            Some(format!("Invalid reasoningByPhase level for {role}"))
        } else {
            None
        }
    })
}

pub(crate) async fn create(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !authorized(&headers, &state) {
        return respond(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let Ok(body) = serde_json::from_slice::<CreateBody>(&body) else {
        return respond(StatusCode::BAD_REQUEST, json!({"error": "Invalid request"}));
    };
    if crate::provider::registered_provider(&body.provider)
        .is_none_or(|provider| !provider.enabled(&state.config) || !provider.visible(&state.config))
    {
        return respond(
            StatusCode::BAD_REQUEST,
            json!({"error": "Unknown provider"}),
        );
    }
    if body
        .reasoning_effort
        .as_deref()
        .is_some_and(|effort| !crate::chat::valid_reasoning_effort(effort))
    {
        return respond(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid reasoningEffort"}),
        );
    }
    if let Some(why) = invalid_phase_levels(&body.reasoning_by_phase) {
        return respond(StatusCode::BAD_REQUEST, json!({"error": why}));
    }
    if canonical_uuid(&body.source_manifest_id).is_none() {
        return respond(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid sourceManifestId"}),
        );
    }
    let engine = match engine_for(&state) {
        Ok(engine) => engine,
        Err(response) => return response,
    };
    if let Err(response) = project_exists(&state, &body.project_id).await {
        return response;
    }
    let store = engine.store.clone();
    let instruction = body
        .instruction_version
        .unwrap_or_else(default_instruction_version);
    if instruction != "ims-plan-v3" {
        return respond(
            StatusCode::BAD_REQUEST,
            json!({"error": "Unknown IMS instruction version"}),
        );
    }
    let created = tokio::task::spawn_blocking(move || {
        let agent = super::AgentChoice {
            provider: body.provider,
            model: body.model,
            reasoning_effort: body.reasoning_effort,
            reasoning_by_phase: body.reasoning_by_phase,
        };
        store.create_run_with_target(
            &body.project_id,
            &body.idempotency_key,
            &body.source_manifest_id,
            &instruction,
            &agent,
            body.new_repository_name.as_deref(),
        )
    })
    .await;
    match created {
        Ok(Ok((view, true))) => {
            engine.dispatch(&view.run_id);
            respond(
                StatusCode::CREATED,
                json!(
                    engine
                        .store
                        .view(&view.run_id)
                        .ok()
                        .flatten()
                        .unwrap_or(view)
                ),
            )
        }
        Ok(Ok((view, false))) => respond(StatusCode::OK, json!(view)),
        Ok(Err(error)) => error_response(error, None),
        Err(_) => respond(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Run storage failed"}),
        ),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ListQuery {
    project_id: String,
    limit: Option<usize>,
    before: Option<String>,
}

pub(crate) async fn list(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(query): Query<ListQuery>,
) -> Response {
    if !authorized(&headers, &state) {
        return respond(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let engine = match engine_for(&state) {
        Ok(engine) => engine,
        Err(response) => return response,
    };
    if let Err(response) = project_exists(&state, &query.project_id).await {
        return response;
    }
    let store = engine.store.clone();
    let before = if let Some(cursor) = query.before {
        let Some((at, id)) = cursor
            .split_once(':')
            .and_then(|(at, id)| Some((at.parse::<i64>().ok()?, id)))
            .filter(|(_, id)| !id.is_empty() && id.len() <= 128 && query.limit.is_some())
        else {
            return respond(StatusCode::BAD_REQUEST, json!({"error":"Invalid cursor"}));
        };
        Some((at, id.to_owned()))
    } else {
        None
    };
    match tokio::task::spawn_blocking(move || match query.limit {
        Some(limit) => store.summaries(&query.project_id, before, limit.clamp(1, 100)),
        None => store
            .list(&query.project_id)
            .map(|runs| json!({"runs":runs})),
    })
    .await
    {
        Ok(Ok(page)) => respond(StatusCode::OK, page),
        Ok(Err(error)) => error_response(error, None),
        Err(_) => respond(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Run storage failed"}),
        ),
    }
}

pub(crate) async fn get(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath(run_id): ApiPath<String>,
) -> Response {
    if !authorized(&headers, &state) {
        return respond(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let engine = match engine_for(&state) {
        Ok(engine) => engine,
        Err(response) => return response,
    };
    match visible_run(&state, &engine, &run_id).await {
        Ok(view) => respond(StatusCode::OK, json!(view)),
        Err(response) => response,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Redo {
    /// The user has seen what is removed and wants it.
    confirm: bool,
    #[serde(default)]
    keep_read: bool,
    #[serde(default)]
    name: Option<String>,
}

/// What a step was approved on, and what running it again would remove.
pub(crate) async fn phase(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath((run_id, phase)): ApiPath<(String, String)>,
) -> Response {
    if !authorized(&headers, &state) {
        return respond(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let engine = match engine_for(&state) {
        Ok(engine) => engine,
        Err(response) => return response,
    };
    if let Err(response) = visible_run(&state, &engine, &run_id).await {
        return response;
    }
    match engine.store.phase_record(&run_id, &phase) {
        Ok(record) => respond(StatusCode::OK, json!(record)),
        Err(error) => error_response(error, None),
    }
}

/// Runs a step, and the steps after it, again.
pub(crate) async fn redo(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath((run_id, phase)): ApiPath<(String, String)>,
    body: Bytes,
) -> Response {
    if !authorized(&headers, &state) {
        return respond(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let Ok(redo) = serde_json::from_slice::<Redo>(&body) else {
        return respond(StatusCode::BAD_REQUEST, json!({"error": "Invalid request"}));
    };
    if !redo.confirm {
        return respond(StatusCode::BAD_REQUEST, json!({"error": "Not confirmed"}));
    }
    let engine = match engine_for(&state) {
        Ok(engine) => engine,
        Err(response) => return response,
    };
    if let Err(response) = visible_run(&state, &engine, &run_id).await {
        return response;
    }
    let started = if phase == "preparation" {
        engine
            .store
            .redo_from_start(&run_id, redo.name.as_deref(), redo.keep_read)
    } else {
        engine.store.redo(&run_id, &phase).map(|()| run_id.clone())
    };
    match started {
        Ok(started) => {
            engine.dispatch(&started);
            respond(StatusCode::OK, json!({"runId": started}))
        }
        Err(error) => error_response(error, None),
    }
}

/// Totals and times for a run.
pub(crate) async fn statistics(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath(run_id): ApiPath<String>,
) -> Response {
    if !authorized(&headers, &state) {
        return respond(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let engine = match engine_for(&state) {
        Ok(engine) => engine,
        Err(response) => return response,
    };
    if let Err(response) = visible_run(&state, &engine, &run_id).await {
        return response;
    }
    let store = engine.store.clone();
    match tokio::task::spawn_blocking(move || store.statistics(&run_id)).await {
        Ok(Ok(statistics)) => respond(StatusCode::OK, statistics),
        Ok(Err(error)) => error_response(error, None),
        Err(_) => respond(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Run storage failed"}),
        ),
    }
}

/// What the delivery review would be refused for now, all at once, without asking for one.
pub(crate) async fn delivery_check(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath(run_id): ApiPath<String>,
) -> Response {
    if !authorized(&headers, &state) {
        return respond(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let engine = match engine_for(&state) {
        Ok(engine) => engine,
        Err(response) => return response,
    };
    if let Err(response) = visible_run(&state, &engine, &run_id).await {
        return response;
    }
    match engine.store.delivery_check(&run_id) {
        Ok(check) => respond(StatusCode::OK, check),
        Err(error) => error_response(error, None),
    }
}

#[derive(Deserialize)]
pub(crate) struct EventsQuery {
    #[serde(default)]
    after: i64,
    #[serde(default)]
    limit: Option<i64>,
}

pub(crate) async fn events(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath(run_id): ApiPath<String>,
    Query(query): Query<EventsQuery>,
) -> Response {
    if !authorized(&headers, &state) {
        return respond(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let engine = match engine_for(&state) {
        Ok(engine) => engine,
        Err(response) => return response,
    };
    if let Err(response) = visible_run(&state, &engine, &run_id).await {
        return response;
    }
    let store = engine.store.clone();
    let limit = query.limit.unwrap_or(200);
    match tokio::task::spawn_blocking(move || store.events_after(&run_id, query.after, limit)).await
    {
        Ok(Ok(page)) => respond(StatusCode::OK, json!(page)),
        Ok(Err(error)) => error_response(error, None),
        Err(_) => respond(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Run storage failed"}),
        ),
    }
}

pub(crate) async fn command(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath(run_id): ApiPath<String>,
    body: Bytes,
) -> Response {
    if !authorized(&headers, &state) {
        return respond(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let Ok(command) = serde_json::from_slice::<Command>(&body) else {
        return respond(StatusCode::BAD_REQUEST, json!({"error": "Invalid command"}));
    };
    let engine = match engine_for(&state) {
        Ok(engine) => engine,
        Err(response) => return response,
    };
    if let Err(response) = visible_run(&state, &engine, &run_id).await {
        return response;
    }
    let store = engine.store.clone();
    let id = run_id.clone();
    let applied = tokio::task::spawn_blocking(move || store.command(&id, &command)).await;
    match applied {
        Ok(Ok(outcome)) => {
            if !outcome.deduplicated {
                engine.dispatch(&run_id);
                if let Some(forked) = &outcome.forked {
                    engine.dispatch(&forked.run_id);
                }
            }
            let run = engine
                .store
                .view(&run_id)
                .ok()
                .flatten()
                .unwrap_or(outcome.run);
            let forked = outcome
                .forked
                .and_then(|forked| engine.store.view(&forked.run_id).ok().flatten());
            respond(
                StatusCode::OK,
                json!({"run": run, "forkedRun": forked, "deduplicated": outcome.deduplicated}),
            )
        }
        Ok(Err(error)) => {
            let current = if matches!(error, StoreError::Stale) {
                engine.store.view(&run_id).ok().flatten()
            } else {
                None
            };
            error_response(error, current)
        }
        Err(_) => respond(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Run storage failed"}),
        ),
    }
}

pub(crate) async fn artifact(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath((run_id, artifact_id)): ApiPath<(String, String)>,
) -> Response {
    if !authorized(&headers, &state) {
        return respond(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let engine = match engine_for(&state) {
        Ok(engine) => engine,
        Err(response) => return response,
    };
    if let Err(response) = visible_run(&state, &engine, &run_id).await {
        return response;
    }
    let store = engine.store.clone();
    match tokio::task::spawn_blocking(move || {
        let details = store.current_source_details(&run_id, &artifact_id)?;
        store
            .artifact(&run_id, &artifact_id)
            .map(|result| result.map(|(meta, content, sources)| (meta, content, sources, details)))
    })
    .await
    {
        Ok(Ok(Some((meta, content, sources, details)))) => respond(
            StatusCode::OK,
            json!({"artifact": meta, "content": content, "sourceRefs": sources,"currentSourceCoverage":details}),
        ),
        Ok(Ok(None)) => respond(
            StatusCode::NOT_FOUND,
            json!({"error": "Artifact not found"}),
        ),
        Ok(Err(error)) => error_response(error, None),
        Err(_) => respond(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Run storage failed"}),
        ),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MessageBody {
    idempotency_key: String,
    text: String,
}

/// Free chat with the run. It is not a command: it never approves, stops or widens anything.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReasoningBody {
    #[serde(default)]
    reasoning_effort: Option<String>,
    #[serde(default)]
    reasoning_by_phase: std::collections::BTreeMap<String, String>,
    /// Another model of the same provider; absent keeps the model.
    #[serde(default)]
    model: Option<String>,
}

/// Changes the reasoning levels of a run; the body replaces both settings.
pub(crate) async fn reasoning(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath(run_id): ApiPath<String>,
    body: Bytes,
) -> Response {
    if !authorized(&headers, &state) {
        return respond(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let Ok(body) = serde_json::from_slice::<ReasoningBody>(&body) else {
        return respond(StatusCode::BAD_REQUEST, json!({"error": "Invalid request"}));
    };
    if body
        .reasoning_effort
        .as_deref()
        .is_some_and(|effort| !crate::chat::valid_reasoning_effort(effort))
    {
        return respond(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid reasoningEffort"}),
        );
    }
    if let Some(why) = invalid_phase_levels(&body.reasoning_by_phase) {
        return respond(StatusCode::BAD_REQUEST, json!({"error": why}));
    }
    let engine = match engine_for(&state) {
        Ok(engine) => engine,
        Err(response) => return response,
    };
    if let Err(response) = visible_run(&state, &engine, &run_id).await {
        return response;
    }
    let store = engine.store.clone();
    let id = run_id.clone();
    match tokio::task::spawn_blocking(move || {
        store.set_reasoning(
            &id,
            body.reasoning_effort,
            body.reasoning_by_phase,
            body.model,
        )
    })
    .await
    {
        Ok(Ok(())) => respond(
            StatusCode::OK,
            json!(engine.store.view(&run_id).ok().flatten()),
        ),
        Ok(Err(error)) => error_response(error, None),
        Err(_) => respond(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Run storage failed"}),
        ),
    }
}

pub(crate) async fn message(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath(run_id): ApiPath<String>,
    body: Bytes,
) -> Response {
    if !authorized(&headers, &state) {
        return respond(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let Ok(body) = serde_json::from_slice::<MessageBody>(&body) else {
        return respond(StatusCode::BAD_REQUEST, json!({"error": "Invalid message"}));
    };
    let engine = match engine_for(&state) {
        Ok(engine) => engine,
        Err(response) => return response,
    };
    if let Err(response) = visible_run(&state, &engine, &run_id).await {
        return response;
    }
    let store = engine.store.clone();
    let id = run_id.clone();
    match tokio::task::spawn_blocking(move || {
        store.post_message(&id, &body.idempotency_key, &body.text)
    })
    .await
    {
        Ok(Ok((event_seq, accepted))) => respond(
            StatusCode::OK,
            json!({"eventSeq": event_seq, "deduplicated": !accepted}),
        ),
        Ok(Err(error)) => error_response(error, None),
        Err(_) => respond(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Run storage failed"}),
        ),
    }
}
