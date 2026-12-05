//! `POST /v1/projects/{id}/ims/runs/{run_id}/delivery-run`: JAIne writes the delivery summary itself.
//!
//! The summary and the tasks that people keep are put together from what the phases before found
//! (the saved reports of the pilot, Expansion, L0 and consolidation): what was built, what passed and
//! what is left to a person. Nothing is written to 2c8 and no model is asked, so the text states
//! only what the reports state. The person reads it, may adjust it, and sends it for approval.

use axum::{
    body::Bytes,
    extract::{Path as ApiPath, State},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use uuid::Uuid;

use crate::{
    AppState,
    analysis_job::{authorize, ids, reply},
    ims_workflow, phase_job, projects,
};

const PHASE: &str = "delivery";
const ARTIFACT: &str = "DELIVERY-AUTO";

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Request {
    /// The name of the target repository, as the person knows it.
    #[serde(default)]
    repository_name: String,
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
    let request = if body.is_empty() {
        Request { repository_name: String::new() }
    } else {
        match serde_json::from_slice::<Request>(&body) {
            Ok(request) => request,
            Err(_) => return reply(StatusCode::BAD_REQUEST, json!({"error": "Ogiltig begäran"})),
        }
    };
    let Some(data) = state.project_data.clone() else {
        return reply(StatusCode::SERVICE_UNAVAILABLE, json!({"error": "Project storage unavailable"}));
    };
    let runs = match ims_workflow::delivery_inputs(&data, project_id, run_id) {
        Ok(runs) => runs,
        Err(message) => return reply(StatusCode::CONFLICT, json!({"error": message})),
    };
    phase_job::start(data.clone(), project_id, run_id, PHASE, ARTIFACT, "Leveransen sammanställs redan", async move {
        phase_job::progress(project_id, run_id, PHASE, "Läser rapporterna från de tidigare stegen …");
        let reports = Reports::read(&data, project_id, &runs).await?;
        phase_job::progress(project_id, run_id, PHASE, "Sammanställer leveransen …");
        Ok(compose(&reports, &request.repository_name))
    })
}

/// `GET .../delivery-run`: how the job is going, and its result when it is done.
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

/// The saved report of each earlier phase, the newest one found. `Null` where a phase left none.
struct Reports {
    pilot: Value,
    expansion: Value,
    l0: Value,
    consolidation: Value,
}

impl Reports {
    async fn read(data: &std::path::Path, project_id: Uuid, runs: &[Uuid]) -> Result<Self, String> {
        async fn newest(data: &std::path::Path, project_id: Uuid, runs: &[Uuid], artifact: &str) -> Result<Value, String> {
            for run in runs.iter().rev() {
                if let Some(text) = projects::read_artifact_text(data.to_path_buf(), project_id, format!("{artifact}-{run}.json")).await? {
                    if let Ok(value) = serde_json::from_str(&text) {
                        return Ok(value);
                    }
                }
            }
            Ok(Value::Null)
        }
        Ok(Self {
            pilot: newest(data, project_id, runs, "PILOT-AUTO").await?,
            expansion: newest(data, project_id, runs, "EXPANSION-AUTO").await?,
            l0: newest(data, project_id, runs, "L0-AUTO").await?,
            consolidation: newest(data, project_id, runs, "CONSOLIDATION-AUTO").await?,
        })
    }
}

fn count(value: &Value) -> usize {
    value.as_array().map_or(0, Vec::len)
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The delivery text from the reports. Pure, so it can be tested.
fn compose(reports: &Reports, repository_name: &str) -> Value {
    let mut sentences = Vec::new();
    let mut tasks: Vec<String> = Vec::new();
    let name = repository_name.trim();
    sentences.push(if name.is_empty() {
        "IMS:et är byggt och kontrollerat av JAIne.".to_owned()
    } else {
        format!("IMS:et i {name} är byggt och kontrollerat av JAIne.")
    });
    let phases = [
        ("Piloten", &reports.pilot),
        ("Expansionen", &reports.expansion),
        ("L0", &reports.l0),
        ("Konsolideringen", &reports.consolidation),
    ];
    let pilot_models = count(&reports.pilot["detailModelIds"]);
    if pilot_models > 0 {
        let area = reports.pilot["pilotArea"].as_str().filter(|a| !a.is_empty());
        sentences.push(format!(
            "Piloten byggde {}{}.",
            plural(pilot_models, "detaljprocess", "detaljprocesser"),
            area.map(|a| format!(" för området {a}")).unwrap_or_default()
        ));
    }
    let areas: Vec<&Value> = reports.expansion["areas"].as_array().into_iter().flatten().collect();
    if !areas.is_empty() {
        let built = areas.iter().filter(|a| a["disposition"] != "outOfScope").count();
        let models: usize = areas.iter().map(|a| count(&a["detailModelIds"])).sum();
        let skipped: Vec<String> = areas
            .iter()
            .filter(|a| a["disposition"] == "outOfScope")
            .map(|a| format!("{} ({})", a["name"].as_str().unwrap_or("område"), a["reason"].as_str().unwrap_or("utanför omfattning")))
            .collect();
        let mut text = format!(
            "Expansionen byggde {} med {}",
            plural(built, "område", "områden"),
            plural(models, "detaljprocess", "detaljprocesser")
        );
        if !skipped.is_empty() {
            text.push_str(&format!("; utanför omfattning: {}", skipped.join(", ")));
        }
        sentences.push(format!("{text}."));
    }
    let bands = count(&reports.l0["bands"]);
    if bands > 0 {
        sentences.push(format!("L0 är byggd i {}.", plural(bands, "nivå", "nivåer")));
    }
    let linked = count(&reports.consolidation["processModels"]);
    if linked > 0 {
        sentences.push(format!("Konsolideringen kopplade {} till sina modeller.", plural(linked, "process", "processer")));
    }
    let reported: Vec<&str> = phases.iter().filter(|(_, r)| !r.is_null()).map(|(n, _)| *n).collect();
    let missing: Vec<&str> = phases.iter().filter(|(_, r)| r.is_null()).map(|(n, _)| *n).collect();
    if !missing.is_empty() {
        sentences.push(format!("Ingen sparad rapport finns för: {}.", missing.join(", ")));
        tasks.push(format!("Kontrollera själv det som {} gjorde; JAIne har ingen sparad rapport från det steget.", missing.join(", ")));
    }
    let mut open = 0;
    for (label, report) in phases {
        for problem in report["problems"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            open += 1;
            tasks.push(format!("{label}: {problem}"));
        }
        for note in report["notes"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            tasks.push(format!("{label}: {note}"));
        }
    }
    sentences.push(if reported.is_empty() {
        "Det finns inga rapporter att sammanfatta.".to_owned()
    } else if open == 0 {
        "Alla kontroller i de rapporterade stegen är godkända.".to_owned()
    } else {
        format!("{} kvarstår att åtgärda eller bedöma; de står under uppgifter nedan.", plural(open, "anmärkning", "anmärkningar"))
    });
    // Always true of a delivery from a model: the content needs an owner and a reader.
    tasks.push("Låt verksamheten läsa igenom processerna, rollerna och affärsobjekten och besluta vad som ska ändras.".into());
    tasks.push("Utse en ansvarig för att hålla modellerna och dokumentlänkarna aktuella.".into());
    json!({
        "summary": sentences.join(" "),
        "humanTasks": tasks.iter().map(|t| format!("- {t}")).collect::<Vec<_>>().join("\n"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_states_what_the_reports_state_and_leaves_open_points_to_people() {
        let reports = Reports {
            pilot: json!({"pilotArea": "Sales", "detailModelIds": ["a", "b"], "problems": []}),
            expansion: json!({"areas": [
                {"name": "Delivery", "disposition": "built", "detailModelIds": ["c", "d", "e"]},
                {"name": "Legal", "disposition": "outOfScope", "reason": "Bara krav", "detailModelIds": []}], "problems": ["Delivery: en roll saknas."]}),
            l0: json!({"bands": [1, 2, 3], "problems": []}),
            consolidation: Value::Null,
        };
        let out = compose(&reports, "Mitt IMS");
        let summary = out["summary"].as_str().unwrap();
        assert!(summary.contains("IMS:et i Mitt IMS"));
        assert!(summary.contains("2 detaljprocesser för området Sales"));
        assert!(summary.contains("1 område med 3 detaljprocesser; utanför omfattning: Legal (Bara krav)"));
        assert!(summary.contains("L0 är byggd i 3 nivåer"));
        assert!(summary.contains("Ingen sparad rapport finns för: Konsolideringen"));
        assert!(summary.contains("1 anmärkning kvarstår"));
        let tasks = out["humanTasks"].as_str().unwrap();
        assert!(tasks.contains("- Expansionen: Delivery: en roll saknas."));
        assert!(tasks.contains("Konsolideringen gjorde"));
        assert!(!tasks.is_empty() && !summary.is_empty());
    }

    #[test]
    fn an_empty_history_still_gives_a_sendable_delivery() {
        let none = || Value::Null;
        let out = compose(&Reports { pilot: none(), expansion: none(), l0: none(), consolidation: none() }, "");
        assert!(!out["summary"].as_str().unwrap().trim().is_empty());
        assert!(out["humanTasks"].as_str().unwrap().contains("Utse en ansvarig"));
    }
}
