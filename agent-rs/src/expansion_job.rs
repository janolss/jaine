//! `POST /v1/projects/{id}/ims/runs/{run_id}/expansion-run`: JAIne builds and checks every planned
//! area itself, one after the other, as a background job.
//!
//! The order is fixed by the gate validation: an Expansion check only counts if it was recorded after
//! the last write of the whole phase. So all areas are designed and built first (each under its own
//! active area, so the models are recorded for it), the translations are completed once, and only
//! then does every area get its checks. The reply holds the evidence in the shape the Expansion gate
//! reads (`areas`), so the person only approves it.
//!
//! The built models of each finished area are kept in the artifact while the job runs, so a job that
//! stops (a failed write, a restart) continues with the areas that are still missing.

use axum::{
    body::Bytes,
    extract::{Path as ApiPath, State},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc};
use uuid::Uuid;

use crate::{
    AppState,
    analysis_job::{authorize, ids, internal_headers, read_json, reply},
    g2_smoke::ModelTools,
    ims_workflow::{self, ExpansionRunInputs},
    phase_job::{self, Recorded, language_name, open_session, translate_titles},
    pilot_build, pilot_job, process_design, projects,
};

const PHASE: &str = "expansion";
const ARTIFACT: &str = "EXPANSION-AUTO";
/// The gate accepts at most this many detail models in one area.
const MAX_DETAIL_MODELS: usize = 32;
/// `verify_handoffs` discovers handovers among at most this many models at a time.
const MAX_DISCOVERED: usize = 20;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Request {
    provider: String,
    model: String,
    #[serde(default)]
    reasoning_effort: Option<String>,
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
    let inputs = match ims_workflow::expansion_inputs(&data, project_id, run_id) {
        Ok(inputs) => inputs,
        Err(message) => return reply(StatusCode::CONFLICT, json!({"error": message})),
    };
    phase_job::start(data.clone(), project_id, run_id, PHASE, ARTIFACT, "Områdena byggs redan", async move {
        build_and_check(&state, &data, project_id, run_id, &request, inputs).await
    })
}

/// `GET .../expansion-run`: how the build is going, and its result when it is done.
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

// ---------------------------------------------------------------------------------------------
// Planning: which process belongs to which area. Pure, so it can be tested without 2c8.
// ---------------------------------------------------------------------------------------------

#[derive(Debug, PartialEq)]
struct AreaPlan {
    name: String,
    /// Register processes to design and build for the area, in build order.
    processes: Vec<String>,
    /// The pilot already built this area's pilot models.
    pilot_area: bool,
    /// Why the area has nothing to build, when that is so.
    nothing_to_build: Option<&'static str>,
}

#[derive(Debug, PartialEq)]
struct Plan {
    areas: Vec<AreaPlan>,
    /// Things the person should know: processes that no area owns, and the like.
    notes: Vec<String>,
}

fn same(left: &str, right: &str) -> bool {
    left.trim().eq_ignore_ascii_case(right.trim())
}

/// The pilot process and the processes it hands over to or receives from: the pilot built those.
fn pilot_titles(inputs: &ExpansionRunInputs) -> Vec<String> {
    let mut titles = vec![inputs.pilot_process.clone()];
    for (_, producer, consumer) in &inputs.handoffs {
        if same(producer, &inputs.pilot_process) && !titles.iter().any(|t| same(t, consumer)) {
            titles.push(consumer.clone());
        }
        if same(consumer, &inputs.pilot_process) && !titles.iter().any(|t| same(t, producer)) {
            titles.push(producer.clone());
        }
    }
    titles
}

/// The planned area whose folder the document lies in. The areas come from the folder names, so a
/// path segment equals the area; a wrapper folder above it matches nothing and is skipped.
fn area_of<'a>(file: &str, planned: &'a [String]) -> Option<&'a String> {
    let mut parts: Vec<&str> = file.split('/').collect();
    parts.pop();
    parts.iter().find_map(|part| planned.iter().find(|area| same(area, part)))
}

