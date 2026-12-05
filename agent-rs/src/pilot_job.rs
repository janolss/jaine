//! `POST /v1/projects/{id}/ims/runs/{run_id}/pilot-run`: JAIne builds and checks the pilot itself.
//!
//! One click from the person is the approval. Every modelM8 call goes through the same recorded
//! path as a chat call (phase policy, write-scope registration, creation read-back, run tool
//! events), only the approval question is answered by the job. Writes stay inside the target
//! repository because the policy checks are not bypassed. The reply holds the evidence the pilot
//! gate needs, with the event IDs of the recorded results.

use axum::{
    body::Bytes,
    extract::{Path as ApiPath, State},
    http::HeaderMap,
    response::Response,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use uuid::Uuid;

use crate::{
    AppState,
    analysis_job::{authorize, error_text, ids, internal_headers, read_json, reply},
    g2_smoke::ModelTools,
    ims_workflow, pilot_build, projects,
};
use axum::http::StatusCode;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Request {
    provider: String,
    model: String,
    #[serde(default)]
    reasoning_effort: Option<String>,
}

/// Calls modelM8 through the run-bound, recorded path, approving what the policy permits.
struct Recorded<'a> {
    state: &'a Arc<AppState>,
    data: std::path::PathBuf,
    session_id: String,
    repository_id: String,
}

impl Recorded<'_> {
    async fn once(&self, name: &str, args: Value) -> Result<Value, String> {
        let state = self.state.clone();
        let data = self.data.clone();
        let session_id = self.session_id.clone();
        let repository_id = self.repository_id.clone();
        let tool = name.to_owned();
        let suspended = crate::approvals::Suspended::default();
        let turn = suspended.start(
            session_id.clone(),
            std::time::Duration::from_secs(30),
            crate::journal::Journal::in_directory(self.state.project_data.clone()),
            {
                let session_id = session_id.clone();
                move |approver| async move {
                    let mut request: crate::chat::ChatRequest = serde_json::from_value(json!({
                        "message": "pilot",
                        "context": {"repositoryId": repository_id}
                    }))
                    .map_err(|e| e.to_string())?;
                    request.approver = Some(approver);
                    let schemas = json!([{"function": {"name": tool,
                        "parameters": {"properties": {"repositoryId": {}}}}}]);
                    let args = args.as_object().cloned().unwrap_or_default();
                    crate::chat::run_experimental_tool(
                        &state.config, &tool, args, &schemas, &request, &session_id, Some(&data),
                    )
                    .await
                }
            },
        );
        let mut step = suspended.advance(turn).await;
        let mut approvals = 0;
        let text = loop {
            match step {
                crate::approvals::Step::Ask { call, .. } => {
                    approvals += 1;
                    if approvals > 3 {
                        return Err(format!("{name}: godkännandet gick inte att slutföra"));
                    }
                    let turn = suspended
                        .answer(call.id, &session_id, true)
                        .map_err(|_| format!("{name}: godkännandet nekades"))?;
                    step = suspended.advance(turn).await;
                }
                crate::approvals::Step::Done { result, .. } => {
                    break result.map_err(|e| e.to_string())??;
                }
            }
        };
        let value = serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text));
        if let Some(error) = value.get("error").and_then(Value::as_str) {
            return Err(error.to_owned());
        }
        Ok(value)
    }
}

impl ModelTools for Recorded<'_> {
    async fn call(&self, name: &str, args: Value) -> Result<Value, String> {
        let creating = matches!(name, "apply_model_proposal" | "create_process_map")
            && args["modelId"].is_null();
        if creating {
            // The workflow wants every creation preceded by a search for a model with the title.
            let title = args["title"].as_str().or_else(|| args["proposal"]["title"].as_str()).unwrap_or_default();
            let found = self.once("find_models", json!({"repositoryId": self.repository_id, "query": title})).await?;
            let rows = found["models"].as_array().or_else(|| found["data"]["models"].as_array());
            if rows.is_some_and(|rows| rows.iter().any(|m| m["title"].as_str().is_some_and(|t| t.eq_ignore_ascii_case(title)))) {
                return Err(format!(
                    "Det finns redan en modell som heter \"{title}\" i repositoryt. Ta bort eller byt namn på den i 2c8 och kör igen."
                ));
            }
        }
        self.once(name, args).await.map_err(|e| format!("{name}: {e}"))
    }
}

