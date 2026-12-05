//! `POST /v1/projects/{id}/ims/runs/{run_id}/l0-run`: JAIne builds and checks the top-level map (L0)
//! itself, as a background job.
//!
//! L0 is a three-band map: management on top, the core in the middle, support below. Every area
//! overview (or a lone detail model) and the pilot overview become one chevron, linked down to its
//! model, so the whole IMS can be reached from L0. The model sorts the areas into the bands by name;
//! the rest is fixed. The result is the evidence the L0 gate reads, so the person only approves it.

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
    ims_workflow::{self, L0Area, L0RunInputs},
    phase_job::{self, Recorded, open_session, translate_titles},
    pilot_job, process_design, projects,
};

const PHASE: &str = "l0";
const ARTIFACT: &str = "L0-AUTO";
const DEFAULT_TITLE: &str = "L0 – Verksamhetsöversikt";

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Request {
    provider: String,
    model: String,
    #[serde(default)]
    reasoning_effort: Option<String>,
    /// The title of the L0 model. The page derives it from the project name.
    #[serde(default)]
    title: Option<String>,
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
    let inputs = match ims_workflow::l0_inputs(&data, project_id, run_id) {
        Ok(inputs) => inputs,
        Err(message) => return reply(StatusCode::CONFLICT, json!({"error": message})),
    };
    phase_job::start(data.clone(), project_id, run_id, PHASE, ARTIFACT, "L0 byggs redan", async move {
        build_and_check(&state, &data, project_id, run_id, &request, inputs).await
    })
}

/// `GET .../l0-run`: how the build is going, and its result when it is done.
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
// Pure parts: what L0 has to reach, the bands, and the navigation check
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Band {
    Management,
    Core,
    Support,
}

impl Band {
    fn label(self) -> &'static str {
        match self {
            Self::Management => "Ledning",
            Self::Core => "Kärna",
            Self::Support => "Stöd",
        }
    }
}

/// A model that gets a chevron on L0.
#[derive(Debug, PartialEq)]
struct Top {
    name: String,
    model_id: String,
}

/// The model an area is reached through: its overview, or its lone detail model. The same model
/// is listed once even when two evidence entries (the pilot and its area) name it.
fn tops(areas: &[L0Area]) -> Vec<Top> {
    let mut out: Vec<Top> = Vec::new();
    for area in areas {
        let through: Vec<&String> = match &area.overview_model_id {
            Some(overview) => vec![overview],
            None => area.detail_model_ids.iter().collect(),
        };
        for model_id in through {
            if !out.iter().any(|top| &top.model_id == model_id) {
                out.push(Top { name: area.name.clone(), model_id: model_id.clone() });
            }
        }
    }
    out
}

/// Every model L0 must lead to, and the overview → detail links below the chevrons.
pub(crate) fn expected(areas: &[L0Area]) -> (BTreeSet<String>, BTreeSet<(String, String)>) {
    let mut models = BTreeSet::new();
    let mut edges = BTreeSet::new();
    for area in areas {
        models.extend(area.detail_model_ids.iter().cloned());
        if let Some(overview) = &area.overview_model_id {
            models.insert(overview.clone());
            edges.extend(area.detail_model_ids.iter().map(|detail| (overview.clone(), detail.clone())));
        }
    }
    (models, edges)
}

fn bands_message(names: &[&str]) -> String {
    let list: String = names.iter().enumerate().map(|(i, name)| format!("{}. {name}\n", i + 1)).collect();
    format!(
        "Ett ledningssystem har områdena nedan. Placera varje område i exakt ett av tre band på en \
         toppnivåöversikt:\n\
         - ledning: styrning, strategi, ledarskap, kvalitet, uppföljning och förbättring\n\
         - kärna: det verksamheten gör för sina kunder, från behov till leverans\n\
         - stöd: det som stödjer kärnan, till exempel personal, IT, inköp, ekonomi, juridik och administration\n\
         Anropa inga verktyg. Svara med exakt {} rader i samma ordning, formen `nummer. band`, och inget annat.\n\n{list}",
        names.len()
    )
}