/// Producers first, so a shared business object is created by the process that hands it over.
fn order_by_handoffs(processes: Vec<String>, handoffs: &[(String, String, String)]) -> Vec<String> {
    let mut left = processes;
    let mut ordered: Vec<String> = Vec::new();
    while !left.is_empty() {
        let next = left
            .iter()
            .position(|process| {
                handoffs.iter().all(|(_, producer, consumer)| {
                    !same(consumer, process)
                        || same(producer, process)
                        || !left.iter().any(|other| same(other, producer))
                })
            })
            .unwrap_or(0);
        ordered.push(left.remove(next));
    }
    ordered
}

/// `files` maps a lowercase register title to the document it was read from.
fn plan(inputs: &ExpansionRunInputs, files: &HashMap<String, String>) -> Plan {
    let pilot = pilot_titles(inputs);
    let mut notes = Vec::new();
    let mut by_area: HashMap<&str, Vec<String>> = HashMap::new();
    let mut covered_by_pilot: HashMap<&str, usize> = HashMap::new();
    for (title, _) in &inputs.register {
        let file = files.get(&title.trim().to_lowercase()).map(String::as_str).unwrap_or_default();
        let area = area_of(file, &inputs.planned_areas);
        if pilot.iter().any(|built| same(built, title)) {
            if let Some(area) = area {
                *covered_by_pilot.entry(area.as_str()).or_default() += 1;
            }
            continue;
        }
        match area {
            Some(area) => by_area.entry(area.as_str()).or_default().push(title.clone()),
            None => notes.push(format!(
                "Processen {title} ligger i ingen planerad mapp och byggdes inte. Lägg till området i G1 om den ska med."
            )),
        }
    }
    let areas = inputs
        .planned_areas
        .iter()
        .map(|name| {
            let pilot_area = same(name, &inputs.pilot_area);
            let processes = order_by_handoffs(by_area.remove(name.as_str()).unwrap_or_default(), &inputs.handoffs);
            let nothing_to_build = processes.is_empty().then_some(if pilot_area {
                "Allt i området byggdes i piloten."
            } else if covered_by_pilot.contains_key(name.as_str()) {
                "Områdets enda process byggdes redan i piloten."
            } else {
                "Inga processdokument i G1-processregistret hör till området."
            });
            AreaPlan { name: name.clone(), processes, pilot_area, nothing_to_build }
        })
        .collect();
    Plan { areas, notes }
}

// ---------------------------------------------------------------------------------------------
// The job
// ---------------------------------------------------------------------------------------------

/// What is built for one area, kept while the job runs.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct BuiltArea {
    detail_model_ids: Vec<String>,
    overview_model_id: Option<String>,
    steps: Vec<String>,
}

type BuiltAreas = std::collections::BTreeMap<String, BuiltArea>;

fn artifact_name(run_id: Uuid) -> String {
    format!("{ARTIFACT}-{run_id}.json")
}

async fn save_partial(data: &std::path::Path, project_id: Uuid, run_id: Uuid, built: &BuiltAreas, problems: &[String]) {
    let record = json!({"state": "partial", "builtAreas": built, "problems": problems});
    let _ = projects::write_artifact_text(data.to_path_buf(), project_id, artifact_name(run_id), record.to_string()).await;
}

/// Makes the following writes and checks belong to the area, as the workspace does for a person.
async fn set_area(state: &Arc<AppState>, project_id: Uuid, run_id: Uuid, area: &str) -> Result<(), String> {
    let response = ims_workflow::set_active_area(
        State(state.clone()),
        internal_headers(state),
        ApiPath((project_id.to_string(), run_id.to_string())),
        Bytes::from(json!({"area": area}).to_string()),
    )
    .await;
    let (status, value) = read_json(response).await;
    if status.is_success() {
        Ok(())
    } else {
        Err(format!(
            "Området {area} kunde inte göras aktivt: {}",
            crate::analysis_job::error_text(&value, "okänt fel")
        ))
    }
}