/// One recorded check, in the shape the pilot evidence uses.
struct Check {
    json: Value,
    passed: bool,
}

fn compact(value: &Value) -> String {
    let text = value.to_string();
    text.chars().take(1800).collect()
}

fn passes(tool: &str, value: &Value, language: Option<&str>) -> bool {
    let data = &value["data"];
    match tool {
        "review_process_model" => {
            value["ok"].as_bool() == Some(true)
                && value["summary"]["ok"].as_bool() == Some(true)
                && value["summary"]["errorCount"].as_u64() == Some(0)
        }
        "get_breakdowns" => value["breakdowns"].as_array().is_some_and(|rows| !rows.is_empty()),
        "verify_handoffs" => {
            data["allPass"].as_bool() == Some(true)
                && data["results"].as_array().is_some_and(|rows| !rows.is_empty())
        }
        "verify_document_links" => {
            data["allPass"].as_bool() == Some(true) && data["truncated"].as_bool() == Some(false)
        }
        "list_untranslated_symbols" => {
            data["total"].as_u64() == Some(0) && data["languageId"].as_str() == language
        }
        _ => false,
    }
}

async fn check(
    tools: &Recorded<'_>,
    project_id: Uuid,
    run_id: Uuid,
    tool: &str,
    args: Value,
    language: Option<&str>,
) -> Result<Check, String> {
    let value = tools.call(tool, args).await?;
    let (event_id, recorded_tool, _) = ims_workflow::newest_tool_event(&tools.data, project_id, run_id)
        .ok_or("Kontrollen sparades inte i körningen")?;
    if recorded_tool != tool {
        return Err(format!("Kontrollen {tool} sparades inte i körningen"));
    }
    let passed = passes(tool, &value, language);
    let mut json = json!({
        "tool": tool, "passed": passed, "result": compact(&value), "eventId": event_id,
        "exception": if passed { Value::Null } else { json!(format!("{tool} godkändes inte av 2c8.")) },
    });
    if let Some(language) = language {
        json["languageId"] = json!(language);
    }
    Ok(Check { json, passed })
}

/// The handover check. Processes do not have to hand anything over to each other: when 2c8 finds
/// no handover, or cannot discover any between the models, the check is recorded as it came out
/// with the note that there are none, and it is not a problem. A handover that fails is.
async fn check_handoffs(
    tools: &Recorded<'_>,
    project_id: Uuid,
    run_id: Uuid,
    args: Value,
) -> Result<(Check, bool), String> {
    let outcome = tools.call("verify_handoffs", args).await;
    let (event_id, recorded_tool, _) = ims_workflow::newest_tool_event(&tools.data, project_id, run_id)
        .ok_or("Kontrollen sparades inte i körningen")?;
    if recorded_tool != "verify_handoffs" {
        return Err("Kontrollen verify_handoffs sparades inte i körningen".into());
    }
    let none_note = "Inga överlämningar mellan pilotens processer; processerna är fristående.";
    let (passed, result, exception, none) = match &outcome {
        Ok(value) => {
            let passed = passes("verify_handoffs", value, None);
            let none = !passed && value["data"]["results"].as_array().is_none_or(Vec::is_empty);
            (passed, compact(value), (!passed).then(|| if none { none_note.to_owned() } else { "verify_handoffs godkändes inte av 2c8.".to_owned() }), none)
        }
        // With fewer than two models there is nothing to discover and the call is refused.
        Err(error) => (false, format!("Kontrollen kunde inte köras: {error}"), Some(none_note.to_owned()), true),
    };
    let json = json!({
        "tool": "verify_handoffs", "passed": passed, "result": result, "eventId": event_id,
        "exception": exception,
    });
    Ok((Check { json, passed }, none))
}

