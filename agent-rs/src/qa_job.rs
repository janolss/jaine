//! `POST /v1/projects/{id}/ims/runs/{run_id}/qa-run`: JAIne runs the final checks (Q4) and builds the
//! source map (Q5) itself, as a background job.
//!
//! Q4 writes nothing: it reads the navigation from L0, the coverage of the process register, the
//! handovers of the whole contract, document links, symbols without a parent and translations. Q5
//! is built from the baseline: each source is tied to the models that were made from it, found from
//! the coverage of the register; sources without a model (the plan, requirement documents, other
//! material) are marked with the reason. The person reviews and approves both.

use axum::{
    body::Bytes,
    extract::{Path as ApiPath, State},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeSet, sync::Arc};
use uuid::Uuid;

use crate::{
    AppState,
    analysis_job::{authorize, ids, reply},
    consolidation_job,
    ims_workflow::{self, QaRunInputs},
    l0_job,
    phase_job::{self, Recorded, open_session},
    pilot_job, projects,
};

const PHASE: &str = "q4_q5";
const ARTIFACT: &str = "QA-AUTO";

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Request {
    provider: String,
    model: String,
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
    let inputs = match ims_workflow::qa_inputs(&data, project_id, run_id) {
        Ok(inputs) => inputs,
        Err(message) => return reply(StatusCode::CONFLICT, json!({"error": message})),
    };
    phase_job::start(data.clone(), project_id, run_id, PHASE, ARTIFACT, "Slutkontrollerna körs redan", async move {
        check_and_map(&state, &data, project_id, run_id, &request, inputs).await
    })
}

/// `GET .../qa-run`: how the job is going, and its result when it is done.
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
// Pure parts
// ---------------------------------------------------------------------------------------------

/// Mirrors what the gate demands of a passing coverage check: every register row found, under a
/// model that L0 reaches.
fn coverage_passes(value: &Value) -> bool {
    let data = &value["data"];
    data["allPass"].as_bool() == Some(true)
        && data["rows"].as_array().is_some_and(|rows| {
            !rows.is_empty()
                && data["total"].as_u64() == Some(rows.len() as u64)
                && data["passCount"].as_u64() == Some(rows.len() as u64)
                && rows.iter().all(|row| {
                    row["pass"].as_bool() == Some(true)
                        && row["covered"].as_bool() == Some(true)
                        && row["reachableFromRoot"].as_bool() == Some(true)
                        && row["matches"].as_array().is_some_and(|matches| {
                            !matches.is_empty() && matches.iter().all(|item| item["modelId"].as_str().is_some())
                        })
                })
        })
}

/// The models each register title was found under, from the coverage check's rows.
fn models_by_title(value: &Value) -> Vec<(String, Vec<String>)> {
    value["data"]["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let title = row["expected"]["title"].as_str()?.to_owned();
            let models = row["matches"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|item| item["modelId"].as_str().map(str::to_owned))
                .collect();
            Some((title, models))
        })
        .collect()
}