pub(crate) async fn ensure_write_lock(tools: &Recorded<'_>, repository_id: &str) -> Result<(), String> {
    let scope = tools.call("get_write_scope", json!({})).await.map_err(|e| format!("Skrivscopet kunde inte läsas: {e}"))?;
    let locked = scope["data"]["repositoryId"].as_str().or_else(|| scope["repositoryId"].as_str());
    if locked == Some(repository_id) {
        return Ok(());
    }
    if locked.is_some() {
        return Err("Skrivlåset i modelM8 ligger på ett annat repository. Starta om JAIne så släpps låset, och kör sedan igen.".into());
    }
    tools
        .call("lock_write_repository", json!({"repositoryId": repository_id}))
        .await
        .map_err(|e| format!("Skrivlåset kunde inte sättas på målrepositoryt: {e}"))?;
    tools.call("get_write_scope", json!({})).await.map_err(|e| format!("Skrivscopet kunde inte läsas: {e}"))?;
    Ok(())
}

struct Sources {
    /// Lowercase register title → relative path of the document.
    files: HashMap<String, String>,
    cards: serde_json::Map<String, Value>,
}

async fn read_sources(data: &std::path::Path, project_id: Uuid, run_id: Uuid) -> Result<Sources, String> {
    let cards = projects::read_artifact_text(data.to_path_buf(), project_id, format!("G1-CARDS-{run_id}.json"))
        .await?
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let draft: Value = projects::read_artifact_text(data.to_path_buf(), project_id, crate::analysis_job::draft_name(run_id))
        .await?
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);
    let files = draft["processRegister"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| Some((entry["title"].as_str()?.trim().to_lowercase(), entry["file"].as_str()?.to_owned())))
        .collect();
    Ok(Sources { files, cards })
}

struct Context<'a> {
    data: &'a std::path::Path,
    project_id: Uuid,
    run_id: Uuid,
    inputs: &'a ExpansionRunInputs,
    tools: &'a Recorded<'a>,
    ask: &'a process_design::Ask<'a>,
    names: &'a Value,
    sources: &'a Sources,
}

/// Designs the area's processes from their documents, following the method.
async fn design_area(
    cx: &Context<'_>,
    area: &AreaPlan,
) -> Result<(Vec<process_design::Design>, Vec<String>), String> {
    let language_id = cx.inputs.language_ids.first().ok_or("Körningen saknar språk")?;
    let source_ids: HashMap<String, &str> = cx
        .inputs
        .register
        .iter()
        .map(|(title, source)| (title.trim().to_lowercase(), source.as_str()))
        .collect();
    let mut designs = Vec::new();
    let mut files = Vec::new();
    for title in &area.processes {
        let key = title.trim().to_lowercase();
        let file = cx.sources.files.get(&key).cloned().unwrap_or_default();
        let source = source_ids.get(&key).and_then(|id| crate::analysis_job::canonical(id));
        let text = match source {
            Some(source) => {
                let bundle = projects::read_chat_source(cx.data.to_path_buf(), cx.project_id, source).await?.unwrap_or_default();
                crate::analysis_job::document_text(&bundle, &file)
            }
            None => String::new(),
        };
        if text.trim().is_empty() {
            return Err(format!("Dokumenttext saknas för {title}."));
        }
        phase_job::progress(cx.project_id, cx.run_id, PHASE, format!("Område {}: läser {title} och utformar processerna …", area.name));
        let card = cx
            .sources
            .cards
            .iter()
            .find(|(name, card)| same(name, title) && card["status"] == "done")
            .and_then(|(_, card)| card["text"].as_str());
        let mut design_args = process_design::DesignArgs {
            entry_title: title,
            file: &file,
            source_text: &text,
            card_hint: card,
            language_name: &language_name(cx.names, language_id),
            hands_over: cx.inputs.handoffs.iter().filter(|h| same(&h.1, title)).map(|h| h.0.clone()).collect(),
            receives: cx.inputs.handoffs.iter().filter(|h| same(&h.2, title)).map(|h| h.0.clone()).collect(),
            only_handover: false,
            guidance: String::new(),
            corrections: String::new(),
        };
        // The G1 reading already designed this document: take that up when it fits, else design again.
        let stored = match cx.sources.cards.iter().find(|(name, card)| same(name, title) && card["design"].is_object()) {
            Some((_, card)) => process_design::from_stored(cx.tools, &card["design"], &design_args).await,
            None => None,
        };
        let made = match stored {
            Some(made) => made,
            None => process_design::design(cx.tools, cx.ask, &mut design_args).await?,
        };
        for design in made {
            files.push(file.clone());
            designs.push(design);
        }
    }
    Ok((designs, files))
}