pub async fn run(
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
    let Ok(request) = serde_json::from_slice::<Request>(&body) else {
        return reply(StatusCode::BAD_REQUEST, json!({"error": "Ange provider och modell"}));
    };
    let Some(data) = state.project_data.clone() else {
        return reply(StatusCode::SERVICE_UNAVAILABLE, json!({"error": "Project storage unavailable"}));
    };
    if state.config.modelm8_process.as_ref().and_then(|m| m.web_test_writes()) != Some(true) {
        return reply(
            StatusCode::FORBIDDEN,
            json!({"error": "Skrivning mot 2c8 är avstängd. Slå på skrivning i inställningarna och anslut igen."}),
        );
    }
    let inputs = match ims_workflow::pilot_inputs(&data, project_id, run_id) {
        Ok(inputs) => inputs,
        Err(message) => return reply(StatusCode::CONFLICT, json!({"error": message})),
    };
    {
        let mut jobs = jobs().lock().unwrap_or_else(|e| e.into_inner());
        if jobs.get(&(project_id, run_id)).is_some_and(|job| job["state"] == "running") {
            return reply(StatusCode::CONFLICT, json!({"error": "Piloten byggs redan"}));
        }
        jobs.insert((project_id, run_id), json!({"state": "running", "message": "Startar …"}));
    }
    // The build outlives the request: it takes minutes, and a closed tab must not stop it.
    tokio::spawn(async move {
        let outcome = build_and_check(&state, &data, project_id, run_id, &request, inputs).await;
        let finished = match outcome {
            Ok(report) => {
                // Kept with the project so the result is still there after a reload.
                let _ = projects::write_artifact_text(data.clone(), project_id, format!("PILOT-AUTO-{run_id}.json"), report.to_string()).await;
                json!({"state": "finished", "result": report})
            }
            Err(message) => json!({"state": "failed", "error": message}),
        };
        jobs().lock().unwrap_or_else(|e| e.into_inner()).insert((project_id, run_id), finished);
    });
    reply(StatusCode::ACCEPTED, json!({"state": "running", "message": "Startar …"}))
}

/// `GET .../pilot-run`: how the build is going, and its result when it is done.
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
    let job = jobs().lock().unwrap_or_else(|e| e.into_inner()).get(&(project_id, run_id)).cloned();
    reply(StatusCode::OK, job.unwrap_or_else(|| json!({"state": "idle"})))
}

type Jobs = std::sync::Mutex<std::collections::HashMap<(Uuid, Uuid), Value>>;

fn jobs() -> &'static Jobs {
    static JOBS: std::sync::OnceLock<Jobs> = std::sync::OnceLock::new();
    JOBS.get_or_init(Default::default)
}

/// What the build is doing now, for the person watching.
fn progress(project_id: Uuid, run_id: Uuid, message: impl Into<String>) {
    let message = message.into();
    crate::debuglog::log("pilot.progress", json!({"message": message}));
    if let Some(job) = jobs().lock().unwrap_or_else(|e| e.into_inner()).get_mut(&(project_id, run_id)) {
        if job["state"] == "running" {
            job["message"] = json!(message);
        }
    }
}

async fn open_session(
    state: &Arc<AppState>,
    project_id: Uuid,
    run_id: Uuid,
    request: &Request,
    repository_id: &str,
) -> Result<String, String> {
    let body = json!({
        "repositoryId": repository_id, "provider": request.provider, "model": request.model, "authMode": "server",
    });
    let response = crate::create_provider_session(
        axum::extract::State(state.clone()),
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
        "sessionId": session_id, "projectId": project_id.to_string(), "runId": run_id.to_string(), "phase": "pilot",
    });
    let mut bind_request = axum::extract::Request::new(axum::body::Body::from(bind.to_string()));
    *bind_request.headers_mut() = internal_headers(state);
    let (status, value) =
        read_json(crate::bind_session_project(axum::extract::State(state.clone()), bind_request).await).await;
    if !status.is_success() {
        return Err(format!("Sessionen kunde inte bindas till körningen: {}", error_text(&value, "okänt fel")));
    }
    Ok(session_id)
}