/// The name the baseline source index gives a source.
fn source_name(index: &Value, source_id: &str) -> String {
    index["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|entry| entry["sourceId"].as_str() == Some(source_id))
        .and_then(|entry| entry["name"].as_str())
        .unwrap_or("Underlag")
        .to_owned()
}

/// One row of the source map: how a source is carried by the models, or why it is not.
#[derive(Debug, PartialEq)]
struct SourceRow {
    source_id: String,
    name: String,
    model_ids: Vec<String>,
    processes: Vec<String>,
    note: String,
}

impl SourceRow {
    fn exception(&self) -> bool {
        self.model_ids.is_empty()
    }
}

/// Ties each source to the models of the register processes made from it. A model that L0 does not
/// reach (`allowed`) is left out, since the gate only accepts models of the IMS.
fn source_rows(
    source_ids: &[String],
    plan_id: &str,
    register: &[(String, String)],
    found: &[(String, Vec<String>)],
    other_sources: &Value,
    index: &Value,
    allowed: &BTreeSet<String>,
) -> Vec<SourceRow> {
    source_ids
        .iter()
        .map(|source_id| {
            let name = source_name(index, source_id);
            let processes: Vec<String> =
                register.iter().filter(|(_, source)| source == source_id).map(|(title, _)| title.clone()).collect();
            let mut model_ids: Vec<String> = Vec::new();
            for title in &processes {
                for (found_title, models) in found {
                    if found_title == title {
                        for model in models {
                            if allowed.contains(model) && !model_ids.contains(model) && model_ids.len() < 32 {
                                model_ids.push(model.clone());
                            }
                        }
                    }
                }
            }
            let other = other_sources
                .as_array()
                .into_iter()
                .flatten()
                .find(|item| item["sourceId"].as_str() == Some(source_id));
            let note = if !model_ids.is_empty() {
                format!("Ligger till grund för processerna: {}.", processes.join(", "))
            } else if source_id == plan_id {
                "Planen och uppdraget gäller hela ledningssystemet och ligger till grund för områdena; den hör inte till någon enskild modell.".to_owned()
            } else if let Some(other) = other {
                format!(
                    "Inte en processbeskrivning ({}): {} Källa för hela ledningssystemet, ingen enskild modell motsvarar den.",
                    other["kind"].as_str().unwrap_or("annat underlag"),
                    other["reason"].as_str().unwrap_or("bedömd vid genomläsningen.")
                )
            } else if !processes.is_empty() {
                format!("Processerna {} hittades inte som modeller och dokumentet kunde inte knytas till någon.", processes.join(", "))
            } else {
                "Dokumentet beskriver ingen process i processregistret och hör därför inte till någon modell.".to_owned()
            };
            SourceRow { source_id: source_id.clone(), name, model_ids, processes, note }
        })
        .collect()
}

/// The map as text. It names every source with its ID, since the gate matches the IDs in the text.
fn source_map(rows: &[SourceRow]) -> String {
    let mut text = String::from(
        "# Källkarta (Q5)\n\nVarje källa i den låsta utgångspunkten, med de modeller den ligger till grund för. \
         Kopplingen är hämtad ur processregistret och Q4-kontrollen av täckningen.\n\n\
         | Källa | ID | Modeller | Anteckning |\n|---|---|---|---|\n",
    );
    for row in rows {
        let models = if row.exception() {
            "–".to_owned()
        } else {
            format!("{} modell{}", row.model_ids.len(), if row.model_ids.len() == 1 { "" } else { "er" })
        };
        let cell = |value: &str| value.replace('|', "/").replace('\n', " ");
        text.push_str(&format!("| {} | {} | {} | {} |\n", cell(&row.name), row.source_id, models, cell(&row.note)));
    }
    text
}

// ---------------------------------------------------------------------------------------------
// The job
// ---------------------------------------------------------------------------------------------

async fn check_and_map(
    state: &Arc<AppState>,
    data: &std::path::Path,
    project_id: Uuid,
    run_id: Uuid,
    request: &Request,
    inputs: QaRunInputs,
) -> Result<Value, String> {
    let session_id = open_session(state, project_id, run_id, &request.provider, &request.model, PHASE, &inputs.repository_id).await?;
    let tools = Recorded { state, data: data.to_path_buf(), session_id, repository_id: inputs.repository_id.clone() };
    let repo = json!({"repositoryId": inputs.repository_id});
    let with = |extra: Value| {
        let mut base = repo.clone();
        for (key, value) in extra.as_object().into_iter().flatten() {
            base[key] = value.clone();
        }
        base
    };
    let mut problems: Vec<String> = Vec::new();
    let mut steps: Vec<String> = Vec::new();
    let mut checks: Vec<Value> = Vec::new();
    let root = inputs.l0_model_id.as_str();
    let (expected_models, expected_edges) = l0_job::expected(&inputs.areas);

    // Q4 writes nothing.
    phase_job::progress(project_id, run_id, PHASE, "Q4: kontrollerar att allt går att nå från L0 …");
    let navigation = phase_job::check(
        &tools, project_id, run_id, "get_navigation_tree", with(json!({"rootModelId": root})), None,
        |_, value, _| l0_job::navigation_passes(value, root, &expected_models, &expected_edges),
    )
    .await?;
    if !navigation.passed {
        problems.push("Navigeringen från L0 når inte alla modeller.".into());
    }
    checks.push(navigation.json);

    phase_job::progress(project_id, run_id, PHASE, "Q4: kontrollerar att varje process i registret har en modell …");
    let expected: Vec<Value> = inputs.register.iter().map(|(title, _)| json!({"title": title})).collect();
    let found = std::sync::Mutex::new(Value::Null);
    let coverage = phase_job::check(
        &tools, project_id, run_id, "verify_process_coverage", with(json!({"expected": expected, "rootModelId": root})), None,
        |_, value, _| {
            *found.lock().unwrap_or_else(|e| e.into_inner()) = value.clone();
            coverage_passes(value)
        },
    )
    .await?;
    let by_title = models_by_title(&found.lock().unwrap_or_else(|e| e.into_inner()));
    if !coverage.passed {
        let missing: Vec<&str> = inputs
            .register
            .iter()
            .filter(|(title, _)| !by_title.iter().any(|(found, models)| found == title && !models.is_empty()))
            .map(|(title, _)| title.as_str())
            .collect();
        problems.push(if missing.is_empty() {
            "Alla processer i registret finns men några nås inte från L0.".to_owned()
        } else {
            format!("Dessa processer i registret saknar en modell med samma titel: {}.", missing.join(", "))
        });
    }
    checks.push(coverage.json);

    phase_job::progress(project_id, run_id, PHASE, "Q4: kontrollerar överlämningarna …");
    if inputs.handoffs.is_empty() {
        let discovered: Vec<&String> = inputs.areas.iter().flat_map(|area| area.detail_model_ids.iter()).take(20).collect();
        let (done, none) =
            pilot_job::check_handoffs(&tools, project_id, run_id, with(json!({"autoDiscover": {"modelIds": discovered}}))).await?;
        if !done.passed && !none {
            problems.push("Överlämningarna mellan modellerna godkändes inte.".into());
        }
        checks.push(done.json);
    } else {
        let contract: Vec<Value> = inputs
            .handoffs
            .iter()
            .map(|(object, producer, consumer)| json!({"producerModelId": producer, "consumerModelId": consumer, "title": object}))
            .collect();
        let done = phase_job::check(&tools, project_id, run_id, "verify_handoffs", with(json!({"contract": contract})), None, consolidation_job::passes).await?;
        if !done.passed {
            problems.push("Överlämningarna mot hela kontraktet godkändes inte.".into());
        }
        checks.push(done.json);
    }

    phase_job::progress(project_id, run_id, PHASE, "Q4: kontrollerar dokumentlänkar, symboler och översättningar …");
    let documents = phase_job::check(&tools, project_id, run_id, "verify_document_links", with(json!({})), None, consolidation_job::passes).await?;
    if !documents.passed {
        problems.push("Dokumentlänkarna godkändes inte.".into());
    }
    checks.push(documents.json);
    let orphans = phase_job::check(&tools, project_id, run_id, "list_orphan_symbols", with(json!({})), None, consolidation_job::passes).await?;
    if !orphans.passed {
        problems.push("Det finns symboler som inte används på någon modell.".into());
    }
    checks.push(orphans.json);
    let languages = &inputs.language_ids;
    let translated: &[String] = if languages.len() > 1 { &languages[1..] } else { languages };
    for language in translated {
        let mut args = with(json!({"languageId": language}));
        if languages.len() > 1 {
            args["compareLanguageId"] = json!(languages[0]);
        }
        let done = phase_job::check(&tools, project_id, run_id, "list_untranslated_symbols", args, Some(language.as_str()), consolidation_job::passes).await?;
        if phase_job::is_problem(&done) {
            problems.push("Det finns symboler som inte är översatta.".into());
        }
        checks.push(done.json);
    }

    // Q5: the source map, from what the coverage check found.
    phase_job::progress(project_id, run_id, PHASE, "Q5: bygger källkartan …");
    let index = projects::read_artifact_text(data.to_path_buf(), project_id, "IMS-SOURCE-INDEX.json".to_owned())
        .await
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or(Value::Null);
    let draft = projects::read_artifact_text(data.to_path_buf(), project_id, crate::analysis_job::draft_name(run_id))
        .await
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or(Value::Null);
    let mut allowed = expected_models.clone();
    allowed.insert(root.to_owned());
    let plan_id = inputs.source_ids.first().map(String::as_str).unwrap_or_default();
    let rows = source_rows(&inputs.source_ids, plan_id, &inputs.register, &by_title, &draft["otherSources"], &index, &allowed);
    let linked = rows.iter().filter(|row| !row.exception()).count();
    steps.push(format!("{linked} av {} källor knöts till modeller; resten är markerade med skäl.", rows.len()));

    Ok(json!({
        "checks": checks,
        "mappedSourceIds": inputs.source_ids,
        "sourceMap": source_map(&rows),
        "sourceLinks": rows.iter().map(|row| json!({
            "sourceId": row.source_id, "modelIds": row.model_ids, "note": row.note, "exception": row.exception(),
        })).collect::<Vec<_>>(),
        "sources": rows.iter().map(|row| json!({
            "name": row.name, "processes": row.processes, "linked": !row.exception(), "note": row.note,
        })).collect::<Vec<_>>(),
        "allPassed": problems.is_empty(),
        "problems": problems,
        "steps": steps,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coverage(rows: Value) -> Value {
        let count = rows.as_array().map(Vec::len).unwrap_or(0);
        json!({"data": {"allPass": true, "total": count, "passCount": count, "rows": rows}})
    }

    fn row(title: &str, models: &[&str]) -> Value {
        json!({"expected": {"title": title}, "pass": true, "covered": true, "reachableFromRoot": true,
            "matches": models.iter().map(|m| json!({"modelId": m})).collect::<Vec<_>>()})
    }

    #[test]
    fn coverage_passes_only_when_every_row_is_found_and_reachable() {
        assert!(coverage_passes(&coverage(json!([row("Sälja", &["m1"]), row("Leverera", &["m2"])]))));
        let mut unreachable = row("Leverera", &["m2"]);
        unreachable["reachableFromRoot"] = json!(false);
        assert!(!coverage_passes(&coverage(json!([row("Sälja", &["m1"]), unreachable]))));
        assert!(!coverage_passes(&coverage(json!([row("Sälja", &[])]))));
        assert!(!coverage_passes(&coverage(json!([]))));
    }

    #[test]
    fn the_models_of_each_register_title_are_read_from_the_rows() {
        let value = coverage(json!([row("Sälja", &["m1", "m2"]), row("Leverera", &[])]));
        assert_eq!(
            models_by_title(&value),
            vec![("Sälja".to_owned(), vec!["m1".to_owned(), "m2".to_owned()]), ("Leverera".to_owned(), vec![])]
        );
    }

    #[test]
    fn each_source_is_tied_to_its_models_or_marked_with_the_reason() {
        let ids: Vec<String> = ["plan", "s1", "s2", "s3", "s4"].iter().map(|s| (*s).to_owned()).collect();
        let register: Vec<(String, String)> = vec![
            ("Sälja".into(), "s1".into()), ("Offerera".into(), "s1".into()), ("Fakturera".into(), "s3".into()),
        ];
        let found = vec![
            ("Sälja".to_owned(), vec!["m1".to_owned(), "outside".to_owned()]),
            ("Offerera".to_owned(), vec!["m1".to_owned(), "m2".to_owned()]),
            ("Fakturera".to_owned(), vec![]),
        ];
        let others = json!([{"sourceId": "s2", "kind": "krav", "reason": "ISO 9001 är en standard."}]);
        let index = json!({"entries": [{"sourceId": "s1", "name": "Sälj.docx", "kind": "source"}]});
        let allowed: BTreeSet<String> = ["m1", "m2"].iter().map(|s| (*s).to_owned()).collect();
        let rows = source_rows(&ids, "plan", &register, &found, &others, &index, &allowed);
        assert_eq!(rows[1].name, "Sälj.docx");
        assert_eq!(rows[1].model_ids, vec!["m1", "m2"]);
        assert_eq!(rows.iter().filter(|r| r.exception()).count(), 4);
        assert!(rows[0].exception() && rows[0].note.contains("Planen"));
        assert!(rows[2].exception() && rows[2].note.contains("krav") && rows[2].note.contains("ISO 9001"));
        assert!(rows[3].exception() && rows[3].note.contains("hittades inte som modeller"));
        assert!(rows[4].exception() && rows[4].note.contains("ingen process"));
    }

    #[test]
    fn the_map_names_every_source_by_id_and_keeps_table_cells_apart() {
        let rows = vec![SourceRow {
            source_id: "11111111-1111-4111-8111-111111111111".into(), name: "a|b.docx".into(),
            model_ids: vec!["m".into()], processes: vec![], note: "rad\nbrytning".into(),
        }];
        let text = source_map(&rows);
        assert!(text.contains("11111111-1111-4111-8111-111111111111"));
        assert!(text.contains("| a/b.docx | 11111111-1111-4111-8111-111111111111 | 1 modell | rad brytning |"));
        assert!(!text.contains("{{") && !text.contains("[TODO]"));
    }
}