/// One band per area. What the reply does not settle goes to the core, and at least one area is
/// always core: a map without a core cannot be built.
fn parse_bands(reply: &str, count: usize) -> Vec<Band> {
    let mut bands = vec![Band::Core; count];
    for line in reply.lines() {
        let line = line.trim();
        let digits: String = line.chars().take_while(char::is_ascii_digit).collect();
        let rest = line[digits.len()..].trim_start_matches(['.', ')', ':']).trim().to_lowercase();
        let Ok(n) = digits.parse::<usize>() else { continue };
        if !(1..=count).contains(&n) {
            continue;
        }
        if rest.contains("ledning") {
            bands[n - 1] = Band::Management;
        } else if rest.contains("stöd") || rest.contains("stod") {
            bands[n - 1] = Band::Support;
        } else if rest.contains("kärna") || rest.contains("karna") || rest.contains("core") {
            bands[n - 1] = Band::Core;
        }
    }
    if !bands.contains(&Band::Core) {
        bands.fill(Band::Core);
    }
    bands
}

#[derive(Default, Debug)]
struct Navigation {
    models: BTreeSet<String>,
    edges: BTreeSet<(String, String)>,
}

fn walk(node: &Value, navigation: &mut Navigation) -> bool {
    let (Some(model_id), Some(children)) = (node["modelId"].as_str(), node["children"].as_array()) else {
        return false;
    };
    navigation.models.insert(model_id.to_owned());
    children.iter().all(|child| {
        if let Some(child_id) = child["modelId"].as_str() {
            navigation.edges.insert((model_id.to_owned(), child_id.to_owned()));
        }
        walk(child, navigation)
    })
}

/// The tree `get_navigation_tree` returned for `root`, when it is a single tree from that root.
fn read_tree(value: &Value, root: &str) -> Option<Navigation> {
    let roots = value["data"]["roots"].as_array()?;
    if roots.len() != 1 || roots[0]["modelId"].as_str() != Some(root) {
        return None;
    }
    let mut navigation = Navigation::default();
    walk(&roots[0], &mut navigation).then_some(navigation)
}

/// Mirrors what the gate demands of a passing navigation check: one tree from L0, no model without
/// an upward link, and every model and every overview → detail link of the evidence in the tree.
pub(crate) fn navigation_passes(
    value: &Value,
    root: &str,
    models: &BTreeSet<String>,
    edges: &BTreeSet<(String, String)>,
) -> bool {
    value["data"]["missingUpwardLinks"].as_array().is_some_and(Vec::is_empty)
        && read_tree(value, root).is_some_and(|tree| models.is_subset(&tree.models) && edges.is_subset(&tree.edges))
}

/// The names of the chevrons whose model L0 does not lead to.
fn unreached(value: &Value, root: &str, tops: &[Top]) -> Vec<String> {
    let reached = read_tree(value, root).map(|tree| tree.models).unwrap_or_default();
    tops.iter().filter(|top| !reached.contains(&top.model_id)).map(|top| top.name.clone()).collect()
}

// ---------------------------------------------------------------------------------------------
// The job
// ---------------------------------------------------------------------------------------------

fn artifact_name(run_id: Uuid) -> String {
    format!("{ARTIFACT}-{run_id}.json")
}

fn valid_title(title: &str) -> bool {
    let title = title.trim();
    !title.is_empty() && title.len() <= 160 && !title.chars().any(char::is_control)
}