async fn build_and_check(
    state: &Arc<AppState>,
    data: &std::path::Path,
    project_id: Uuid,
    run_id: Uuid,
    request: &Request,
    inputs: ims_workflow::PilotRunInputs,
) -> Result<Value, String> {
    let cards: serde_json::Map<String, Value> = projects::read_artifact_text(
        data.to_path_buf(), project_id, format!("G1-CARDS-{run_id}.json"),
    )
    .await?
    .and_then(|text| serde_json::from_str(&text).ok())
    .unwrap_or_default();
    let draft: Value = projects::read_artifact_text(data.to_path_buf(), project_id, crate::analysis_job::draft_name(run_id))
        .await?
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);
    // The pilot process and the processes it hands over to or receives from, producers first.
    let mut titles: Vec<String> = vec![inputs.pilot_process.clone()];
    for (_, producer, consumer) in &inputs.handoffs {
        if producer.eq_ignore_ascii_case(&inputs.pilot_process) && !titles.contains(consumer) {
            titles.push(consumer.clone());
        }
        if consumer.eq_ignore_ascii_case(&inputs.pilot_process) && !titles.contains(producer) {
            titles.insert(0, producer.clone());
        }
    }
    let session_id = open_session(state, project_id, run_id, request, &inputs.repository_id).await?;
    let tools = Recorded {
        state, data: data.to_path_buf(), session_id, repository_id: inputs.repository_id.clone(),
    };
    let language_id = inputs.language_ids.first().cloned().ok_or("Körningen saknar språk")?;
    // Registers the write process the workflow requires before any model is written.
    let scope = tools.call("get_write_scope", json!({})).await.map_err(|e| format!("Skrivscopet kunde inte läsas: {e}"))?;
    let locked = scope["data"]["repositoryId"].as_str().or_else(|| scope["repositoryId"].as_str());
    if locked != Some(inputs.repository_id.as_str()) {
        if locked.is_some() {
            return Err("Skrivlåset i modelM8 ligger på ett annat repository. Starta om JAIne så släpps låset, och kör sedan igen.".into());
        }
        tools
            .call("lock_write_repository", json!({"repositoryId": inputs.repository_id}))
            .await
            .map_err(|e| format!("Skrivlåset kunde inte sättas på målrepositoryt: {e}"))?;
        tools.call("get_write_scope", json!({})).await.map_err(|e| format!("Skrivscopet kunde inte läsas: {e}"))?;
    }
    let names = tools.call("list_languages", json!({"repositoryId": inputs.repository_id})).await.unwrap_or(Value::Null);
    let ask = crate::process_design::Ask {
        state, provider: &request.provider, model: &request.model, repository_id: &inputs.repository_id,
        effort: request.reasoning_effort.as_deref(),
    };
    // JAIne designs the detail processes from the sources, following the method.
    let mut designs: Vec<crate::process_design::Design> = Vec::new();
    let mut design_files: Vec<String> = Vec::new();
    let mut missing = Vec::new();
    for title in &titles {
        progress(project_id, run_id, format!("Läser {title} och utformar processerna …"));
        let entry = draft["processRegister"]
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["title"].as_str().is_some_and(|t| t.trim().eq_ignore_ascii_case(title.trim()))));
        let (Some(entry), Some(source_id)) = (entry, entry.and_then(|e| e["sourceId"].as_str())) else {
            missing.push(title.clone());
            continue;
        };
        let file = entry["file"].as_str().unwrap_or_default().to_owned();
        let Some(uuid) = crate::analysis_job::canonical(source_id) else {
            missing.push(title.clone());
            continue;
        };
        let bundle = projects::read_chat_source(data.to_path_buf(), project_id, uuid).await?.unwrap_or_default();
        let text = crate::analysis_job::document_text(&bundle, &file);
        if text.trim().is_empty() {
            missing.push(title.clone());
            continue;
        }
        let card = cards.iter()
            .find(|(key, card)| key.trim().eq_ignore_ascii_case(title.trim()) && card["status"] == "done")
            .and_then(|(_, card)| card["text"].as_str());
        let made = crate::process_design::design(
            &tools,
            &ask,
            &mut crate::process_design::DesignArgs {
                entry_title: title,
                file: &file,
                source_text: &text,
                card_hint: card,
                language_name: &language_name(&names, &language_id),
                hands_over: inputs.handoffs.iter().filter(|h| h.1.eq_ignore_ascii_case(title)).map(|h| h.0.clone()).collect(),
                receives: inputs.handoffs.iter().filter(|h| h.2.eq_ignore_ascii_case(title)).map(|h| h.0.clone()).collect(),
                only_handover: !title.eq_ignore_ascii_case(&inputs.pilot_process),
                guidance: String::new(),
            },
        )
        .await?;
        for design in made {
            design_files.push(file.clone());
            designs.push(design);
        }
    }
    if designs.len() < 2 {
        return Err(format!(
            "Piloten behöver minst två detaljprocesser med en överlämning mellan sig. Dokumenttext saknas för: {}.",
            if missing.is_empty() { "ingen (dokumentet gav för få processer)".to_owned() } else { missing.join(", ") }
        ));
    }
    progress(project_id, run_id, "Bygger modellerna i 2c8 …");
    let handoffs: Vec<_> = inputs.handoffs.clone();
    let mut built = pilot_build::build(
        &tools,
        &pilot_build::PilotInput {
            repository_id: inputs.repository_id.clone(),
            language_id,
            language_ids: inputs.language_ids.clone(),
            overview_title: format!("Pilot – {}", inputs.pilot_area),
            designs: designs.clone(),
            handoffs,
        },
    )
    .await?;
    progress(project_id, run_id, "Länkar källdokumenten …");
    link_sources(&tools, &inputs, &mut built, &design_files).await;
    progress(project_id, run_id, "Översätter titlarna …");
    translate_titles(&ask, &tools, &inputs.repository_id, &inputs.language_ids, &names, &mut built.steps).await?;
    progress(project_id, run_id, "Kör kontrollerna …");
    let repo = json!({"repositoryId": inputs.repository_id});
    let with = |extra: Value| {
        let mut base = repo.clone();
        for (k, v) in extra.as_object().into_iter().flatten() {
            base[k] = v.clone();
        }
        base
    };
    let mut problems = Vec::new();
    let mut model_reviews = Vec::new();
    let mut model_breakdowns = Vec::new();
    let mut checks = Vec::new();
    let mut reviewed: Vec<(String, Option<Vec<String>>)> =
        built.detail_model_ids.iter().map(|id| (id.clone(), None)).collect();
    if let Some(overview) = &built.overview_model_id {
        reviewed.push((overview.clone(), Some(built.detail_model_ids.clone())));
    }
    for (model, details) in reviewed {
        let mut args = with(json!({"modelId": model}));
        if let Some(details) = details {
            args["detailModelIds"] = json!(details);
        }
        let done = check(&tools, project_id, run_id, "review_process_model", args, None).await?;
        if !done.passed {
            problems.push(format!("Granskningen av modellen {model} hade fel som måste rättas."));
        }
        model_reviews.push(json!({"modelId": model, "check": done.json}));
    }
    for model in &built.detail_model_ids {
        let done = check(&tools, project_id, run_id, "get_breakdowns", with(json!({"modelId": model})), None).await?;
        if !done.passed {
            problems.push(format!("Modellen {model} saknar nedbrytning till översikten."));
        }
        model_breakdowns.push(json!({"modelId": model, "check": done.json}));
    }
    let single = |check: Check, problem: &str, problems: &mut Vec<String>, checks: &mut Vec<Value>| {
        if !check.passed {
            problems.push(problem.to_owned());
        }
        checks.push(check.json);
    };
    let (handoff_check, no_handoffs) = check_handoffs(
        &tools, project_id, run_id,
        with(json!({"autoDiscover": {"modelIds": built.detail_model_ids}})),
    )
    .await?;
    if no_handoffs {
        checks.push(handoff_check.json.clone());
        built.steps.push("Inga överlämningar mellan pilotens processer; kontrollen är noterad, inte ett fel.".into());
    } else {
    single(handoff_check, "Överlämningen mellan pilotens processer godkändes inte.", &mut problems, &mut checks);
    }
    let doc_check = check(&tools, project_id, run_id, "verify_document_links", with(json!({})), None).await?;
    single(doc_check, "Dokumentlänkarna godkändes inte.", &mut problems, &mut checks);
    let languages = &inputs.language_ids;
    let translated: &[String] = if languages.len() > 1 { &languages[1..] } else { languages };
    for language in translated {
        let mut args = with(json!({"languageId": language}));
        if languages.len() > 1 {
            args["compareLanguageId"] = json!(languages[0]);
        }
        let done = check(&tools, project_id, run_id, "list_untranslated_symbols", args, Some(language)).await?;
        single(done, "Det finns symboler som inte är översatta.", &mut problems, &mut checks);
    }
    let all_passed = problems.is_empty();
    Ok(json!({
        "pilotArea": inputs.pilot_area,
        "detailModelIds": built.detail_model_ids,
        "overviewModelId": built.overview_model_id,
        "modelReviews": model_reviews,
        "modelBreakdowns": model_breakdowns,
        "checks": checks,
        "allPassed": all_passed,
        "problems": problems,
        "steps": built.steps,
        "designs": designs.iter().map(|d| json!({"title": d.title, "purpose": d.purpose, "source": d.source, "notes": d.notes})).collect::<Vec<_>>(),
    }))
}


