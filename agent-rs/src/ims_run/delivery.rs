//! What JAIne does itself towards the delivery, where the model decides nothing: it builds
//! the main process map from the register, reviews the models written after their last
//! review and checks that the finished tree is the one the register describes.

use serde_json::{Map, Value, json};

use super::agent::{
    Drive, default_language, document_review_of, navigation_models_of, offered,
    process_coverage_of, record_review, register_build_evidence, review_of,
};
use super::engine::Mode;
use super::gate::Backend;
use super::gate::{Outcome, RunHandle};
use super::store::{WorkAction, WorkItem};
use crate::LlmProvider;

/// The name of the main process map (L0), whatever the register calls its overview.
pub(crate) const START_MAP: &str = "Huvudprocesskarta";

/// A core flow alternates business objects and core processes, this far apart.
const FLOW_STEP: i64 = 208;

/// Where the boxes of each band stand on the main process map.
const BANDS: [(&str, i64); 3] = [("management", 8), ("core", 153), ("support", 313)];

fn handle<'a, P: LlmProvider, B: Backend>(d: &'a Drive<'_, P, B>) -> RunHandle<'a, B> {
    RunHandle {
        store: d.store,
        backend: d.backend,
        run_id: &d.job.run_id,
        epoch: d.job.epoch,
        call_timeout: d.call_timeout,
    }
}

pub(super) fn parsed(value: Value) -> Value {
    match value {
        Value::String(text) => serde_json::from_str(&text).unwrap_or(Value::String(text)),
        value => value,
    }
}

/// One write or read through the gate. The answer, or why there is none.
async fn call<B: Backend>(
    handle: &RunHandle<'_, B>,
    tool: &str,
    args: Value,
) -> Result<Value, String> {
    let args: Map<String, Value> = args.as_object().cloned().unwrap_or_default();
    match handle.execute(tool, args, true).await {
        Outcome::Done { result, .. } => Ok(parsed(result)),
        Outcome::Unknown { reason, .. } => Err(format!(
            "Oklart om en ändring blev gjord ({reason}). Inga fler ändringar före kontroll."
        )),
        other => Err(format!("{tool} misslyckades: {}", other.for_model(tool))),
    }
}

fn created_id(result: &Value) -> Option<String> {
    [
        "/data/uuid",
        "/data/model/uuid",
        "/data/symbolId",
        "/uuid",
        "/symbolId",
    ]
    .iter()
    .find_map(|path| result.pointer(path).and_then(Value::as_str))
    .map(str::to_owned)
}