/// Builds one area in 2c8. `Err` here comes from a write, so the job stops: more writes after a
/// failed one are refused by the workflow anyway.
async fn build_area(
    cx: &Context<'_>,
    area: &AreaPlan,
    designs: Vec<process_design::Design>,
    files: &[String],
) -> Result<BuiltArea, String> {
    let language_id = cx.inputs.language_ids.first().cloned().ok_or("Körningen saknar språk")?;
    let overview_title = if area.pilot_area { format!("{} – övriga processer", area.name) } else { area.name.clone() };
    let mut built = pilot_build::build(
        cx.tools,
        &pilot_build::PilotInput {
            repository_id: cx.inputs.repository_id.clone(),
            language_id,
            language_ids: cx.inputs.language_ids.clone(),
            overview_title,
            designs,
            handoffs: cx.inputs.handoffs.clone(),
        },
    )
    .await?;
    let linked = ims_workflow::PilotRunInputs {
        repository_id: cx.inputs.repository_id.clone(),
        language_ids: cx.inputs.language_ids.clone(),
        pilot_process: cx.inputs.pilot_process.clone(),
        pilot_area: area.name.clone(),
        document_root_key: cx.inputs.document_root_key.clone(),
        handoffs: cx.inputs.handoffs.clone(),
    };
    pilot_job::link_sources(cx.tools, &linked, &mut built, files).await;
    Ok(BuiltArea {
        detail_model_ids: built.detail_model_ids,
        overview_model_id: built.overview_model_id,
        steps: built.steps.into_iter().map(|step| format!("{}: {step}", area.name)).collect(),
    })
}

/// The checks the gate reads for one area, run after the last write.
async fn check_area(
    cx: &Context<'_>,
    area: &str,
    models: &BuiltArea,
    problems: &mut Vec<String>,
    steps: &mut Vec<String>,
) -> Result<Value, String> {
    let (project_id, run_id, tools) = (cx.project_id, cx.run_id, cx.tools);
    let repo = json!({"repositoryId": cx.inputs.repository_id});
    let with = |extra: Value| {
        let mut base = repo.clone();
        for (key, value) in extra.as_object().into_iter().flatten() {
            base[key] = value.clone();
        }
        base
    };
    let check = |tool: &'static str, args: Value| {
        phase_job::check(tools, project_id, run_id, tool, args, None, pilot_job::passes)
    };
    let single = models.detail_model_ids.len() == 1 && models.overview_model_id.is_none();

    let mut reviewed: Vec<(&String, Option<&Vec<String>>)> = models.detail_model_ids.iter().map(|id| (id, None)).collect();
    if let Some(overview) = &models.overview_model_id {
        reviewed.push((overview, Some(&models.detail_model_ids)));
    }
    let mut model_reviews = Vec::new();
    for (model, details) in reviewed {
        let mut args = with(json!({"modelId": model}));
        if let Some(details) = details {
            args["detailModelIds"] = json!(details);
        }
        let done = check("review_process_model", args).await?;
        if !done.passed {
            problems.push(phase_job::with_findings(&format!("Område {area}: granskningen av en modell hade fel som måste rättas."), &done));
        }
        model_reviews.push(json!({"modelId": model, "check": done.json}));
    }
    let mut model_breakdowns = Vec::new();
    for model in &models.detail_model_ids {
        let mut done = check("get_breakdowns", with(json!({"modelId": model}))).await?;
        if !done.passed {
            if single {
                done.json["exception"] =
                    json!("Området har en enda detaljmodell och därmed ingen översikt att brytas ner till.");
            } else {
                problems.push(format!("Område {area}: en modell saknar nedbrytning till områdets översikt."));
            }
        }
        model_breakdowns.push(json!({"modelId": model, "check": done.json}));
    }

    let mut checks = Vec::new();
    let discovered: Vec<&String> = models.detail_model_ids.iter().take(MAX_DISCOVERED).collect();
    if models.detail_model_ids.len() > MAX_DISCOVERED {
        steps.push(format!(
            "Område {area}: överlämningarna kontrollerades mellan de första {MAX_DISCOVERED} modellerna; resten kontrolleras i konsolideringen."
        ));
    }
    let (handoff_check, none) =
        pilot_job::check_handoffs(tools, project_id, run_id, with(json!({"autoDiscover": {"modelIds": discovered}}))).await?;
    if !handoff_check.passed && !none {
        problems.push(format!("Område {area}: överlämningen mellan processerna godkändes inte."));
    }
    checks.push(handoff_check.json);
    let documents = check("verify_document_links", with(json!({}))).await?;
    if !documents.passed {
        problems.push(format!("Område {area}: dokumentlänkarna godkändes inte."));
    }
    checks.push(documents.json);
    let languages = &cx.inputs.language_ids;
    let translated: &[String] = if languages.len() > 1 { &languages[1..] } else { languages };
    for language in translated {
        let mut args = with(json!({"languageId": language}));
        if languages.len() > 1 {
            args["compareLanguageId"] = json!(languages[0]);
        }
        let done = phase_job::check(tools, project_id, run_id, "list_untranslated_symbols", args, Some(language.as_str()), pilot_job::passes).await?;
        if phase_job::is_problem(&done) {
            problems.push(format!("Område {area}: det finns symboler som inte är översatta."));
        }
        checks.push(done.json);
    }
    Ok(json!({
        "name": area,
        "disposition": "completed",
        "detailModelIds": models.detail_model_ids,
        "overviewModelId": models.overview_model_id,
        "modelReviews": model_reviews,
        "modelBreakdowns": model_breakdowns,
        "checks": checks,
        "reason": "",
    }))
}

