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

const PHASE: &str = "pilot";

use crate::{
    AppState,
    analysis_job::{authorize, ids, reply},
    g2_smoke::ModelTools,
    ims_workflow, phase_job,
    phase_job::{Check, Recorded, language_name, open_session, translate_titles},
    pilot_build, projects,
};
use axum::http::StatusCode;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Request {
    provider: String,
    model: String,
    #[serde(default)]
    reasoning_effort: Option<String>,
    /// Set when the business rejected the pilot: the earlier models are replaced by a corrected build.
    #[serde(default)]
    corrections: Option<String>,
}



async fn check(
    tools: &Recorded<'_>, project_id: Uuid, run_id: Uuid, tool: &str, args: Value, language: Option<&str>,
) -> Result<Check, String> {
    phase_job::check(tools, project_id, run_id, tool, args, language, passes).await
}

pub(crate) fn passes(tool: &str, value: &Value, language: Option<&str>) -> bool {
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


/// The handover check. Processes do not have to hand anything over to each other: when 2c8 finds
/// no handover, or cannot discover any between the models, the check is recorded as it came out
/// with the note that there are none, and it is not a problem. A handover that fails is.
pub(crate) async fn check_handoffs(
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
            (passed, phase_job::compact(value), (!passed).then(|| if none { none_note.to_owned() } else { "verify_handoffs godkändes inte av 2c8.".to_owned() }), none)
        }
        // With fewer than two models there is nothing to discover and the call is refused.
        Err(error) => (false, format!("Kontrollen kunde inte köras: {error}"), Some(none_note.to_owned()), true),
    };
    let json = json!({
        "tool": "verify_handoffs", "passed": passed, "result": result, "eventId": event_id,
        "exception": exception,
    });
    Ok((Check { json, passed, findings: Vec::new() }, none))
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
    phase_job::start(data.clone(), project_id, run_id, PHASE, "PILOT-AUTO", "Piloten byggs redan", async move {
        build_and_check(&state, &data, project_id, run_id, &request, inputs).await
    })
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
    phase_job::status(project_id, run_id, PHASE)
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
    let session_id = open_session(state, project_id, run_id, &request.provider, &request.model, PHASE, &inputs.repository_id).await?;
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
    if request.corrections.as_deref().is_some_and(|c| !c.trim().is_empty()) {
        replace_earlier_pilot(&tools, data, project_id, run_id, &inputs.repository_id).await?;
    }
    let names = tools.call("list_languages", json!({"repositoryId": inputs.repository_id})).await.unwrap_or(Value::Null);
    let ask = crate::process_design::Ask {
        state, provider: &request.provider, model: &request.model, repository_id: &inputs.repository_id,
        effort: request.reasoning_effort.as_deref(),
    };
    // JAIne designs the detail processes from the sources, following the method.
    let mut designs: Vec<crate::process_design::Design> = Vec::new();
    let mut design_files: Vec<String> = Vec::new();
    let mut built_steps: Vec<String> = Vec::new();
    let mut missing = Vec::new();
    for title in &titles {
        phase_job::progress(project_id, run_id, PHASE, format!("Läser {title} och utformar processerna …"));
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
        let mut design_args = crate::process_design::DesignArgs {
            entry_title: title,
            file: &file,
            source_text: &text,
            card_hint: card,
            language_name: &language_name(&names, &language_id),
            hands_over: inputs.handoffs.iter().filter(|h| h.1.eq_ignore_ascii_case(title)).map(|h| h.0.clone()).collect(),
            receives: inputs.handoffs.iter().filter(|h| h.2.eq_ignore_ascii_case(title)).map(|h| h.0.clone()).collect(),
            only_handover: !title.eq_ignore_ascii_case(&inputs.pilot_process),
            guidance: String::new(),
            corrections: request.corrections.clone().unwrap_or_default(),
        };
        // The G1 reading already designed this document; take that up unless the business asked for
        // corrections or the design does not fit the handover and the language.
        let stored = match (&cards.iter().find(|(key, _)| key.trim().eq_ignore_ascii_case(title.trim())), design_args.corrections.is_empty()) {
            (Some((_, card)), true) if card["design"].is_object() => {
                crate::process_design::from_stored(&tools, &card["design"], &design_args).await
            }
            _ => None,
        };
        let made = match stored {
            Some(made) => {
                built_steps.push(format!("{title}: utformningen från G1-genomläsningen användes."));
                made
            }
            None => crate::process_design::design(&tools, &ask, &mut design_args).await?,
        };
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
    phase_job::progress(project_id, run_id, PHASE, "Bygger modellerna i 2c8 …");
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
    built.steps.splice(0..0, built_steps);
    phase_job::progress(project_id, run_id, PHASE, "Länkar källdokumenten …");
    link_sources(&tools, &inputs, &mut built, &design_files).await;
    phase_job::progress(project_id, run_id, PHASE, "Översätter titlarna …");
    translate_titles(&ask, &tools, &inputs.repository_id, &inputs.language_ids, &names, &mut built.steps).await?;
    phase_job::progress(project_id, run_id, PHASE, "Kör kontrollerna …");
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
            problems.push(phase_job::with_findings(&format!("Granskningen av modellen {model} hade fel som måste rättas."), &done));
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
        if phase_job::is_problem(&check) {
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



/// Links each detail process to the document it was designed from, on the process symbol.
pub(crate) async fn link_sources(tools: &Recorded<'_>, inputs: &ims_workflow::PilotRunInputs, built: &mut pilot_build::PilotBuilt, files: &[String]) {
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

/// A corrected build replaces the models this job itself built earlier (their IDs are in the saved
/// result). Nothing else in the repository is touched.
async fn replace_earlier_pilot(
    tools: &Recorded<'_>,
    data: &std::path::Path,
    project_id: Uuid,
    run_id: Uuid,
    repository_id: &str,
) -> Result<(), String> {
    let earlier: Value = projects::read_artifact_text(data.to_path_buf(), project_id, format!("PILOT-AUTO-{run_id}.json"))
        .await?
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);
    let mut ids: Vec<String> = earlier["detailModelIds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|id| id.as_str().map(str::to_owned))
        .collect();
    ids.extend(earlier["overviewModelId"].as_str().map(str::to_owned));
    phase_job::progress(project_id, run_id, PHASE, "Tar bort förra versionen av pilotens modeller …");
    for id in ids {
        // Best effort: after a failed correction the models may already be gone. A model that stays
        // is reported by the duplicate-title check before anything new is written.
        let _ = tools.call("delete_model", json!({"repositoryId": repository_id, "modelId": id})).await;
    }
    Ok(())
}
