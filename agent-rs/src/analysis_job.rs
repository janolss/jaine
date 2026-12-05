//! Server-side G1 analysis: reads every proposed process document and writes a process
//! card per process, without a browser being open.
//!
//! The job drives the agent's own handlers exactly as the browser does (a session per
//! document, bound to the project, run and the G1 phase), so the provider login, the
//! phase tool policy and the project binding all stay in force. Nothing is written to
//! 2c8, and a chat turn that asks for approval is never started (`interactiveApproval`
//! is off). Only server-held logins work: a credential supplied by the browser is not
//! kept, so it cannot be used after the page is gone.

use axum::{
    body::Bytes,
    extract::{Path as ApiPath, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Json, Response},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};
use uuid::Uuid;

use crate::{AppState, auth_ok, ims_workflow, projects};

const CHUNK_CHARS: usize = 5000;
const MAX_CHUNKS: usize = 4;
const MAX_CONSECUTIVE_ERRORS: usize = 3;

const CARD_INSTRUCTION: &str = "Bedöm först vad dokumentet är och skriv det på första raden: `Typ: <verksamhetsbeskrivning|krav|stöd|övrigt> — <motivering på en rad>`. \
Verksamhetsbeskrivning = beskriver hur arbetet går till (rutin, praktik, instruktion). Krav = standarder, lagar och andra krav som ska efterlevas men inte beskriver hur man arbetar. \
Stöd = mall, blankett, checklista. Övrigt = det som inte beskriver verksamhetens arbetssätt. Är typen något annat än verksamhetsbeskrivning: sluta där och skriv inget kort. \
Annars skriv processkortet för detta dokument på svenska, exakt i detta format direkt efter Typ-raden:\n\
Syfte: <en mening>\n\
Steg:\n1. <aktivitet i infinitiv + substantiv> — <roll, bara om dokumentet anger vem som utför steget>\n(alla steg i dokumentets ordning)\n\
Roller: <roll> = ansvarig/utförare/informeras (en per rad)\n\
Affärsobjekt in: <objekt>; <objekt>\nAffärsobjekt ut: <objekt>; <objekt>\n\
Vägval: <beslut → utfall> (om det finns)\n\
Stödjande dokument: <mallar/blanketter som nämns>\n\
Överlämning: <affärsobjekt> | <producerande process> | <konsumerande process> (en rad per överlämning, annars ingen)\n\
Öppna frågor: <det som dokumentet inte besvarar>\n\
Märk osäkra punkter med BEHÖVER BEKRÄFTAS. Hitta inte på något som inte står i texten.";

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct JobStatus {
    /// `idle` | `running` | `stopping` | `finished` | `stopped` | `failed`
    state: &'static str,
    done: usize,
    failed: usize,
    total: usize,
    current: Option<String>,
    message: Option<String>,
    provider: Option<String>,
    model: Option<String>,
}

struct Job {
    stop: AtomicBool,
    status: Mutex<JobStatus>,
}

fn jobs() -> &'static Mutex<HashMap<(Uuid, Uuid), Arc<Job>>> {
    static JOBS: OnceLock<Mutex<HashMap<(Uuid, Uuid), Arc<Job>>>> = OnceLock::new();
    JOBS.get_or_init(Default::default)
}

/// True while any analysis job of the project is running or stopping.
pub(crate) fn project_has_active_job(project_id: Uuid) -> bool {
    jobs().lock().unwrap_or_else(|e| e.into_inner()).iter().any(|((project, _), job)| {
        *project == project_id
            && job
                .status
                .lock()
                .map(|status| matches!(status.state, "running" | "stopping"))
                .unwrap_or(false)
    })
}

pub(crate) fn reply(status: StatusCode, value: Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(value)).into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct StartRequest {
    provider: String,
    model: String,
    repository_id: String,
    #[serde(default)]
    reasoning_effort: Option<String>,
}

