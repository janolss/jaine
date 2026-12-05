//! `POST /v1/projects/{id}/ims/runs/{run_id}/consolidation-run`: JAIne consolidates the IMS before the
//! final checks, as a background job.
//!
//! What is clear is fixed inside the write lock (titles without a translation, in every language,
//! roles and business objects included). Then the checks the gate reads are run after the last write:
//! the handovers of the whole contract, symbols without a parent, translations, a sample role and the
//! document links. What 2c8 reports and JAIne cannot settle safely, such as a symbol nobody uses, is
//! listed as a problem in plain words instead of being guessed at. The person approves the result.

use axum::{
    body::Bytes,
    extract::{Path as ApiPath, State},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
};
use uuid::Uuid;

use crate::{
    AppState,
    analysis_job::{authorize, ids, reply},
    expansion_job::ensure_write_lock,
    g2_smoke::ModelTools,
    ims_workflow::{self, ConsolidationRunInputs},
    phase_job::{self, Check, Recorded, open_session, translate_titles},
    pilot_job, process_design,
};

const PHASE: &str = "consolidation";
const ARTIFACT: &str = "CONSOLIDATION-AUTO";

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
    let inputs = match ims_workflow::consolidation_inputs(&data, project_id, run_id) {
        Ok(inputs) => inputs,
        Err(message) => return reply(StatusCode::CONFLICT, json!({"error": message})),
    };
    phase_job::start(data.clone(), project_id, run_id, PHASE, ARTIFACT, "Konsolideringen körs redan", async move {
        build_and_check(&state, &data, project_id, run_id, &request, inputs).await
    })
}

/// `GET .../consolidation-run`: how the job is going, and its result when it is done.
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
// Which model realises which process of the handoff contract. Pure, so it can be tested.
// ---------------------------------------------------------------------------------------------

/// A detail model as `get_detail_process_scope` describes it, with the titles lowercased.
#[derive(Debug, Clone, PartialEq)]
struct ModelScope {
    id: String,
    title: String,
    inputs: BTreeSet<String>,
    outputs: BTreeSet<String>,
}

fn norm(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

fn tokens(text: &str) -> BTreeSet<String> {
    text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|t| t.len() > 1).map(str::to_owned).collect()
}

/// How much a model title looks like a process title: shared words, and one containing the other.
fn similarity(process: &str, model: &str) -> usize {
    let (p, m) = (norm(process), norm(model));
    let shared = tokens(&p).intersection(&tokens(&m)).count() * 2;
    shared + usize::from(!p.is_empty() && !m.is_empty() && (p.contains(&m) || m.contains(&p)))
}

/// The process → model pairs the Consolidation evidence needs, and the processes no model fits.
/// A model that hands over (or receives) the very business object of a contract row weighs most;
/// the title decides between the rest. One model never serves two processes.
fn map_processes(rows: &[(String, String, String)], models: &[ModelScope]) -> (Vec<(String, String)>, Vec<String>) {
    let mut titles: Vec<&str> = Vec::new();
    for (_, producer, consumer) in rows {
        for title in [producer, consumer] {
            if !titles.contains(&title.as_str()) {
                titles.push(title);
            }
        }
    }
    let score = |title: &str, model: &ModelScope| -> usize {
        let object_matches: usize = rows
            .iter()
            .map(|(object, producer, consumer)| {
                let object = norm(object);
                usize::from(producer == title && model.outputs.contains(&object))
                    + usize::from(consumer == title && model.inputs.contains(&object))
            })
            .sum();
        object_matches * 10 + similarity(title, &model.title)
    };
    let mut ranked: Vec<(usize, &str, &ModelScope)> = titles
        .iter()
        .flat_map(|title| models.iter().map(move |model| (score(title, model), *title, model)))
        .filter(|(points, _, _)| *points > 0)
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0));
    let mut mapped: Vec<(String, String)> = Vec::new();
    for (_, title, model) in ranked {
        if mapped.iter().any(|(t, m)| t == title || m == &model.id) {
            continue;
        }
        mapped.push((title.to_owned(), model.id.clone()));
    }
    let unmapped = titles.iter().filter(|title| !mapped.iter().any(|(t, _)| t == *title)).map(|t| (*t).to_owned()).collect();
    // The evidence lists the processes in the order of the contract.
    mapped.sort_by_key(|(title, _)| titles.iter().position(|t| t == title));
    (mapped, unmapped)
}