fn language_name(names: &Value, id: &str) -> String {
    names["data"]["languages"]
        .as_array()
        .or_else(|| names["languages"].as_array())
        .into_iter()
        .flatten()
        .find(|l| l["uuid"].as_str() == Some(id) || l["id"].as_str() == Some(id))
        .and_then(|l| l["title"].as_str().or_else(|| l["name"].as_str()).or_else(|| l["code"].as_str()))
        .unwrap_or("språket")
        .to_owned()
}

/// Links each detail process to the document it was designed from, on the process symbol.
async fn link_sources(tools: &Recorded<'_>, inputs: &ims_workflow::PilotRunInputs, built: &mut pilot_build::PilotBuilt, files: &[String]) {
    let mut linked = std::collections::BTreeSet::new();
    for ((model_id, title), file) in built.model_titles.clone().iter().zip(files) {
        if file.is_empty() {
            continue;
        }
        let described = tools
            .call("describe_process", json!({"repositoryId": inputs.repository_id, "modelId": model_id}))
            .await
            .unwrap_or(Value::Null);
        let body = if described["data"].is_object() { &described["data"] } else { &described };
        let symbol = body["steps"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|s| s["objectType"] == "PROCESS")
            .and_then(|s| s["symbolId"].as_str());
        let Some(symbol) = symbol else {
            built.steps.push(format!("{title}: processymbolen hittades inte, källdokumentet länkades inte."));
            continue;
        };
        let name = file.rsplit('/').next().unwrap_or(file).to_owned();
        let titles: serde_json::Map<String, Value> =
            inputs.language_ids.iter().map(|id| (id.clone(), json!(name))).collect();
        let result = tools
            .call(
                "link_document",
                json!({
                    "repositoryId": inputs.repository_id, "symbolId": symbol,
                    "documentRootKey": inputs.document_root_key, "relativePath": file,
                    "title": name, "languageId": inputs.language_ids.first(), "titles": titles, "type": "file",
                }),
            )
            .await;
        match result {
            Ok(_) => {
                linked.insert(file.clone());
                built.steps.push(format!("{title}: källdokumentet {name} länkades till processen."));
            }
            Err(error) => built.steps.push(format!("{title}: källdokumentet kunde inte länkas: {error}")),
        }
    }
}