/// The symbols a model is broken down from.
fn breakdown_symbols(result: &Value) -> Vec<String> {
    result
        .get("breakdowns")
        .or_else(|| result.pointer("/data/breakdowns"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.pointer("/symbol/uuid").and_then(Value::as_str))
        .map(str::to_owned)
        .collect()
}

/// Builds the main process map when it is the item at work: a general model with one box of
/// its own for every area of the register, broken down to the model of that area. Says whether
/// the item was finished. What is there already is kept, so that it can be run again.
pub(super) async fn build_start_map<P: LlmProvider, B: Backend>(
    d: &Drive<'_, P, B>,
    mode: Mode,
) -> Result<bool, String> {
    let (store, run_id, epoch) = (d.store, d.job.run_id.as_str(), d.job.epoch);
    let failed = |why: &str| format!("JAIne kunde inte bygga {START_MAP}. {why}");
    if mode == Mode::Reconcile
        || ![
            "create_process_model",
            "create_symbol",
            "reuse_symbol",
            "link_breakdown",
        ]
        .iter()
        .all(|tool| offered(d, tool))
    {
        return Ok(false);
    }
    let Some(item) = store.active_work_item(run_id).ok().flatten() else {
        return Ok(false);
    };
    if item.kind != "L0" {
        return Ok(false);
    }
    let items = store.work_items(run_id).map_err(|e| e.to_string())?;
    let areas: Vec<&WorkItem> = items
        .iter()
        .filter(|area| area.parent.as_deref() == Some(item.id.as_str()))
        .collect();
    if areas.is_empty() || areas.iter().any(|area| area.model_id.is_none()) {
        return Ok(false);
    }
    let view = store
        .view(run_id)
        .map_err(|e| e.to_string())?
        .ok_or("run not found")?;
    let Some(repository) = view.repository_id.clone() else {
        return Ok(false);
    };
    let language = default_language(d, &repository)
        .await
        .ok_or_else(|| failed("Repots standardspråk kunde inte läsas."))?;
    let line = format!("Bygger {START_MAP} från processregistret");
    let _ = store.activity(run_id, epoch, "step.progress", &line, json!({}));
    let handle = handle(d);
    let model = match item.model_id.clone() {
        Some(model) => model,
        None => {
            let made = call(
                &handle,
                "create_process_model",
                json!({"repositoryId": repository, "title": START_MAP, "languageId": language, "modelType": "general"}),
            )
            .await
            .map_err(|why| failed(&why))?;
            created_id(&made).ok_or_else(|| failed("Modellens id saknas i svaret."))?
        }
    };
    let canvas = call(
        &handle,
        "list_canvas_vertices",
        json!({"repositoryId": repository, "modelId": model, "fields": "uuid,symbol", "maxResults": "500"}),
    )
    .await
    .map_err(|why| failed(&why))?
    .to_string();
    // The core flow, when the register names what is handed over.
    let objects: Vec<String> = super::context::register_entries(store, &view)
        .into_iter()
        .flatten()
        .filter(|entry| entry["level"] == "L0" && item.form == "flow")
        .flat_map(|entry| {
            super::register::core_objects(&entry)
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect();
    // The core boxes placed now, in flow order.
    let mut core = Vec::new();
    for (band, y) in BANDS {
        let in_band = areas
            .iter()
            .filter(|area| area.band.as_deref().unwrap_or("core") == band);
        for (column, area) in (0i64..).zip(in_band) {
            let below = area.model_id.as_deref().unwrap_or_default();
            // A model without any link may answer with an error; then it has none.
            let links = call(
                &handle,
                "get_breakdowns",
                json!({"repositoryId": repository, "modelId": below}),
            )
            .await
            .map(|read| breakdown_symbols(&read))
            .unwrap_or_default();
            if links.iter().any(|symbol| canvas.contains(symbol.as_str())) {
                continue;
            }
            // A symbol of its own: one that is shared would break the tree.
            let made = call(
                &handle,
                "create_symbol",
                json!({"repositoryId": repository, "title": area.name, "languageId": language, "objectType": "process", "forceCreate": true}),
            )
            .await
            .map_err(|why| failed(&why))?;
            let symbol =
                created_id(&made).ok_or_else(|| failed("Symbolens id saknas i svaret."))?;
            call(
                &handle,
                "reuse_symbol",
                json!({"repositoryId": repository, "modelId": model, "symbolId": symbol, "languageId": language, "objectType": "process", "x": if band == "core" && !objects.is_empty() { 148 + FLOW_STEP * column } else { 80 + 130 * column }, "y": y}),
            )
            .await
            .map_err(|why| failed(&why))?;
            if band == "core" {
                core.push(symbol.clone());
            }
            call(
                &handle,
                "link_breakdown",
                json!({"repositoryId": repository, "detailModelId": below, "overviewSymbolId": symbol}),
            )
            .await
            .map_err(|why| failed(&why))?;
        }
    }
    // A flow that was only partly drawn before is left to the review.
    let core_areas = areas
        .iter()
        .filter(|area| area.band.as_deref().unwrap_or("core") == "core")
        .count();
    if core_areas > 0 && core.len() == core_areas && objects.len() == core_areas + 1 {
        draw_flow(&handle, &repository, &model, &language, &objects, &core)
            .await
            .map_err(|why| failed(&why))?;
    }
    let Some(review) = review_of(d, &handle, &view, &model, Some(&item.form)).await else {
        return Ok(false);
    };
    record_review(store, &view, mode, epoch, &review, Some(&model)).map_err(str::to_owned)?;
    // Findings and titles missing in a language are left to the model, on the same map.
    if store.translations_open(run_id, &model) {
        return Ok(false);
    }
    let finished = store.change_work_item(
        run_id,
        epoch,
        WorkAction::Finish {
            model: &model,
            explanation: Some("Huvudprocesskartan är byggd av JAIne ur processregistret."),
            advance: false,
        },
    );
    if finished.is_ok() {
        let _ = register_build_evidence(store, run_id, epoch);
    }
    Ok(finished.is_ok())
}

/// The business objects of the core flow and the FLOW through the core boxes.
pub(super) async fn draw_flow<B: Backend>(
    handle: &RunHandle<'_, B>,
    repository: &str,
    model: &str,
    language: &str,
    objects: &[String],
    core: &[String],
) -> Result<(), String> {
    let mut placed = Vec::new();
    for (column, title) in (0i64..).zip(objects) {
        let made = call(
            handle,
            "create_symbol",
            json!({"repositoryId": repository, "title": title, "languageId": language, "objectType": "businessObject"}),
        )
        .await?;
        let symbol = created_id(&made).ok_or("Affärsobjektets id saknas i svaret.")?;
        call(
            handle,
            "reuse_symbol",
            json!({"repositoryId": repository, "modelId": model, "symbolId": symbol, "languageId": language, "objectType": "businessObject", "x": 80 + FLOW_STEP * column, "y": 169}),
        )
        .await?;
        placed.push(symbol);
    }
    let canvas = call(
        handle,
        "list_canvas_vertices",
        json!({"repositoryId": repository, "modelId": model, "fields": "uuid,symbol", "maxResults": "500"}),
    )
    .await?;
    let vertex = |symbol: &str| {
        canvas["data"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|row| row["symbol"]["uuid"] == symbol)
            .and_then(|row| row["uuid"].as_str())
            .map(str::to_owned)
            .ok_or("En ruta i flödet hittades inte på kartan.")
    };
    for (step, process) in core.iter().enumerate() {
        let at = vertex(process)?;
        for (from, to) in [
            (vertex(&placed[step])?, at.clone()),
            (at.clone(), vertex(&placed[step + 1])?),
        ] {
            call(
                handle,
                "create_canvas_edge",
                json!({"repositoryId": repository, "modelId": model, "fromVertexId": from, "toVertexId": to, "languageId": language, "edgeType": "flow"}),
            )
            .await?;
        }
    }
    Ok(())
}

/// Where the tree differs from the register: a model that does not lie under its own parent,
/// or one under the main process map that belongs further down.
pub(crate) fn tree_problems(items: &[WorkItem], result: &Value) -> Vec<String> {
    let Some(roots) = result
        .pointer("/data/roots")
        .or_else(|| result.get("roots"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    let Some(start) = items.iter().find(|item| item.kind == "L0") else {
        return Vec::new();
    };
    let mut links = std::collections::HashSet::new();
    let mut stack: Vec<&Value> = roots.iter().collect();
    let mut seen = 0;
    while let Some(node) = stack.pop() {
        seen += 1;
        if seen > 10_000 {
            break;
        }
        for child in node["children"].as_array().into_iter().flatten() {
            if let (Some(parent), Some(below)) =
                (node["modelId"].as_str(), child["modelId"].as_str())
            {
                links.insert((parent, below));
            }
            stack.push(child);
        }
    }
    let item_of = |model: &str| items.iter().find(|i| i.model_id.as_deref() == Some(model));
    let model_of = |id: &str| {
        items
            .iter()
            .find(|item| item.id == id)
            .and_then(|item| item.model_id.as_deref())
    };
    let mut problems = Vec::new();
    for item in items {
        let (Some(model), Some(parent)) = (item.model_id.as_deref(), item.parent.as_deref()) else {
            continue;
        };
        if let Some(above) = model_of(parent)
            && !links.contains(&(above, model))
        {
            problems.push(format!("\"{}\" does not lie under its parent", item.name));
        }
    }
    for (above, below) in &links {
        if start.model_id.as_deref() == Some(*above)
            && let Some(item) = item_of(below)
            && item.parent.as_deref() != Some(start.id.as_str())
        {
            problems.push(format!(
                "\"{}\" lies directly under the main process map, but belongs further down",
                item.name
            ));
        }
    }
    problems.sort();
    problems
}

/// Before the delivery is asked for: reviews every model whose review is older than the last
/// write, and reads the checks the delivery needs. The model decides nothing there, and doing
/// it through the model took half an hour on a large register. Flow maps are left to the
/// agent, which knows their detail models. Returns what the agent has to correct.
pub(super) async fn prepare<P: LlmProvider, B: Backend>(
    d: &Drive<'_, P, B>,
    mode: Mode,
) -> Result<Vec<String>, &'static str> {
    let (store, run_id, epoch) = (d.store, d.job.run_id.as_str(), d.job.epoch);
    let mut wrong = Vec::new();
    let (Ok(Some(view)), Ok(items)) = (store.view(run_id), store.work_items(run_id)) else {
        return Ok(wrong);
    };
    if mode == Mode::Reconcile || items.is_empty() || items.iter().any(|item| item.status != "done")
    {
        return Ok(wrong);
    }
    let stale: Vec<(String, Option<&str>)> = store
        .stale_models(run_id)
        .into_iter()
        .filter_map(|model| {
            let item = items
                .iter()
                .find(|item| item.model_id.as_deref() == Some(model.as_str()));
            // The main process map is JAIne's own, whatever its form.
            if let Some(item) = item.filter(|item| item.kind == "L0") {
                return Some((model, Some(item.form.as_str())));
            }
            match item.map(|item| item.form.as_str()) {
                Some("flow") => None,
                Some("grouping") => Some((model, Some("grouping"))),
                _ => Some((model, None)),
            }
        })
        .collect();
    let handle = handle(d);
    let progress = |line: &str| {
        let _ = store.activity(run_id, epoch, "step.progress", line, json!({}));
    };
    let mut faulty = Vec::new();
    for (index, (model, kind)) in stale.iter().enumerate() {
        if d.job.cancel.is_cancelled() {
            return Ok(wrong);
        }
        if index % 10 == 0 {
            progress(&format!(
                "Granskar modellerna inför leveransen: {index} av {}",
                stale.len()
            ));
        }
        // A review that fails is left stale, and the refusal of the decision says so.
        if let Some(review) = review_of(d, &handle, &view, model, *kind).await
            && let Some(saved) = record_review(store, &view, mode, epoch, &review, Some(model))?
            && saved.errors > 0
        {
            faulty.push(format!("{model} ({})", saved.errors));
        }
    }
    if !faulty.is_empty() {
        wrong.push(format!(
            "JAIne reviewed the models again and found errors in {}: {}. Run review_process_model on them to see the findings.",
            faulty.len(),
            faulty.iter().take(10).cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    progress("Kontrollerar träd, täckning och dokumentlänkar");
    let root = items
        .iter()
        .find(|item| item.kind == "L0")
        .and_then(|item| item.model_id.as_deref());
    if let (Some(repository), Some(root)) = (view.repository_id.as_deref(), root) {
        const SAVE: &str = "Leveranskontrollen kunde inte sparas. Görs om vid Fortsätt.";
        if offered(d, "get_navigation_tree")
            && let Ok(tree) = call(
                &handle,
                "get_navigation_tree",
                json!({"repositoryId": repository, "rootModelId": root}),
            )
            .await
        {
            let problems = tree_problems(&items, &tree);
            let saved = match navigation_models_of(&tree, root) {
                Some(models) if problems.is_empty() => {
                    store.record_navigation_review(run_id, epoch, root, &models)
                }
                _ => store.clear_navigation_review(run_id, epoch),
            };
            saved.map_err(|_| SAVE)?;
            if !problems.is_empty() {
                wrong.push(format!(
                    "The navigation tree is not the register's ({} places): {}. Correct the breakdown links.",
                    problems.len(),
                    problems.iter().take(8).cloned().collect::<Vec<_>>().join("; ")
                ));
            }
        }
        if offered(d, "verify_process_coverage") {
            let expected: Vec<Value> = items
                .iter()
                .filter_map(|item| {
                    let model = item.model_id.as_deref()?;
                    Some(json!({"modelId": model, "title": item.name}))
                })
                .collect();
            let expected = Value::Array(expected);
            if let Ok(result) = call(
                &handle,
                "verify_process_coverage",
                json!({"repositoryId": repository, "rootModelId": root, "expected": expected, "failingOnly": true}),
            )
            .await
            {
                let saved = match process_coverage_of(&result, &expected, root) {
                    Some((count, models, passed)) => {
                        store.record_coverage_review(run_id, epoch, root, count, &models, passed)
                    }
                    None => store.clear_coverage_review(run_id, epoch),
                };
                saved.map_err(|_| SAVE)?;
            }
        }
        if offered(d, "verify_document_links")
            && let Ok(result) = call(
                &handle,
                "verify_document_links",
                json!({"repositoryId": repository}),
            )
            .await
        {
            let (passed, documents, languages) = document_review_of(&result);
            let passed = passed
                && store
                    .decided_languages(run_id)
                    .is_ok_and(|decided| languages >= decided.len() as i64);
            store
                .record_document_review(run_id, epoch, passed, documents, languages)
                .map_err(|_| SAVE)?;
        }
    }
    let _ = register_build_evidence(store, run_id, epoch);
    progress("Förbereder leveransfrågan");
    Ok(wrong)
}