pub(crate) fn canonical(value: &str) -> Option<Uuid> {
    Uuid::parse_str(value).ok().filter(|id| id.to_string() == value)
}

fn cards_name(run_id: Uuid) -> String {
    format!("G1-CARDS-{run_id}.json")
}

pub(crate) fn draft_name(run_id: Uuid) -> String {
    format!("G1-DRAFT-{run_id}.json")
}

async fn progress_from_artifacts(
    state: &AppState,
    project_id: Uuid,
    run_id: Uuid,
) -> (usize, usize, usize) {
    let Some(data) = state.project_data.clone() else { return (0, 0, 0) };
    let total = projects::read_artifact_text(data.clone(), project_id, draft_name(run_id))
        .await
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|draft| draft["processRegister"].as_array().map(Vec::len))
        .unwrap_or(0);
    let cards = projects::read_artifact_text(data, project_id, cards_name(run_id))
        .await
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str::<Map<String, Value>>(&text).ok())
        .unwrap_or_default();
    let count = |status: &str| cards.values().filter(|card| card["status"] == status).count();
    (count("done") + count("reclassified"), count("error"), total)
}

pub(crate) fn authorize(headers: &HeaderMap, state: &AppState) -> bool {
    auth_ok(
        headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()),
        &state.config.agent_token,
    )
}

pub(crate) fn ids(project: &str, run: &str) -> Option<(Uuid, Uuid)> {
    Some((canonical(project)?, canonical(run)?))
}