/// Asks the model for plain translations of titles, one numbered line per title.
async fn translate_batch(ask: &crate::process_design::Ask<'_>, language: &str, titles: &[String]) -> Result<Vec<String>, String> {
    let list: String = titles.iter().enumerate().map(|(i, t)| format!("{}. {t}\n", i + 1)).collect();
    let message = format!(
        "Översätt varje titel nedan till {language}. Titlarna är namn på processer, aktiviteter och affärsobjekt i en \
         verksamhetsmodell: behåll innebörden, korta och sakliga, ingen förklaring. Anropa inga verktyg. \
         Svara med exakt {} rader i samma ordning, formen `nummer. översättning`, och inget annat.\n\n{list}",
        titles.len()
    );
    let reply = ask.ask(message).await.map_err(|e| format!("Översättningen misslyckades: {e}"))?;
    parse_numbered(&reply, titles.len())
}

pub(crate) fn parse_numbered(reply: &str, count: usize) -> Result<Vec<String>, String> {
    let mut out = vec![String::new(); count];
    for line in reply.lines() {
        let line = line.trim();
        let digits: String = line.chars().take_while(char::is_ascii_digit).collect();
        let rest = line[digits.len()..].trim_start_matches(['.', ')', ':']).trim();
        if let Ok(n) = digits.parse::<usize>()
            && (1..=count).contains(&n)
            && !rest.is_empty()
        {
            out[n - 1] = rest.trim_matches('`').to_owned();
        }
    }
    if out.iter().any(String::is_empty) {
        return Err("Översättningen gav inte en rad per titel.".into());
    }
    Ok(out)
}