fn read_scope(id: &str, reply: &Value) -> ModelScope {
    let body = if reply["data"].is_object() { &reply["data"] } else { reply };
    let names = |key: &str| -> BTreeSet<String> {
        body[key].as_array().into_iter().flatten().filter_map(|item| item["title"].as_str()).map(norm).collect()
    };
    ModelScope {
        id: id.to_owned(),
        title: body["processTitle"].as_str().or_else(|| body["title"].as_str()).unwrap_or_default().to_owned(),
        inputs: names("inputs"),
        outputs: names("outputs"),
    }
}

/// What the checks say about each tool; the tools the pilot already judges are judged the same way.
pub(crate) fn passes(tool: &str, value: &Value, language: Option<&str>) -> bool {
    let data = &value["data"];
    match tool {
        "list_orphan_symbols" => {
            data["orphanCount"].as_u64() == Some(0) && data["truncated"].as_bool() == Some(false)
        }
        // A sample: the role has to be found and described.
        "describe_role" => !value.is_null() && value.get("error").is_none(),
        _ => pilot_job::passes(tool, value, language),
    }
}

fn orphan_titles(value: &Value) -> Vec<String> {
    let data = &value["data"];
    ["symbols", "orphans", "items"]
        .iter()
        .find_map(|key| data[*key].as_array())
        .into_iter()
        .flatten()
        .filter_map(|item| item["title"].as_str().map(str::to_owned))
        .collect()
}

// ---------------------------------------------------------------------------------------------
// The job
// ---------------------------------------------------------------------------------------------

/// Runs a check whose refusal is a result too: the call is recorded either way, and a refusal is
/// kept as a failed check with the reason, which is valid evidence.
async fn check_or_refusal(
    tools: &Recorded<'_>,
    project_id: Uuid,
    run_id: Uuid,
    tool: &str,
    args: Value,
    refusal: &str,
) -> Result<Check, String> {
    let outcome = tools.call(tool, args).await;
    let (event_id, recorded_tool, _) = ims_workflow::newest_tool_event(&tools.data, project_id, run_id)
        .ok_or("Kontrollen sparades inte i körningen")?;
    if recorded_tool != tool {
        return Err(format!("Kontrollen {tool} sparades inte i körningen"));
    }
    let passed = outcome.as_ref().is_ok_and(|value| passes(tool, value, None));
    let result = match &outcome {
        Ok(value) => phase_job::compact(value),
        Err(error) => format!("Kontrollen kunde inte köras: {error}"),
    };
    let json = json!({
        "tool": tool, "passed": passed, "result": result, "eventId": event_id,
        "exception": if passed { Value::Null } else { json!(refusal) },
    });
    Ok(Check { json, passed, findings: Vec::new() })
}

