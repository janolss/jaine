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
    match build_and_check(&state, &data, project_id, run_id, &request, inputs).await {
        Ok(report) => {
            // Kept with the project so the result is still there after a reload.
            let _ = projects::write_artifact_text(data.clone(), project_id, format!("PILOT-AUTO-{run_id}.json"), report.to_string()).await;
            reply(StatusCode::OK, report)
        }
        Err(message) => reply(StatusCode::BAD_GATEWAY, json!({"error": message})),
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
    let card_text = |title: &str| {
        cards.iter().find(|(key, card)| key.trim().eq_ignore_ascii_case(title.trim()) && card["status"] == "done")
            .and_then(|(_, card)| card["text"].as_str().map(str::to_owned))
    };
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
    let mut chosen = Vec::new();
    let mut missing = Vec::new();
    for title in &titles {
        match card_text(title) {
            Some(text) => chosen.push((title.clone(), text)),
            None => missing.push(title.clone()),
        }
    }
    if chosen.len() < 2 {
        return Err(format!(
            "Piloten behöver minst två processer med en överlämning mellan sig, och ett färdigt processkort för varje. Saknas: {}.",
            if missing.is_empty() { inputs.pilot_process.clone() } else { missing.join(", ") }
        ));
    }
    let handoffs: Vec<_> = inputs
        .handoffs
        .iter()
        .filter(|(_, p, c)| {
            chosen.iter().any(|(t, _)| t.eq_ignore_ascii_case(p)) && chosen.iter().any(|(t, _)| t.eq_ignore_ascii_case(c))
        })
        .cloned()
        .collect();
    if handoffs.is_empty() {
        return Err("Det finns ingen överlämning mellan pilotens processer i den granskade överlämningen.".into());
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
    let built = pilot_build::build(
        &tools,
        &pilot_build::PilotInput {
            repository_id: inputs.repository_id.clone(),
            language_id,
            language_ids: inputs.language_ids.clone(),
            overview_title: format!("Pilot – {}", inputs.pilot_area),
            cards: chosen,
            handoffs,
        },
    )
    .await?;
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
    let handoff_check = check(
        &tools, project_id, run_id, "verify_handoffs",
        with(json!({"autoDiscover": {"modelIds": built.detail_model_ids}})), None,
    )
    .await?;
    single(handoff_check, "Överlämningen mellan pilotens processer godkändes inte.", &mut problems, &mut checks);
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
        "skipped": built.skipped,
    }))
}