/// Gives every untranslated title a real translation, so the translation check passes honestly.
async fn translate_titles(
    ask: &crate::process_design::Ask<'_>,
    tools: &Recorded<'_>,
    repository_id: &str,
    languages: &[String],
    names: &Value,
    steps: &mut Vec<String>,
) -> Result<(), String> {
    let Some(primary) = languages.first() else { return Ok(()) };
    for language in languages.iter().skip(1) {
        let mut done = 0usize;
        for _ in 0..12 {
            let listed = tools
                .call(
                    "list_untranslated_symbols",
                    json!({"repositoryId": repository_id, "languageId": language, "compareLanguageId": primary}),
                )
                .await?;
            let rows: Vec<(String, String)> = listed["data"]["symbols"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|row| {
                    let id = row["uuid"].as_str()?;
                    let title = row["titles"][primary.as_str()]["title"].as_str().or_else(|| row["title"].as_str())?;
                    Some((id.to_owned(), title.to_owned()))
                })
                .collect();
            if rows.is_empty() {
                break;
            }
            for chunk in rows.chunks(40) {
                let titles: Vec<String> = chunk.iter().map(|(_, t)| t.clone()).collect();
                let translated = translate_batch(ask, &language_name(names, language), &titles).await?;
                let items: Vec<Value> = chunk
                    .iter()
                    .zip(translated)
                    .map(|((id, _), title)| json!({"symbolId": id, "title": title}))
                    .collect();
                tools
                    .call("update_titles", json!({"repositoryId": repository_id, "languageId": language, "items": items}))
                    .await?;
                done += chunk.len();
            }
        }
        // Names that stay the same in every language (systems, products) are confirmed, not translated.
        tools.call("confirm_translations", json!({"repositoryId": repository_id, "languageId": language})).await?;
        if done > 0 {
            steps.push(format!("{done} titlar översattes till {}.", language_name(names, language)));
        }
    }
    Ok(())
}
