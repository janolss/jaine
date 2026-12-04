//! JAIne builds the pilot itself: the detail processes designed from the sources become models in
//! 2c8, are placed on an overview, read back, and get their translations.
//! The person only approves the result afterwards.
//!
//! The chain talks to 2c8 through [`ModelTools`], so the same code runs against the real
//! modelM8 (recorded in the run like a chat call) and against a fake in the unit tests.

use serde_json::{Value, json};

use crate::{g2_smoke::ModelTools, process_design::Design};

pub(crate) struct PilotInput {
    pub repository_id: String,
    /// The language the titles are written in.
    pub language_id: String,
    pub language_ids: Vec<String>,
    pub overview_title: String,
    /// Detail processes in build order, producers first.
    pub designs: Vec<Design>,
    /// Handovers `(business object, producer process, consumer process)`: the producer ends in
    /// the object and the consumer starts with the very same symbol.
    pub handoffs: Vec<(String, String, String)>,
}

#[derive(Debug, Default)]
pub(crate) struct PilotBuilt {
    pub detail_model_ids: Vec<String>,
    /// Model ID and title of every detail model, in build order.
    pub model_titles: Vec<(String, String)>,
    pub overview_model_id: Option<String>,
    pub steps: Vec<String>,
}

fn id_at(value: &Value, keys: &[&[&str]]) -> Option<String> {
    keys.iter().find_map(|path| {
        let mut current = value;
        for key in *path {
            current = current.get(*key)?;
        }
        current.as_str().map(str::to_owned)
    })
}

/// Builds the pilot. If anything fails, the models this call created are deleted again, so a
/// new try starts clean instead of colliding with half a pilot.
pub(crate) async fn build<T: ModelTools>(tools: &T, input: &PilotInput) -> Result<PilotBuilt, String> {
    let mut built = PilotBuilt::default();
    match build_into(tools, input, &mut built).await {
        Ok(()) => Ok(built),
        Err(error) => {
            let mut ids = built.detail_model_ids.clone();
            ids.extend(built.overview_model_id.clone());
            for id in ids {
                let _ = tools.call("delete_model", json!({"repositoryId": input.repository_id, "modelId": id})).await;
            }
            Err(error)
        }
    }
}

async fn build_into<T: ModelTools>(tools: &T, input: &PilotInput, built: &mut PilotBuilt) -> Result<(), String> {
    let mut shared: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for design in &input.designs {
        let title = design.title.as_str();
        let key = |s: &str| s.trim().to_lowercase();
        let mut proposal = design.proposal.clone();
        proposal["title"] = json!(title);
        proposal["processTitle"] = json!(title);
        let hints: serde_json::Map<String, Value> = shared.iter().map(|(t, id)| (t.clone(), json!(id))).collect();
        let applied = tools
            .call(
                "apply_model_proposal",
                json!({"repositoryId": input.repository_id, "languageId": input.language_id,
                    "proposal": proposal, "reuseHints": hints}),
            )
            .await
            .map_err(|e| format!("{title}: modellen kunde inte skapas: {e}"))?;
        for placed in applied["data"]["placed"].as_array().into_iter().flatten() {
            if let (Some(t), Some(id)) = (placed["title"].as_str(), placed["symbolId"].as_str()) {
                if input.handoffs.iter().any(|h| key(&h.0) == key(t)) {
                    shared.entry(t.to_owned()).or_insert_with(|| id.to_owned());
                }
            }
        }
        let model_id = id_at(&applied, &[&["data", "modelId"], &["data", "uuid"]])
            .ok_or_else(|| format!("{title}: modellen skapades men dess ID kunde inte läsas."))?;
        built.model_titles.push((model_id.clone(), title.to_owned()));
        // Read back: the model must exist and have content before it counts.
        let overview = tools
            .call("get_process_overview", json!({"repositoryId": input.repository_id, "modelId": model_id}))
            .await
            .map_err(|e| format!("{title}: modellen kunde inte läsas tillbaka: {e}"))?;
        if overview["data"]["vertexCount"].as_u64().unwrap_or(0) == 0 {
            return Err(format!("{title}: modellen blev tom i 2c8."));
        }
        built.steps.push(format!("Modellen \"{title}\" skapades och lästes tillbaka."));
        built.steps.extend(design.notes.iter().map(|n| format!("{title}: {n}")));
        built.detail_model_ids.push(model_id);
    }
    if built.detail_model_ids.is_empty() {
        return Err("Inget processkort gick att bygga en modell av.".into());
    }
    if built.detail_model_ids.len() > 1 {
        let mut scopes: Vec<(Vec<String>, Vec<String>)> = Vec::new();
        for model in &built.detail_model_ids {
            let scope = tools
                .call("get_detail_process_scope", json!({"repositoryId": input.repository_id, "modelId": model}))
                .await
                .map_err(|e| format!("Pilotens omfång kunde inte läsas: {e}"))?;
            let titles = |key: &str| -> Vec<String> {
                scope[key].as_array().into_iter().flatten()
                    .filter_map(|v| v["title"].as_str().map(|t| t.trim().to_lowercase())).collect()
            };
            scopes.push((titles("inputs"), titles("outputs")));
        }
        let mut args = json!({
            "repositoryId": input.repository_id, "languageId": input.language_id,
            "title": input.overview_title, "detailModelIds": built.detail_model_ids,
        });
        // A failed create_process_map counts as a write of unknown outcome and blocks the next one,
        // so the layout is chosen from the scopes modelM8 just reported: a linear overview needs
        // every process to hand over to the next through the very same business object, otherwise
        // each process gets a row of its own (modelM8's own advice for peers).
        let linked = scopes.windows(2).all(|pair| pair[0].1.iter().any(|o| pair[1].0.contains(o)));
        if !linked {
            args["layout"] = json!({"mode": "peerRows"});
            built.steps.push("Processerna lämnar inte över via samma affärsobjekt, så översikten har en rad per process.".into());
        }
        let map = match tools.call("create_process_map", args.clone()).await {
            Ok(map) => map,
            Err(_) => {
                // Processes without a shared business object sit in rows of their own. The error
                // text may be withheld, so the other layout is tried on any refusal.
                args["layout"] = json!({"mode": "peerRows"});
                tools.call("create_process_map", args).await.map_err(|e| format!("Översikten kunde inte skapas: {e}"))?
            }
        };
        let overview = id_at(&map, &[&["data", "modelId"], &["data", "uuid"]])
            .ok_or("Översikten skapades men dess ID kunde inte läsas.")?;
        // The workflow counts a created model only after it has been read back.
        let back = tools
            .call("get_process_overview", json!({"repositoryId": input.repository_id, "modelId": overview}))
            .await
            .map_err(|e| format!("Översikten kunde inte läsas tillbaka: {e}"))?;
        if back["data"]["vertexCount"].as_u64().unwrap_or(0) == 0 {
            return Err("Översikten blev tom i 2c8.".into());
        }
        built.steps.push(format!("Översikten \"{}\" skapades och lästes tillbaka.", input.overview_title));
        built.overview_model_id = Some(overview);
    }
    for language in &input.language_ids {
        tools
            .call("confirm_translations", json!({"repositoryId": input.repository_id, "languageId": language}))
            .await
            .map_err(|e| format!("Översättningarna kunde inte bekräftas: {e}"))?;
    }
    built.steps.push("Titlarna markerades som översatta för alla språk.".into());
    Ok(())
}