async fn build_and_check(
    state: &Arc<AppState>,
    data: &std::path::Path,
    project_id: Uuid,
    run_id: Uuid,
    request: &Request,
    inputs: L0RunInputs,
) -> Result<Value, String> {
    let tops = tops(&inputs.areas);
    if tops.is_empty() {
        return Err("Det finns inga byggda områden att lägga på L0.".into());
    }
    let (expected_models, expected_edges) = expected(&inputs.areas);
    let language_id = inputs.language_ids.first().cloned().ok_or("Körningen saknar språk")?;
    let title = request.title.as_deref().filter(|title| valid_title(title)).unwrap_or(DEFAULT_TITLE).trim().to_owned();

    let session_id = open_session(state, project_id, run_id, &request.provider, &request.model, PHASE, &inputs.repository_id).await?;
    let tools = Recorded { state, data: data.to_path_buf(), session_id, repository_id: inputs.repository_id.clone() };
    ensure_write_lock(&tools, &inputs.repository_id).await?;
    let names = tools.call("list_languages", json!({"repositoryId": inputs.repository_id})).await.unwrap_or(Value::Null);
    let ask = process_design::Ask {
        state, provider: &request.provider, model: &request.model, repository_id: &inputs.repository_id,
        effort: request.reasoning_effort.as_deref(),
    };

    let mut steps: Vec<String> = Vec::new();
    let mut problems: Vec<String> = Vec::new();
    let earlier: Value = projects::read_artifact_text(data.to_path_buf(), project_id, artifact_name(run_id))
        .await?
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);

    // A model this job created earlier is kept: a second map with the same title is refused.
    let model_id = match earlier["modelId"].as_str() {
        Some(existing) => {
            steps.push("L0-modellen från den tidigare körningen används; bara kontrollerna körs om.".into());
            existing.to_owned()
        }
        None => {
            phase_job::progress(project_id, run_id, PHASE, "Delar in områdena i ledning, kärna och stöd …");
            let labels: Vec<&str> = tops.iter().map(|top| top.name.as_str()).collect();
            let bands = match ask.ask(bands_message(&labels)).await {
                Ok(reply) => parse_bands(&reply, tops.len()),
                Err(_) => {
                    steps.push("Indelningen i band kunde inte avgöras; alla områden lades i kärnan.".into());
                    vec![Band::Core; tops.len()]
                }
            };
            let in_band = |band: Band| -> Vec<&String> {
                tops.iter().zip(&bands).filter(|(_, b)| **b == band).map(|(top, _)| &top.model_id).collect()
            };
            let mut layout = json!({"mode": "threeBand", "coreProcessIds": in_band(Band::Core)});
            for (key, band) in [("managementProcessIds", Band::Management), ("supportProcessIds", Band::Support)] {
                let members = in_band(band);
                if !members.is_empty() {
                    layout[key] = json!(members);
                }
            }
            phase_job::progress(project_id, run_id, PHASE, "Bygger L0 i 2c8 …");
            let created = tools
                .call(
                    "create_process_map",
                    json!({"repositoryId": inputs.repository_id, "languageId": language_id, "title": title, "layout": layout}),
                )
                .await
                .map_err(|e| format!("L0 kunde inte skapas: {e}"))?;
            let model_id = created["data"]["modelId"]
                .as_str()
                .or_else(|| created["data"]["uuid"].as_str())
                .ok_or("L0 skapades men dess ID kunde inte läsas.")?
                .to_owned();
            // The workflow counts a created model only after it has been read back.
            let back = tools
                .call("get_process_overview", json!({"repositoryId": inputs.repository_id, "modelId": model_id}))
                .await
                .map_err(|e| format!("L0 kunde inte läsas tillbaka: {e}"))?;
            if back["data"]["vertexCount"].as_u64().unwrap_or(0) == 0 {
                return Err("L0 blev tom i 2c8.".into());
            }
            let band_names: Vec<Value> = [Band::Management, Band::Core, Band::Support]
                .iter()
                .map(|band| {
                    let members: Vec<&str> =
                        tops.iter().zip(&bands).filter(|(_, b)| *b == band).map(|(top, _)| top.name.as_str()).collect();
                    json!({"band": band.label(), "areas": members})
                })
                .collect();
            let record = json!({"state": "partial", "modelId": model_id, "bands": band_names});
            let _ = projects::write_artifact_text(data.to_path_buf(), project_id, artifact_name(run_id), record.to_string()).await;
            steps.push(format!("L0 \"{title}\" skapades med {} områden och lästes tillbaka.", tops.len()));
            model_id
        }
    };

    phase_job::progress(project_id, run_id, PHASE, "Översätter titlarna …");
    translate_titles(&ask, &tools, &inputs.repository_id, &inputs.language_ids, &names, &mut steps).await?;

    phase_job::progress(project_id, run_id, PHASE, "Kör kontrollerna …");
    let top_ids: Vec<&String> = tops.iter().map(|top| &top.model_id).collect();
    let review = phase_job::check(
        &tools, project_id, run_id, "review_process_model",
        json!({"repositoryId": inputs.repository_id, "modelId": model_id, "detailModelIds": top_ids, "layoutMode": "threeBand"}),
        None, pilot_job::passes,
    )
    .await?;
    if !review.passed {
        problems.push(phase_job::with_findings("Granskningen av L0 hade fel som måste rättas.", &review));
    }
    let seen: Mutex<Value> = Mutex::new(Value::Null);
    let navigation = phase_job::check(
        &tools, project_id, run_id, "get_navigation_tree",
        json!({"repositoryId": inputs.repository_id, "rootModelId": model_id}),
        None,
        |_, value, _| {
            *seen.lock().unwrap_or_else(|e| e.into_inner()) = value.clone();
            navigation_passes(value, &model_id, &expected_models, &expected_edges)
        },
    )
    .await?;
    if !navigation.passed {
        let missing = unreached(&seen.lock().unwrap_or_else(|e| e.into_inner()), &model_id, &tops);
        problems.push(if missing.is_empty() {
            "Navigeringen från L0 når inte alla modeller.".to_owned()
        } else {
            format!("L0 leder inte till: {}.", missing.join(", "))
        });
    }

    let bands = earlier["bands"].clone();
    Ok(json!({
        "modelId": model_id,
        "bands": if bands.is_array() { bands } else { json!([]) },
        "review": review.json,
        "navigation": navigation.json,
        "allPassed": problems.is_empty(),
        "problems": problems,
        "steps": steps,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const L0: &str = "00000000-0000-4000-8000-000000000001";

    fn area(name: &str, details: &[&str], overview: Option<&str>) -> L0Area {
        L0Area {
            name: name.into(),
            detail_model_ids: details.iter().map(|id| (*id).to_owned()).collect(),
            overview_model_id: overview.map(str::to_owned),
        }
    }

    #[test]
    fn an_area_is_reached_through_its_overview_or_its_lone_detail_and_never_twice() {
        let areas = vec![
            area("Sales", &["d1", "d2"], Some("o1")),
            area("Finance", &["d3"], None),
            // The pilot repeats the models of the first area.
            area("Sales", &["d1", "d2"], Some("o1")),
        ];
        let found = tops(&areas);
        let names: Vec<(&str, &str)> = found.iter().map(|t| (t.name.as_str(), t.model_id.as_str())).collect();
        assert_eq!(names, vec![("Sales", "o1"), ("Finance", "d3")]);
        let (models, edges) = expected(&areas);
        assert_eq!(models.len(), 4);
        assert!(edges.contains(&("o1".to_owned(), "d2".to_owned())));
        assert_eq!(edges.len(), 2);
    }

    #[test]
    fn the_replies_about_bands_are_read_line_by_line_and_a_core_is_always_kept() {
        let bands = parse_bands("1. kärna\n2) Ledning\n3: stöd\nnoise\n9. stöd", 4);
        assert_eq!(bands, vec![Band::Core, Band::Management, Band::Support, Band::Core]);
        // Everything outside the core would leave a map without one.
        assert_eq!(parse_bands("1. stöd\n2. ledning", 2), vec![Band::Core, Band::Core]);
        assert_eq!(parse_bands("", 3), vec![Band::Core; 3]);
    }

    fn tree(children: Value) -> Value {
        json!({"data": {"roots": [{"modelId": L0, "children": children}], "missingUpwardLinks": []}})
    }

    #[test]
    fn navigation_must_reach_every_model_and_every_overview_link() {
        let models: BTreeSet<String> = ["o1", "d1", "d2"].iter().map(|s| (*s).to_owned()).collect();
        let edges: BTreeSet<(String, String)> =
            [("o1", "d1"), ("o1", "d2")].iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect();
        let whole = tree(json!([{"modelId": "o1", "children": [
            {"modelId": "d1", "children": []}, {"modelId": "d2", "children": []}]}]));
        assert!(navigation_passes(&whole, L0, &models, &edges));
        let partial = tree(json!([{"modelId": "o1", "children": [{"modelId": "d1", "children": []}]}]));
        assert!(!navigation_passes(&partial, L0, &models, &edges));
        let mut missing_link = whole.clone();
        missing_link["data"]["missingUpwardLinks"] = json!([{"modelId": "x"}]);
        assert!(!navigation_passes(&missing_link, L0, &models, &edges));
        // A tree that starts somewhere else is not L0's.
        assert!(!navigation_passes(&whole, "other", &models, &edges));
    }

    #[test]
    fn what_l0_does_not_reach_is_named_by_area() {
        let tops = vec![
            Top { name: "Sales".into(), model_id: "o1".into() },
            Top { name: "Finance".into(), model_id: "d3".into() },
        ];
        let value = tree(json!([{"modelId": "o1", "children": []}]));
        assert_eq!(unreached(&value, L0, &tops), vec!["Finance".to_owned()]);
        assert_eq!(unreached(&Value::Null, L0, &tops).len(), 2);
    }
}