pub async fn status(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath((project, run)): ApiPath<(String, String)>,
) -> Response {
    if !authorize(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let Some((project_id, run_id)) = ids(&project, &run) else {
        return reply(StatusCode::BAD_REQUEST, json!({"error": "Invalid ID"}));
    };
    let live = jobs().lock().ok().and_then(|jobs| jobs.get(&(project_id, run_id)).cloned());
    if let Some(job) = live {
        let status = job.status.lock().map(|s| s.clone()).ok();
        if let Some(status) = status {
            return reply(StatusCode::OK, json!(status));
        }
    }
    let (done, failed, total) = progress_from_artifacts(&state, project_id, run_id).await;
    reply(
        StatusCode::OK,
        json!(JobStatus {
            state: "idle",
            done,
            failed,
            total,
            current: None,
            message: None,
            provider: None,
            model: None
        }),
    )
}

pub async fn stop(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath((project, run)): ApiPath<(String, String)>,
) -> Response {
    if !authorize(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let Some((project_id, run_id)) = ids(&project, &run) else {
        return reply(StatusCode::BAD_REQUEST, json!({"error": "Invalid ID"}));
    };
    let live = jobs().lock().ok().and_then(|jobs| jobs.get(&(project_id, run_id)).cloned());
    match live {
        Some(job) if job.status.lock().is_ok_and(|s| s.state == "running") => {
            job.stop.store(true, Ordering::SeqCst);
            if let Ok(mut status) = job.status.lock() {
                status.state = "stopping";
            }
            reply(StatusCode::ACCEPTED, json!({"state": "stopping"}))
        }
        _ => reply(StatusCode::OK, json!({"state": "idle"})),
    }
}

pub async fn start(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath((project, run)): ApiPath<(String, String)>,
    body: Bytes,
) -> Response {
    if !authorize(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let Some((project_id, run_id)) = ids(&project, &run) else {
        return reply(StatusCode::BAD_REQUEST, json!({"error": "Invalid ID"}));
    };
    let Ok(request) = serde_json::from_slice::<StartRequest>(&body) else {
        return reply(StatusCode::BAD_REQUEST, json!({"error": "Ange provider, modell och repository"}));
    };
    if canonical(&request.repository_id).is_none() {
        return reply(StatusCode::BAD_REQUEST, json!({"error": "Ogiltigt repository"}));
    }
    if request.provider == "copilot-chat-only" {
        return reply(
            StatusCode::BAD_REQUEST,
            json!({"error": "Välj Copilot 2c8 eller Ollama; den här varianten kan inte bindas till projekt"}),
        );
    }
    let Some(data) = state.project_data.clone() else {
        return reply(StatusCode::SERVICE_UNAVAILABLE, json!({"error": "Project storage unavailable"}));
    };
    match ims_workflow::run_is_in_g1(&data, project_id, run_id) {
        Some(true) => {}
        Some(false) => {
            return reply(StatusCode::CONFLICT, json!({"error": "Körningen är inte i G1"}));
        }
        None => return reply(StatusCode::NOT_FOUND, json!({"error": "Körningen finns inte"})),
    }
    let Some(draft) = projects::read_artifact_text(data.clone(), project_id, draft_name(run_id))
        .await
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
    else {
        return reply(
            StatusCode::CONFLICT,
            json!({"error": "Det finns inget mappbaserat utkast att analysera. Starta körningen från en mapp."}),
        );
    };
    let (_, _, total) = progress_from_artifacts(&state, project_id, run_id).await;
    let job = Arc::new(Job {
        stop: AtomicBool::new(false),
        status: Mutex::new(JobStatus {
            state: "running",
            done: 0,
            failed: 0,
            total,
            current: None,
            message: None,
            provider: Some(request.provider.clone()),
            model: Some(request.model.clone()),
        }),
    });
    {
        let Ok(mut registry) = jobs().lock() else {
            return reply(StatusCode::INTERNAL_SERVER_ERROR, json!({"error": "Jobbregistret är otillgängligt"}));
        };
        let busy = registry
            .get(&(project_id, run_id))
            .is_some_and(|existing| existing.status.lock().is_ok_and(|s| matches!(s.state, "running" | "stopping")));
        if busy {
            return reply(StatusCode::CONFLICT, json!({"error": "Analysen pågår redan"}));
        }
        registry.insert((project_id, run_id), job.clone());
    }
    let initial = job.status.lock().map(|s| s.clone()).ok();
    tokio::spawn(run_job(state.clone(), job, project_id, run_id, request, draft));
    reply(StatusCode::ACCEPTED, json!(initial))
}

fn set_status(job: &Job, update: impl FnOnce(&mut JobStatus)) {
    if let Ok(mut status) = job.status.lock() {
        update(&mut status);
    }
}

async fn run_job(
    state: Arc<AppState>,
    job: Arc<Job>,
    project_id: Uuid,
    run_id: Uuid,
    request: StartRequest,
    draft: Value,
) {
    let outcome = run_loop(&state, &job, project_id, run_id, &request, &draft).await;
    set_status(&job, |status| {
        status.current = None;
        match &outcome {
            Ok(()) if job.stop.load(Ordering::SeqCst) => status.state = "stopped",
            Ok(()) => status.state = "finished",
            Err(message) => {
                status.state = "failed";
                status.message = Some(message.clone());
            }
        }
    });
}

async fn run_loop(
    state: &Arc<AppState>,
    job: &Job,
    project_id: Uuid,
    run_id: Uuid,
    request: &StartRequest,
    draft: &Value,
) -> Result<(), String> {
    let data = state.project_data.clone().ok_or("Projektlagringen är inte tillgänglig")?;
    let entries = draft["processRegister"].as_array().ok_or("Utkastet saknar processregister")?;
    let mut cards: Map<String, Value> =
        projects::read_artifact_text(data.clone(), project_id, cards_name(run_id))
            .await?
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
    let mut sources: HashMap<String, String> = HashMap::new();
    let mut consecutive_errors = 0;
    let count = |cards: &Map<String, Value>, status: &str| {
        cards.values().filter(|card| card["status"] == status || (status == "done" && card["status"] == "reclassified")).count()
    };
    set_status(job, |status| {
        status.total = entries.len();
        status.done = count(&cards, "done");
        status.failed = count(&cards, "error");
    });
    for entry in entries {
        if job.stop.load(Ordering::SeqCst) {
            return Ok(());
        }
        let title = entry["title"].as_str().unwrap_or_default().to_owned();
        if cards.get(&title).is_some_and(|card| matches!(card["status"].as_str(), Some("done" | "reclassified"))) {
            continue;
        }
        set_status(job, |status| status.current = Some(title.clone()));
        let result = analyse_entry(state, &data, project_id, run_id, request, entry, &mut sources).await;
        match result {
            Ok(Reading::Card(card)) => {
                let mut stored = json!({"status": "done", "text": card});
                // The same reading designs the processes the pilot and later phases build from, so
                // they need not read the document again. A failed design leaves the card as it is.
                match design_document(state, &data, project_id, run_id, request, entry, &sources).await {
                    Ok(designed) => {
                        // The card as modelM8's own answer shows it; the free-text card above stays until the two are compared.
                        let shown: Vec<&str> = designed["processes"].as_array().into_iter().flatten().filter_map(|p| p["card"].as_str()).collect();
                        stored["modelm8Card"] = json!(shown.join("\n\n"));
                        stored["design"] = designed;
                    }
                    Err(message) => stored["designError"] = json!(message),
                }
                cards.insert(title.clone(), stored);
                consecutive_errors = 0;
            }
            Ok(Reading::Other { kind, reason }) => {
                // Reading showed that the document is not a description of the business: it
                // leaves the process register and is listed with its kind and why.
                cards.insert(title.clone(), json!({"status": "reclassified", "kind": kind, "reason": reason}));
                move_to_other_sources(&data, project_id, run_id, entry, &kind, &reason).await?;
                consecutive_errors = 0;
            }
            Err(message) => {
                cards.insert(title.clone(), json!({"status": "error", "text": message}));
                consecutive_errors += 1;
            }
        }
        projects::write_artifact_text(
            data.clone(),
            project_id,
            cards_name(run_id),
            Value::Object(cards.clone()).to_string(),
        )
        .await?;
        set_status(job, |status| {
            status.done = count(&cards, "done");
            status.failed = count(&cards, "error");
        });
        if consecutive_errors >= MAX_CONSECUTIVE_ERRORS {
            let last = cards[&title]["text"].as_str().unwrap_or_default().to_owned();
            return Err(format!("Stoppade efter tre fel i rad: {last}"));
        }
    }
    // What one document's process ends with and another's starts from is a handover; it is kept on
    // the producing card, next to the rows the free-text reading wrote.
    let rows = crate::catalog::handover_rows(&cards);
    for (title, card) in cards.iter_mut() {
        card["handoffRows"] = json!(rows.get(title).cloned().unwrap_or_default());
    }
    projects::write_artifact_text(data.clone(), project_id, cards_name(run_id), Value::Object(cards.clone()).to_string()).await?;
    // The names the designs use, once each, for the phases that build from them.
    projects::write_artifact_text(
        data.clone(), project_id, format!("G1-CATALOG-{run_id}.json"), crate::catalog::from_cards(&cards).to_string(),
    )
    .await?;
    Ok(())
}

/// Designs the detail processes of a document the way the pilot does, validated by modelM8.
/// The result is kept with the card: the language it is written in and every process block.
async fn design_document(
    state: &Arc<AppState>,
    data: &std::path::Path,
    project_id: Uuid,
    run_id: Uuid,
    request: &StartRequest,
    entry: &Value,
    sources: &HashMap<String, String>,
) -> Result<Value, String> {
    let title = entry["title"].as_str().unwrap_or_default();
    let file = entry["file"].as_str().unwrap_or_default();
    let text = sources.get(entry["sourceId"].as_str().unwrap_or_default()).map(|b| document_text(b, file)).unwrap_or_default();
    if text.trim().is_empty() {
        return Err("Dokumentet saknar läsbar text.".into());
    }
    let session_id = crate::phase_job::open_session(
        state, project_id, run_id, &request.provider, &request.model, "g1", &request.repository_id,
    )
    .await?;
    let tools = crate::phase_job::Recorded {
        state, data: data.to_path_buf(), session_id, repository_id: request.repository_id.clone(),
    };
    use crate::g2_smoke::ModelTools;
    let languages = tools.call("list_languages", json!({"repositoryId": request.repository_id})).await?;
    let primary = crate::phase_job::primary_language(&languages).ok_or("Repositoryt saknar språk")?;
    let language = crate::phase_job::language_name(&languages, &primary);
    let ask = crate::process_design::Ask {
        state, provider: &request.provider, model: &request.model, repository_id: &request.repository_id,
        effort: request.reasoning_effort.as_deref(),
    };
    let made = crate::process_design::design(
        &tools,
        &ask,
        &mut crate::process_design::DesignArgs {
            entry_title: title, file, source_text: &text, card_hint: None, language_name: &language,
            hands_over: vec![], receives: vec![], only_handover: false, guidance: String::new(), corrections: String::new(),
        },
    )
    .await?;
    Ok(json!({
        "languageId": primary,
        "languageName": language,
        "methodVersion": crate::process_design::method_version(&tools).await,
        "processes": made.iter().map(|d| json!({
            "title": d.title, "purpose": d.purpose, "source": d.source, "text": d.text, "notes": d.notes,
            "card": crate::proposal_card::card(&d.purpose, &d.source, &d.proposal),
        })).collect::<Vec<_>>(),
    }))
}

/// What a reading of one document gave.
enum Reading {
    Card(String),
    Other { kind: String, reason: String },
}

/// Splits the `Typ:` line from the reply. A reply without it counts as a card, so that a model
/// which forgets the line does not take documents out of the register.
fn read_type(reply: &str) -> Reading {
    let reply = reply.trim();
    let mut lines = reply.lines();
    let first = lines.next().unwrap_or("").trim().trim_start_matches(['`', '*', '#', ' ']);
    let lower = first.to_lowercase();
    let Some(rest) = lower.strip_prefix("typ:") else { return Reading::Card(reply.to_owned()) };
    let value = first[first.len() - rest.len()..].trim().trim_end_matches('`');
    let (kind, reason) = value.split_once(" — ").or_else(|| value.split_once(" - ")).unwrap_or((value, ""));
    let kind = kind.trim().trim_matches(['`', '*']).to_lowercase();
    if kind.starts_with("verksamhet") || kind.starts_with("process") || kind.is_empty() {
        return Reading::Card(lines.collect::<Vec<_>>().join("\n").trim().to_owned());
    }
    let kind = if kind.starts_with("krav") {
        "krav"
    } else if kind.starts_with("stöd") || kind.starts_with("stod") {
        "stöd"
    } else {
        "övrigt"
    };
    Reading::Other { kind: kind.to_owned(), reason: reason.trim().to_owned() }
}

/// Moves a document from the process register to `otherSources` in the saved draft.
async fn move_to_other_sources(
    data: &std::path::Path,
    project_id: Uuid,
    run_id: Uuid,
    entry: &Value,
    kind: &str,
    reason: &str,
) -> Result<(), String> {
    let name = draft_name(run_id);
    let text = projects::read_artifact_text(data.to_path_buf(), project_id, name.clone())
        .await?
        .ok_or("Utkastet finns inte längre")?;
    let mut draft: Value = serde_json::from_str(&text).map_err(|_| "Utkastet är skadat")?;
    let file = entry["file"].as_str().unwrap_or_default();
    if let Some(register) = draft["processRegister"].as_array_mut() {
        register.retain(|item| item["file"].as_str() != Some(file));
    }
    if !draft["otherSources"].is_array() {
        draft["otherSources"] = json!([]);
    }
    if let Some(others) = draft["otherSources"].as_array_mut() {
        others.retain(|item| item["file"].as_str() != Some(file));
        others.push(json!({
            "file": file, "sourceId": entry["sourceId"], "kind": kind,
            "reason": if reason.is_empty() { "Bedömd vid genomläsningen." } else { reason },
            "decidedBy": "genomläsning",
        }));
    }
    projects::write_artifact_text(data.to_path_buf(), project_id, name, draft.to_string()).await
}

async fn analyse_entry(
    state: &Arc<AppState>,
    data: &std::path::Path,
    project_id: Uuid,
    run_id: Uuid,
    request: &StartRequest,
    entry: &Value,
    sources: &mut HashMap<String, String>,
) -> Result<Reading, String> {
    let source_id = entry["sourceId"].as_str().unwrap_or_default().to_owned();
    let file = entry["file"].as_str().unwrap_or_default();
    let title = entry["title"].as_str().unwrap_or_default();
    if !sources.contains_key(&source_id) {
        let uuid = canonical(&source_id).ok_or("Ogiltig källa i utkastet")?;
        let text = projects::read_chat_source(data.to_path_buf(), project_id, uuid)
            .await?
            .ok_or("Källan finns inte")?;
        sources.insert(source_id.clone(), text);
    }
    let text = document_text(&sources[&source_id], file);
    let (chunks, truncated) = chunks(&text);
    if chunks.is_empty() {
        return Err("Dokumentet saknar läsbar text.".into());
    }
    let session = open_session(state, project_id, run_id, request).await?;
    let header = format!("Dokument: {title} ({file})");
    let last = chunks.len() - 1;
    for (index, chunk) in chunks.iter().enumerate() {
        let message = if index < last {
            format!(
                "{header} — del {} av {}.\n\n{chunk}\n\nSvara endast med OK.",
                index + 1,
                chunks.len()
            )
        } else {
            let note = if truncated {
                "\nDokumentet är avkortat efter den här delen; nämn det under Öppna frågor."
            } else {
                ""
            };
            format!(
                "{header} — del {} av {}.\n\n{chunk}\n\n{CARD_INSTRUCTION}{note}",
                index + 1,
                chunks.len()
            )
        };
        let reply = chat_turn(state, &session, request, message).await?;
        if index == last {
            return Ok(read_type(&reply));
        }
    }
    Err("Dokumentet saknar läsbar text.".into())
}

pub(crate) fn document_text(bundle: &str, rel: &str) -> String {
    let marker = format!("===== FIL: {rel} =====\n");
    let Some(start) = bundle.find(&marker) else { return String::new() };
    let from = start + marker.len();
    let rest = &bundle[from..];
    let end = rest.find("\n\n===== FIL: ").unwrap_or(rest.len());
    rest[..end].to_owned()
}

fn chunks(text: &str) -> (Vec<String>, bool) {
    let mut out = Vec::new();
    let mut rest: &str = text.trim();
    while !rest.is_empty() && out.len() < MAX_CHUNKS {
        let chars: Vec<(usize, char)> = rest.char_indices().collect();
        if chars.len() <= CHUNK_CHARS {
            out.push(rest.to_owned());
            rest = "";
            break;
        }
        let limit = chars[CHUNK_CHARS].0;
        let cut = rest[..limit]
            .rfind('\n')
            .filter(|at| *at > limit / 2)
            .unwrap_or(limit);
        out.push(rest[..cut].to_owned());
        rest = rest[cut..].trim();
    }
    (out, !rest.is_empty())
}

pub(crate) fn internal_headers(state: &AppState) -> HeaderMap {
    let mut headers = HeaderMap::new();
    if let Ok(value) = HeaderValue::from_str(&format!("Bearer {}", state.config.agent_token)) {
        headers.insert(header::AUTHORIZATION, value);
    }
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    headers
}

pub(crate) async fn read_json(response: Response) -> (StatusCode, Value) {
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap_or_default();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

pub(crate) fn error_text(value: &Value, fallback: &str) -> String {
    value["error"].as_str().unwrap_or(fallback).to_owned()
}

async fn open_session(
    state: &Arc<AppState>,
    project_id: Uuid,
    run_id: Uuid,
    request: &StartRequest,
) -> Result<String, String> {
    let body = json!({
        "repositoryId": request.repository_id,
        "provider": request.provider,
        "model": request.model,
        "authMode": "server",
    });
    let response = crate::create_provider_session(
        State(state.clone()),
        internal_headers(state),
        Bytes::from(body.to_string()),
    )
    .await;
    let (status, value) = read_json(response).await;
    let session_id = match value["sessionId"].as_str() {
        Some(id) if status.is_success() => id.to_owned(),
        _ => return Err(format!("Sessionen kunde inte startas: {}", error_text(&value, "okänt fel"))),
    };
    let bind = json!({
        "sessionId": session_id,
        "projectId": project_id.to_string(),
        "runId": run_id.to_string(),
        "phase": "g1",
    });
    let mut bind_request = axum::extract::Request::new(axum::body::Body::from(bind.to_string()));
    *bind_request.headers_mut() = internal_headers(state);
    let (status, value) = read_json(crate::bind_session_project(State(state.clone()), bind_request).await).await;
    if !status.is_success() {
        return Err(format!("Sessionen kunde inte bindas till körningen: {}", error_text(&value, "okänt fel")));
    }
    Ok(session_id)
}

async fn chat_turn(
    state: &Arc<AppState>,
    session_id: &str,
    request: &StartRequest,
    message: String,
) -> Result<String, String> {
    let mut body = json!({
        "sessionId": session_id,
        "message": message,
        "context": {"repositoryId": request.repository_id},
        "expectedProvider": request.provider,
        "interactiveApproval": false,
    });
    if let Some(effort) = &request.reasoning_effort {
        body["reasoningEffort"] = json!(effort);
    }
    let response = crate::chat_handler(
        State(state.clone()),
        internal_headers(state),
        Bytes::from(body.to_string()),
    )
    .await;
    let (status, value) = read_json(response).await;
    if let Some(error) = value["error"].as_str().filter(|e| !e.is_empty()) {
        return Err(error.to_owned());
    }
    if !status.is_success() {
        return Err(format!("Chatten svarade {status}"));
    }
    Ok(value["reply"].as_str().unwrap_or_default().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_is_cut_out_of_its_bundle() {
        let bundle = "\n\n===== FIL: A/one.docx =====\nFörsta\nraden\n\n===== FIL: A/two.docx =====\nAndra";
        assert_eq!(document_text(bundle, "A/one.docx"), "Första\nraden");
        assert_eq!(document_text(bundle, "A/two.docx"), "Andra");
        assert_eq!(document_text(bundle, "A/missing.docx"), "");
    }

    #[test]
    fn long_documents_are_split_on_lines_and_flagged_when_cut() {
        let text = "rad åäö\n".repeat(3000);
        let (parts, truncated) = chunks(&text);
        assert_eq!(parts.len(), MAX_CHUNKS);
        assert!(truncated);
        assert!(parts.iter().all(|part| part.chars().count() <= CHUNK_CHARS));
        let (parts, truncated) = chunks("kort");
        assert_eq!((parts.len(), truncated), (1, false));
        assert_eq!(chunks("   ").0.len(), 0);
    }

    #[test]
    fn the_type_line_decides_whether_a_document_becomes_a_card() {
        match read_type("Typ: krav — Standard som ska efterlevas") {
            Reading::Other { kind, reason } => assert_eq!((kind.as_str(), reason.as_str()), ("krav", "Standard som ska efterlevas")),
            Reading::Card(_) => panic!("a requirement is not a card"),
        }
        match read_type("Typ: verksamhetsbeskrivning — Rutin\nSyfte: Sälja") {
            Reading::Card(text) => assert_eq!(text, "Syfte: Sälja"),
            Reading::Other { .. } => panic!("a practice is a card"),
        }
        assert!(matches!(read_type("Syfte: utan typrad"), Reading::Card(_)));
    }
}