async fn build_and_check(
    state: &Arc<AppState>,
    data: &std::path::Path,
    project_id: Uuid,
    run_id: Uuid,
    request: &Request,
    inputs: ConsolidationRunInputs,
) -> Result<Value, String> {
    let session_id = open_session(state, project_id, run_id, &request.provider, &request.model, PHASE, &inputs.repository_id).await?;
    let tools = Recorded { state, data: data.to_path_buf(), session_id, repository_id: inputs.repository_id.clone() };
    ensure_write_lock(&tools, &inputs.repository_id).await?;
    let names = tools.call("list_languages", json!({"repositoryId": inputs.repository_id})).await.unwrap_or(Value::Null);
    let ask = process_design::Ask {
        state, provider: &request.provider, model: &request.model, repository_id: &inputs.repository_id,
        effort: request.reasoning_effort.as_deref(),
    };
    let repo = json!({"repositoryId": inputs.repository_id});
    let with = |extra: Value| {
        let mut base = repo.clone();
        for (key, value) in extra.as_object().into_iter().flatten() {
            base[key] = value.clone();
        }
        base
    };
    let mut steps: Vec<String> = Vec::new();
    let mut problems: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();

    // The writes come first: the gate only counts checks recorded after the last one.
    phase_job::progress(project_id, run_id, PHASE, "Översätter titlar som saknar översättning …");
    translate_titles(&ask, &tools, &inputs.repository_id, &inputs.language_ids, &names, &mut steps).await?;

    phase_job::progress(project_id, run_id, PHASE, "Kopplar processerna i överlämningarna till sina modeller …");
    let (process_models, unmapped) = if inputs.handoffs.is_empty() {
        steps.push("Inga överlämningar mellan processerna; det finns inget att koppla.".into());
        (Vec::new(), Vec::new())
    } else {
        let mut scopes = Vec::new();
        for id in &inputs.detail_model_ids {
            let reply = tools.call("get_detail_process_scope", with(json!({"modelId": id}))).await?;
            scopes.push(read_scope(id, &reply));
        }
        map_processes(&inputs.handoffs, &scopes)
    };
    if !unmapped.is_empty() {
        problems.push(format!(
            "Ingen modell hittades för processerna {}. Överlämningarna till och från dem kan inte kontrolleras.",
            unmapped.join(", ")
        ));
    }
    if !process_models.is_empty() {
        steps.push(format!("{} processer i överlämningarna kopplades till sina modeller.", process_models.len()));
    }

    phase_job::progress(project_id, run_id, PHASE, "Kör kontrollerna …");
    let model_of = |title: &str| process_models.iter().find(|(t, _)| t == title).map(|(_, id)| id.as_str());
    let contract: Vec<Value> = inputs
        .handoffs
        .iter()
        .filter_map(|(object, producer, consumer)| {
            Some(json!({"producerModelId": model_of(producer)?, "consumerModelId": model_of(consumer)?, "title": object}))
        })
        .collect();
    let mut checks: Vec<Value> = Vec::new();
    if contract.is_empty() {
        // Nothing to verify against a contract; the check is recorded as it comes out.
        let discovered: Vec<&String> = inputs.detail_model_ids.iter().take(20).collect();
        let (done, none) =
            pilot_job::check_handoffs(&tools, project_id, run_id, with(json!({"autoDiscover": {"modelIds": discovered}}))).await?;
        if !done.passed && !none {
            problems.push("Överlämningarna mellan modellerna godkändes inte.".into());
        }
        checks.push(done.json);
    } else {
        let done = phase_job::check(&tools, project_id, run_id, "verify_handoffs", with(json!({"contract": contract})), None, passes).await?;
        if !done.passed {
            problems.push("Överlämningarna mot hela kontraktet godkändes inte.".into());
        }
        checks.push(done.json);
    }

    // The full answer is kept to name the symbols; the evidence only holds a shortened copy.
    let listed: Mutex<Value> = Mutex::new(Value::Null);
    let orphans = phase_job::check(
        &tools, project_id, run_id, "list_orphan_symbols", with(json!({})), None,
        |tool, value, language| {
            *listed.lock().unwrap_or_else(|e| e.into_inner()) = value.clone();
            passes(tool, value, language)
        },
    )
    .await?;
    if !orphans.passed {
        problems.push("Det finns symboler som inte används på någon modell. Ta bort eller använd dem i 2c8.".into());
        let titles = orphan_titles(&listed.lock().unwrap_or_else(|e| e.into_inner()));
        if !titles.is_empty() {
            let shown: Vec<&str> = titles.iter().take(10).map(String::as_str).collect();
            notes.push(format!("Symboler utan användning: {}{}.", shown.join(", "), if titles.len() > 10 { " med flera" } else { "" }));
        }
    }
    checks.push(orphans.json);

    let languages = &inputs.language_ids;
    let translated: &[String] = if languages.len() > 1 { &languages[1..] } else { languages };
    for language in translated {
        let mut args = with(json!({"languageId": language}));
        if languages.len() > 1 {
            args["compareLanguageId"] = json!(languages[0]);
        }
        let done = phase_job::check(&tools, project_id, run_id, "list_untranslated_symbols", args, Some(language.as_str()), passes).await?;
        if phase_job::is_problem(&done) {
            problems.push("Det finns symboler som inte går att översätta automatiskt, till exempel i en annan skrift än språket.".into());
        }
        checks.push(done.json);
    }

    // A sample role is described: any role will do, and a repository without roles says so.
    let role = tools.call("search_symbols", with(json!({"objectType": "role", "maxResults": 1}))).await.unwrap_or(Value::Null);
    let role_id = role["data"]["symbols"][0]["uuid"].as_str().or_else(|| role["symbols"][0]["uuid"].as_str()).map(str::to_owned);
    let sample = match &role_id {
        Some(id) => with(json!({"symbolId": id})),
        None => with(json!({"titleQuery": "Roll"})),
    };
    let role_check = check_or_refusal(
        &tools, project_id, run_id, "describe_role", sample,
        "Det finns ingen roll i repositoryt att ta ett stickprov på.",
    )
    .await?;
    // No role at all is a finding to report, not a defect of the models.
    checks.push(role_check.json);

    let documents = phase_job::check(&tools, project_id, run_id, "verify_document_links", with(json!({})), None, passes).await?;
    if !documents.passed {
        problems.push("Dokumentlänkarna i repositoryt godkändes inte.".into());
    }
    checks.push(documents.json);

    Ok(json!({
        "processModels": process_models.iter().map(|(title, id)| json!({"processTitle": title, "modelId": id})).collect::<Vec<_>>(),
        "checks": checks,
        "allPassed": problems.is_empty(),
        "problems": problems,
        "notes": notes,
        "steps": steps,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str, title: &str, inputs: &[&str], outputs: &[&str]) -> ModelScope {
        ModelScope {
            id: id.into(),
            title: title.into(),
            inputs: inputs.iter().map(|s| norm(s)).collect(),
            outputs: outputs.iter().map(|s| norm(s)).collect(),
        }
    }

    fn rows(items: &[(&str, &str, &str)]) -> Vec<(String, String, String)> {
        items.iter().map(|(a, b, c)| ((*a).into(), (*b).into(), (*c).into())).collect()
    }

    #[test]
    fn a_process_gets_the_model_that_hands_over_its_business_object() {
        let models = vec![
            model("m1", "Offert och avtal", &[], &["Order"]),
            model("m2", "Leverans", &["Order"], &["Leveransbevis"]),
            model("m3", "Fakturering", &["Leveransbevis"], &[]),
        ];
        let contract = rows(&[("Order", "Sälja", "Leverera"), ("Leveransbevis", "Leverera", "Fakturera")]);
        let (mapped, unmapped) = map_processes(&contract, &models);
        // The titles differ from the register; the business objects decide.
        assert_eq!(unmapped, Vec::<String>::new());
        assert_eq!(
            mapped,
            vec![("Sälja".to_owned(), "m1".to_owned()), ("Leverera".to_owned(), "m2".to_owned()), ("Fakturera".to_owned(), "m3".to_owned())]
        );
    }

    #[test]
    fn the_title_decides_between_models_with_the_same_object_and_one_model_serves_one_process() {
        let models = vec![
            model("a", "Hantera incidenter", &[], &["Ärende"]),
            model("b", "Hantera förfrågningar", &[], &["Ärende"]),
            model("c", "Problemhantering", &["Ärende"], &[]),
        ];
        let contract = rows(&[("Ärende", "Hantera förfrågningar", "Problemhantering")]);
        let (mapped, _) = map_processes(&contract, &models);
        assert_eq!(mapped, vec![("Hantera förfrågningar".to_owned(), "b".to_owned()), ("Problemhantering".to_owned(), "c".to_owned())]);
        // Two processes never share a model.
        let both = rows(&[("Ärende", "Hantera incidenter", "Hantera förfrågningar")]);
        let (mapped, _) = map_processes(&both, &models[..2]);
        assert_eq!(mapped.len(), 2);
        assert_ne!(mapped[0].1, mapped[1].1);
    }

    #[test]
    fn a_process_without_any_matching_model_is_reported_not_guessed() {
        let models = vec![model("m1", "Leverans", &["Order"], &[])];
        let contract = rows(&[("Order", "Zzz", "Leverera")]);
        let (mapped, unmapped) = map_processes(&contract, &models);
        assert_eq!(mapped, vec![("Leverera".to_owned(), "m1".to_owned())]);
        assert_eq!(unmapped, vec!["Zzz".to_owned()]);
    }

    #[test]
    fn scopes_are_read_with_or_without_the_data_wrapper() {
        let wrapped = json!({"data": {"processTitle": "Leverans", "inputs": [{"title": "Order  Ett"}], "outputs": []}});
        let plain = json!({"processTitle": "Leverans", "inputs": [{"title": "Order Ett"}], "outputs": []});
        assert_eq!(read_scope("m", &wrapped), read_scope("m", &plain));
        assert!(read_scope("m", &plain).inputs.contains("order ett"));
    }

    #[test]
    fn orphans_and_samples_are_judged_the_way_the_gate_judges_them() {
        assert!(passes("list_orphan_symbols", &json!({"data": {"orphanCount": 0, "truncated": false}}), None));
        assert!(!passes("list_orphan_symbols", &json!({"data": {"orphanCount": 2, "truncated": false}}), None));
        assert!(passes("describe_role", &json!({"data": {"title": "Handläggare"}}), None));
        assert!(!passes("describe_role", &json!({"error": "not found"}), None));
        assert_eq!(orphan_titles(&json!({"data": {"symbols": [{"title": "A"}, {"title": "B"}]}})), vec!["A", "B"]);
    }
}