async fn build_and_check(
    state: &Arc<AppState>,
    data: &std::path::Path,
    project_id: Uuid,
    run_id: Uuid,
    request: &Request,
    inputs: ExpansionRunInputs,
) -> Result<Value, String> {
    let sources = read_sources(data, project_id, run_id).await?;
    let plan = plan(&inputs, &sources.files);
    let mut built: BuiltAreas = projects::read_artifact_text(data.to_path_buf(), project_id, artifact_name(run_id))
        .await?
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|saved| serde_json::from_value(saved["builtAreas"].clone()).ok())
        .unwrap_or_default();

    let session_id = open_session(state, project_id, run_id, &request.provider, &request.model, PHASE, &inputs.repository_id).await?;
    let tools = Recorded { state, data: data.to_path_buf(), session_id, repository_id: inputs.repository_id.clone() };
    ensure_write_lock(&tools, &inputs.repository_id).await?;
    let names = tools.call("list_languages", json!({"repositoryId": inputs.repository_id})).await.unwrap_or(Value::Null);
    let ask = process_design::Ask {
        state, provider: &request.provider, model: &request.model, repository_id: &inputs.repository_id,
        effort: request.reasoning_effort.as_deref(),
    };
    let cx = Context {
        data, project_id, run_id, inputs: &inputs, tools: &tools, ask: &ask, names: &names, sources: &sources,
    };

    let mut problems: Vec<String> = Vec::new();
    let mut steps: Vec<String> = Vec::new();
    let total = plan.areas.len();
    for (index, area) in plan.areas.iter().enumerate() {
        if area.processes.is_empty() || built.contains_key(&area.name) {
            continue;
        }
        phase_job::progress(project_id, run_id, PHASE, format!("Bygger område {} av {total}: {} …", index + 1, area.name));
        set_area(state, project_id, run_id, &area.name).await?;
        // Nothing is written before the design is done, so a failed design leaves the other areas buildable.
        let (designs, files) = match design_area(&cx, area).await {
            Ok(made) => made,
            Err(error) => {
                problems.push(format!("Område {} kunde inte utformas: {error}", area.name));
                continue;
            }
        };
        if designs.is_empty() || designs.len() > MAX_DETAIL_MODELS {
            problems.push(if designs.is_empty() {
                format!("Område {}: dokumenten gav inga processer att bygga.", area.name)
            } else {
                format!("Område {}: dokumenten gav fler än {MAX_DETAIL_MODELS} processer. Dela upp området i G1.", area.name)
            });
            continue;
        }
        phase_job::progress(project_id, run_id, PHASE, format!("Bygger område {} av {total}: {} i 2c8 …", index + 1, area.name));
        match build_area(&cx, area, designs, &files).await {
            Ok(done) => {
                built.insert(area.name.clone(), done);
                save_partial(data, project_id, run_id, &built, &problems).await;
            }
            Err(error) => {
                problems.push(format!("Område {} kunde inte byggas: {error}", area.name));
                save_partial(data, project_id, run_id, &built, &problems).await;
                return Err(format!(
                    "Område {} kunde inte byggas: {error}. Klara områden är sparade; kör igen för att fortsätta.",
                    area.name
                ));
            }
        }
    }

    // Pilot models count for the pilot area when the pilot built everything in it.
    let mut models: Vec<(&AreaPlan, BuiltArea)> = Vec::new();
    for area in &plan.areas {
        let found = built.get(&area.name).cloned().or_else(|| {
            (area.pilot_area && area.processes.is_empty()).then(|| BuiltArea {
                detail_model_ids: inputs.pilot_detail_model_ids.clone(),
                overview_model_id: inputs.pilot_overview_model_id.clone(),
                steps: Vec::new(),
            })
        });
        if let Some(found) = found {
            models.push((area, found));
        }
    }

    if let Some((last, _)) = models.last() {
        phase_job::progress(project_id, run_id, PHASE, "Översätter titlarna …");
        set_area(state, project_id, run_id, &last.name).await?;
        translate_titles(&ask, &tools, &inputs.repository_id, &inputs.language_ids, &names, &mut steps).await?;
    }

    let mut areas: Vec<Value> = Vec::new();
    for (index, area) in plan.areas.iter().enumerate() {
        phase_job::progress(project_id, run_id, PHASE, format!("Kontrollerar område {} av {total}: {} …", index + 1, area.name));
        if let Some((_, found)) = models.iter().find(|(planned, _)| planned.name == area.name) {
            set_area(state, project_id, run_id, &area.name).await?;
            steps.extend(found.steps.iter().cloned());
            areas.push(check_area(&cx, &area.name, found, &mut problems, &mut steps).await?);
        } else if let Some(reason) = area.nothing_to_build {
            areas.push(json!({
                "name": area.name, "disposition": "outOfScope", "detailModelIds": [], "overviewModelId": null,
                "modelReviews": [], "modelBreakdowns": [], "checks": [], "reason": reason,
            }));
            steps.push(format!("Område {}: inget att bygga. {reason}", area.name));
        }
    }
    let all_passed = problems.is_empty() && areas.len() == plan.areas.len();
    Ok(json!({
        "plannedAreas": plan.areas.iter().map(|area| area.name.clone()).collect::<Vec<_>>(),
        "areas": areas,
        "builtAreas": built,
        "allPassed": all_passed,
        "problems": problems,
        "notes": plan.notes,
        "steps": steps,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs() -> ExpansionRunInputs {
        ExpansionRunInputs {
            repository_id: "r".into(),
            language_ids: vec!["a".into(), "b".into()],
            document_root_key: "docs".into(),
            pilot_process: "Sälja".into(),
            pilot_area: "Sales".into(),
            planned_areas: vec!["Sales".into(), "Delivery".into(), "Finance".into(), "Legal".into(), "Support".into()],
            register: ["Sälja", "Leverera", "Fakturera", "Planera", "Avtala", "Okänd", "Stödja"]
                .iter()
                .map(|title| ((*title).to_owned(), "s".to_owned()))
                .collect(),
            handoffs: vec![
                ("Order".into(), "Sälja".into(), "Leverera".into()),
                ("Leverans".into(), "Planera".into(), "Leverera".into()),
                ("Ärende".into(), "Sälja".into(), "Stödja".into()),
            ],
            pilot_detail_model_ids: vec![],
            pilot_overview_model_id: None,
        }
    }

    fn files() -> HashMap<String, String> {
        [
            ("sälja", "Dokumentbibliotek/Sales/Sales Practice.docx"),
            ("leverera", "Dokumentbibliotek/Delivery/Leverera practice.docx"),
            ("planera", "Dokumentbibliotek/Delivery/Planera practice.docx"),
            ("fakturera", "Dokumentbibliotek/Finance/Fakturera practice.docx"),
            ("stödja", "Dokumentbibliotek/Support/Stödja practice.docx"),
            ("avtala", "Dokumentbibliotek/Archive/Avtala practice.docx"),
        ]
        .iter()
        .map(|(title, file)| ((*title).to_owned(), (*file).to_owned()))
        .collect()
    }

    #[test]
    fn a_document_belongs_to_the_planned_folder_above_it_and_a_wrapper_folder_is_skipped() {
        let planned = inputs().planned_areas;
        assert_eq!(area_of("Dokumentbibliotek/Finance/x.docx", &planned).map(String::as_str), Some("Finance"));
        assert_eq!(area_of("finance/x.docx", &planned).map(String::as_str), Some("Finance"));
        assert_eq!(area_of("Finance.docx", &planned), None);
        assert_eq!(area_of("Dokumentbibliotek/Other/x.docx", &planned), None);
    }

    #[test]
    fn the_plan_leaves_the_pilots_processes_to_the_pilot_and_says_what_it_did_not_place() {
        let plan = plan(&inputs(), &files());
        let area = |name: &str| plan.areas.iter().find(|a| a.name == name).unwrap();
        // Sälja is the pilot process; Leverera and Stödja are the neighbours it hands over to.
        assert_eq!(area("Sales").processes, Vec::<String>::new());
        assert_eq!(area("Sales").nothing_to_build, Some("Allt i området byggdes i piloten."));
        assert_eq!(area("Delivery").processes, vec!["Planera".to_owned()]);
        assert_eq!(area("Support").nothing_to_build, Some("Områdets enda process byggdes redan i piloten."));
        assert_eq!(area("Finance").processes, vec!["Fakturera".to_owned()]);
        assert_eq!(area("Finance").nothing_to_build, None);
        assert_eq!(area("Legal").nothing_to_build, Some("Inga processdokument i G1-processregistret hör till området."));
        // Avtala lies in a folder that is not planned; Okänd has no document at all.
        assert_eq!(plan.notes.len(), 2);
        assert!(plan.notes.iter().any(|note| note.contains("Avtala")));
        assert!(plan.notes.iter().any(|note| note.contains("Okänd")));
    }

    #[test]
    fn leftovers_in_the_pilot_area_are_built_as_the_areas_own_models() {
        let mut inputs = inputs();
        inputs.register.push(("Offerera".into(), "s".into()));
        let mut files = files();
        files.insert("offerera".into(), "Dokumentbibliotek/Sales/Offerera practice.docx".into());
        let plan = plan(&inputs, &files);
        let sales = plan.areas.iter().find(|a| a.name == "Sales").unwrap();
        assert!(sales.pilot_area);
        assert_eq!(sales.processes, vec!["Offerera".to_owned()]);
    }

    #[test]
    fn producers_are_built_before_their_consumers() {
        let handoffs = vec![
            ("Order".to_owned(), "A".to_owned(), "B".to_owned()),
            ("Faktura".to_owned(), "B".to_owned(), "C".to_owned()),
        ];
        let order = order_by_handoffs(vec!["C".into(), "B".into(), "A".into(), "D".into()], &handoffs);
        assert_eq!(order, vec!["A", "B", "C", "D"]);
        // A cycle must not loop forever.
        let cycle = vec![("x".to_owned(), "A".to_owned(), "B".to_owned()), ("y".to_owned(), "B".to_owned(), "A".to_owned())];
        assert_eq!(order_by_handoffs(vec!["A".into(), "B".into()], &cycle).len(), 2);
    }
}
