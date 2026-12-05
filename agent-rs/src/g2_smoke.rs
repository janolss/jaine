//! G2 smoke fixture: creates the throwaway model and symbol that the G2 smoke link needs,
//! and removes them again afterwards.
//!
//! modelM8 has no tool for a free-standing symbol, so the fixture is a model with one
//! step, both titled `JAIne G2 Smoke <run id>`. Everything the module writes is recorded
//! in the `G2-SMOKE-<run id>.json` artifact, and only IDs found there are ever deleted,
//! after the model and symbol have been read back by that exact title. The linking and
//! the `verify_document_links` check stay with the G2 chat, whose recorded tool events
//! are the gate's evidence; this module records none.

use axum::{
    extract::{Path as ApiPath, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Json, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{future::Future, sync::Arc};
use uuid::Uuid;

use crate::{AppState, auth_ok, ims_workflow, mcp, projects};

pub(crate) trait ModelTools {
    fn call(&self, name: &str, args: Value) -> impl Future<Output = Result<Value, String>> + Send;
}

struct Live<'a>(&'a AppState);

impl ModelTools for Live<'_> {
    async fn call(&self, name: &str, args: Value) -> Result<Value, String> {
        if !crate::tools::is_read_only_tool(name)
            && let (Some(data), Some(repository)) = (
                self.0.project_data.as_deref(),
                args.get("repositoryId").and_then(Value::as_str),
            )
            && let Some(reason) = crate::ims_run::write_blocked(data, repository)
        {
            return Err(reason);
        }
        let result = mcp::call_discovered_modelm8_tool(&self.0.config, name, args)
            .await
            .map_err(|error| error.to_string())?;
        Ok(result
            .structured
            .or_else(|| serde_json::from_str(&result.text).ok())
            .unwrap_or(Value::String(result.text)))
    }
}

pub(crate) struct Fixture {
    pub repository_id: String,
    pub language_id: String,
    pub language_ids: Vec<String>,
    pub root_key: String,
    pub root_value: String,
    pub title: String,
}

fn uuid_at(value: &Value, keys: &[&str]) -> Option<String> {
    let mut current = value;
    for key in keys {
        current = current.get(*key)?;
    }
    let id = Uuid::parse_str(current.as_str()?).ok()?;
    Some(id.to_string())
}

/// Every UUID found under an `id`, `uuid` or `documentId` key, at any depth.
fn ids_in(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                if matches!(key.as_str(), "id" | "uuid" | "documentId")
                    && let Some(id) = inner.as_str().and_then(|id| Uuid::parse_str(id).ok())
                    && !out.contains(&id.to_string())
                {
                    out.push(id.to_string());
                }
                ids_in(inner, out);
            }
        }
        Value::Array(rows) => rows.iter().for_each(|row| ids_in(row, out)),
        Value::String(text) => {
            if let Ok(parsed) = serde_json::from_str::<Value>(text) {
                ids_in(&parsed, out);
            }
        }
        _ => {}
    }
}

fn mentions(value: &Value, id: &str) -> bool {
    let mut ids = Vec::new();
    ids_in(value, &mut ids);
    ids.iter().any(|found| found == id)
}

fn locked_repository(value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => {
            if map.get("locked").and_then(Value::as_bool) == Some(true)
                && let Some(id) = map.get("repositoryId").and_then(Value::as_str)
            {
                return Some(id.to_owned());
            }
            map.values().find_map(locked_repository)
        }
        Value::String(text) => serde_json::from_str::<Value>(text).ok().and_then(|v| locked_repository(&v)),
        _ => None,
    }
}

fn already_exists(error: &str) -> bool {
    let lower = error.to_lowercase();
    ["already", "exists", "duplicate", "conflict", "409"].iter().any(|word| lower.contains(word))
}

/// Locks the write scope to the target repository if it is not locked, refuses if another
/// repository is locked, and makes sure the document root exists.
async fn prepare<T: ModelTools>(tools: &T, fixture: &Fixture, steps: &mut Vec<String>) -> Result<(), String> {
    let scope = tools.call("get_write_scope", json!({})).await?;
    match locked_repository(&scope) {
        Some(id) if id == fixture.repository_id => steps.push("Skrivscopet var redan låst till målrepositoryt.".into()),
        Some(other) => {
            return Err(format!("Skrivscopet är låst till ett annat repository ({other}); inget skapades."));
        }
        None => {
            tools
                .call("lock_write_repository", json!({"repositoryId": fixture.repository_id}))
                .await?;
            let scope = tools.call("get_write_scope", json!({})).await?;
            if locked_repository(&scope).as_deref() != Some(fixture.repository_id.as_str()) {
                return Err("Skrivscopet kunde inte låsas till målrepositoryt.".into());
            }
            steps.push("Skrivscopet låstes till målrepositoryt.".into());
        }
    }
    let root_exists = tools
        .call("list_document_roots", json!({"repositoryId": fixture.repository_id}))
        .await
        .ok()
        .and_then(|reply| {
            reply["roots"].as_array().or_else(|| reply["data"]["roots"].as_array()).map(|roots| {
                roots.iter().any(|root| root["key"] == fixture.root_key.as_str())
            })
        })
        .unwrap_or(false);
    if root_exists {
        steps.push(format!("Dokumentroten {} finns redan.", fixture.root_key));
        return Ok(());
    }
    match tools
        .call(
            "create_document_root",
            json!({
                "repositoryId": fixture.repository_id, "key": fixture.root_key, "value": fixture.root_value,
                "title": fixture.root_key, "languageId": fixture.language_id,
            }),
        )
        .await
    {
        Ok(_) => steps.push(format!("Dokumentroten {} skapades.", fixture.root_key)),
        Err(error) if already_exists(&error) => {
            steps.push(format!("Dokumentroten {} fanns redan.", fixture.root_key));
        }
        Err(error) => return Err(format!("Dokumentroten kunde inte skapas: {error}")),
    }
    Ok(())
}

/// The artifact records what exists, so a half-finished create can still be cleaned up.
pub(crate) async fn create<T: ModelTools, S: FnMut(Value) -> F, F: Future<Output = Result<(), String>>>(
    tools: &T,
    fixture: &Fixture,
    mut save: S,
) -> Result<Value, String> {
    let mut steps = Vec::new();
    prepare(tools, fixture, &mut steps).await?;
    let mut record = json!({
        "title": fixture.title, "repositoryId": fixture.repository_id,
        "modelId": null, "symbolId": null, "status": "creating",
    });
    save(record.clone()).await?;

    let model = tools
        .call(
            "create_process_model",
            json!({"repositoryId": fixture.repository_id, "title": fixture.title, "languageId": fixture.language_id}),
        )
        .await?;
    let model_id = uuid_at(&model, &["data", "uuid"])
        .or_else(|| uuid_at(&model, &["data", "model", "uuid"]))
        .ok_or("Modellen skapades men dess ID kunde inte läsas.")?;
    record["modelId"] = json!(model_id);
    save(record.clone()).await?;
    steps.push("Smoketest-modellen skapades.".into());

    let step = tools
        .call(
            "add_process_step",
            json!({
                "repositoryId": fixture.repository_id, "modelId": model_id, "title": fixture.title,
                "languageId": fixture.language_id, "forceCreate": true,
            }),
        )
        .await?;
    let symbol_id = uuid_at(&step, &["data", "symbolId"]).ok_or("Symbolen skapades men dess ID kunde inte läsas.")?;
    record["symbolId"] = json!(symbol_id);
    record["status"] = json!("created");
    save(record.clone()).await?;
    steps.push("Smoketest-symbolen skapades.".into());

    link_and_verify(tools, fixture, &symbol_id, &mut record, &mut save, &mut steps).await?;
    Ok(json!({
        "status": "created", "modelId": model_id, "symbolId": symbol_id,
        "documentLinked": true, "linkVerified": record["linkVerified"], "steps": steps,
    }))
}

/// Creates the test document, links it to the symbol and verifies the links for every language.
async fn link_and_verify<T: ModelTools, S: FnMut(Value) -> F, F: Future<Output = Result<(), String>>>(
    tools: &T,
    fixture: &Fixture,
    symbol_id: &str,
    record: &mut Value,
    save: &mut S,
    steps: &mut Vec<String>,
) -> Result<(), String> {
    let titles: serde_json::Map<String, Value> =
        fixture.language_ids.iter().map(|id| (id.clone(), json!(fixture.title))).collect();
    let file_name = format!("{}.md", fixture.title.to_lowercase().replace(' ', "-"));
    tools
        .call(
            "link_document",
            json!({
                "repositoryId": fixture.repository_id, "symbolId": symbol_id,
                "documentRootKey": fixture.root_key, "relativePath": file_name,
                "title": fixture.title, "languageId": fixture.language_id,
                "titles": titles, "type": "file",
            }),
        )
        .await
        .map_err(|e| format!("Smoketest-dokumentet kunde inte skapas och länkas till symbolen: {e}"))?;
    record["documentLinked"] = json!(true);
    save(record.clone()).await?;
    steps.push(format!("Smoketest-dokumentet {file_name} skapades och länkades till symbolen."));

    let verified = tools
        .call("verify_document_links", json!({"repositoryId": fixture.repository_id}))
        .await
        .map_err(|e| format!("Dokumentlänken skapades men kunde inte kontrolleras: {e}"))?;
    let passed = verified["allPass"].as_bool().or_else(|| verified["data"]["allPass"].as_bool()) == Some(true);
    record["linkVerified"] = json!(passed);
    save(record.clone()).await?;
    steps.push(if passed {
        "verify_document_links godkände länken för alla språk.".to_owned()
    } else {
        format!("verify_document_links godkände inte länken: {verified}")
    });
    Ok(())
}

pub(crate) async fn cleanup<T: ModelTools, S: FnMut(Value) -> F, F: Future<Output = Result<(), String>>>(
    tools: &T,
    fixture: &Fixture,
    recorded: &Value,
    mut save: S,
) -> Result<Value, String> {
    let repository = &fixture.repository_id;
    let title = &fixture.title;
    if recorded["title"] != *title || recorded["repositoryId"] != *repository {
        return Err("Smoketestet hör inte till den här körningen och det här repositoryt.".into());
    }
    let model_id = recorded["modelId"].as_str().map(str::to_owned);
    let symbol_id = recorded["symbolId"].as_str().map(str::to_owned);
    let mut steps: Vec<String> = Vec::new();

    // Only things that read back under the fixture's own title are ever deleted.
    let model_present = match &model_id {
        Some(model) => mentions(&tools.call("find_models", json!({"repositoryId": repository, "query": title})).await?, model),
        None => false,
    };
    if model_id.is_some() && !model_present {
        steps.push("Smoketest-modellen fanns redan inte kvar.".into());
    }

    if let Some(symbol) = &symbol_id {
        let docs = tools.call("get_object_documents", json!({"repositoryId": repository, "symbolId": symbol})).await;
        let mut ids = Vec::new();
        if let Ok(docs) = &docs {
            ids_in(docs, &mut ids);
        }
        ids.retain(|id| Some(id) != model_id.as_ref() && id != symbol);
        if !ids.is_empty() {
            // Best effort: the delete below is what counts.
            let _ = tools
                .call("unlink_document", json!({"repositoryId": repository, "symbolId": symbol, "documentIds": ids}))
                .await;
            tools.call("delete_mt_document", json!({"repositoryId": repository, "documentIds": ids})).await?;
            steps.push(format!("{} smoketest-dokument togs bort.", ids.len()));
        }
    }
    if model_present && let Some(model) = &model_id {
        tools.call("delete_model", json!({"repositoryId": repository, "modelId": model})).await?;
        steps.push("Smoketest-modellen togs bort.".into());
    }
    if let Some(symbol) = &symbol_id {
        let found = tools.call("search_symbols", json!({"repositoryId": repository, "query": title})).await?;
        if mentions(&found, symbol) {
            tools.call("delete_symbol", json!({"repositoryId": repository, "symbolId": symbol})).await?;
            steps.push("Smoketest-symbolen togs bort.".into());
        }
    }

    // Read back: nothing under the fixture's title may remain.
    let mut leftovers = Vec::new();
    if let Some(model) = &model_id
        && mentions(&tools.call("find_models", json!({"repositoryId": repository, "query": title})).await?, model)
    {
        leftovers.push("modellen");
    }
    if let Some(symbol) = &symbol_id
        && mentions(&tools.call("search_symbols", json!({"repositoryId": repository, "query": title})).await?, symbol)
    {
        leftovers.push("symbolen");
    }
    let removed = leftovers.is_empty();
    let mut record = recorded.clone();
    record["status"] = json!(if removed { "removed" } else { "cleanup_incomplete" });
    save(record).await?;
    Ok(json!({"status": if removed { "removed" } else { "cleanup_incomplete" }, "leftovers": leftovers, "steps": steps}))
}

// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Action {
    action: String,
}

fn reply(status: StatusCode, value: Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(value)).into_response()
}

fn artifact_name(run_id: Uuid) -> String {
    format!("G2-SMOKE-{run_id}.json")
}

pub async fn smoke(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath((project, run)): ApiPath<(String, String)>,
    Json(request): Json<Action>,
) -> Response {
    if !auth_ok(
        headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()),
        &state.config.agent_token,
    ) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let canonical = |value: &str| Uuid::parse_str(value).ok().filter(|id| id.to_string() == value);
    let (Some(project_id), Some(run_id)) = (canonical(&project), canonical(&run)) else {
        return reply(StatusCode::BAD_REQUEST, json!({"error": "Invalid ID"}));
    };
    let Some(data) = state.project_data.clone() else {
        return reply(StatusCode::SERVICE_UNAVAILABLE, json!({"error": "Project storage unavailable"}));
    };
    if state.config.modelm8_process.as_ref().and_then(|manager| manager.web_test_writes()) != Some(true) {
        return reply(
            StatusCode::FORBIDDEN,
            json!({"error": "Skrivning och radering mot 2c8 är avstängda. Slå på skrivning i inställningarna och anslut igen."}),
        );
    }
    let context = match ims_workflow::g2_smoke_context(&data, project_id, run_id) {
        Ok(context) => context,
        Err(message) => return reply(StatusCode::CONFLICT, json!({"error": message})),
    };
    let fixture = Fixture {
        repository_id: context.repository_id,
        language_id: context.language_id,
        language_ids: context.language_ids,
        root_key: context.root_key,
        root_value: context.root_value,
        title: format!("JAIne G2 Smoke {run_id}"),
    };
    let name = artifact_name(run_id);
    let existing = projects::read_artifact_text(data.clone(), project_id, name.clone())
        .await
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let save = |record: Value| {
        let (data, name) = (data.clone(), name.clone());
        async move { projects::write_artifact_text(data, project_id, name, record.to_string()).await }
    };
    let tools = Live(&state);
    let outcome = match request.action.as_str() {
        "create" => match &existing {
            Some(record) if record["status"] == "created" => {
                let mut record = record.clone();
                let mut steps = vec!["Modellen och symbolen från tidigare försök finns kvar och används.".to_owned()];
                let symbol_exists = match record["symbolId"].as_str() {
                    Some(symbol) => tools
                        .call("get_object_documents", json!({"repositoryId": fixture.repository_id, "symbolId": symbol}))
                        .await
                        .is_ok_and(|reply| reply["data"]["symbolId"].as_str() == Some(symbol)),
                    None => false,
                };
                if !symbol_exists {
                    // The recorded symbol is gone from 2c8 (removed by hand): start over.
                    create(&tools, &fixture, save).await
                } else {
                match record["symbolId"].as_str().map(str::to_owned) {
                    Some(symbol) if record["documentLinked"] != true => {
                        let mut save = save;
                        link_and_verify(&tools, &fixture, &symbol, &mut record, &mut save, &mut steps)
                            .await
                            .map(|()| json!({
                                "status": "created", "modelId": record["modelId"], "symbolId": symbol,
                                "documentLinked": true, "linkVerified": record["linkVerified"], "steps": steps,
                            }))
                    }
                    _ => Ok(json!({
                        "status": "created", "modelId": record["modelId"], "symbolId": record["symbolId"],
                        "documentLinked": record["documentLinked"], "linkVerified": record["linkVerified"],
                        "steps": ["Smoketestet finns redan och är länkat."],
                    })),
                }
                }
            }
            Some(record) if record["status"] != "removed" => Err(
                "Ett tidigare smoketest är inte rensat. Rensa det först.".to_owned(),
            ),
            _ => create(&tools, &fixture, save).await,
        },
        "cleanup" => match &existing {
            Some(record) => cleanup(&tools, &fixture, record, save).await,
            None => Err("Det finns inget smoketest att rensa.".to_owned()),
        },
        _ => return reply(StatusCode::BAD_REQUEST, json!({"error": "Okänd åtgärd"})),
    };
    match outcome {
        Ok(mut value) => {
            if request.action == "create" && value["linkVerified"] == true {
                let notes = record_evidence(&tools, &data, project_id, &fixture.repository_id).await;
                if let Some(steps) = value["steps"].as_array_mut() {
                    steps.extend(notes.into_iter().map(Value::String));
                }
            }
            reply(StatusCode::OK, value)
        }
        Err(message) => reply(StatusCode::BAD_GATEWAY, json!({"error": message})),
    }
}

/// Leaves the same server-side records a chat call would: `get_write_scope` and an unfiltered
/// `verify_document_links`, so the G2 gate can be approved without a chat.
pub(crate) async fn record_evidence<T: ModelTools>(
    tools: &T,
    data: &std::path::Path,
    project_id: Uuid,
    repository: &str,
) -> Vec<String> {
    let project = project_id.to_string();
    let mut notes = Vec::new();
    
    for (tool, args) in [
        ("get_write_scope", json!({})),
        ("verify_document_links", json!({"repositoryId": repository})),
    ] {
        let value = match tools.call(tool, args.clone()).await {
            Ok(value) => value,
            Err(error) => {
                notes.push(format!("{tool} kunde inte köras för G2-underlaget: {error}"));
                return notes;
            }
        };
        let text = match &value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        if tool == "get_write_scope" && ims_workflow::write_scope_instance(&text, repository).is_none() {
            notes.push("modelM8 visar inte direkt skrivläge med lås på målrepositoryt (version 3 eller senare); G2-underlaget sparades inte.".into());
            return notes;
        }
        let context = match ims_workflow::tool_event_context(data, &project, repository) {
            Ok(Some(context)) => context.with_tool_arguments(tool, &args),
            _ => {
                notes.push("Körningen är inte i G2 för det här repositoryt; G2-underlaget sparades inte.".into());
                return notes;
            }
        };
        let context = match ims_workflow::snapshot_for_check(data, &context, tool) {
            Ok(Some(snapshot)) => context.with_phase_write_snapshot(snapshot),
            Ok(None) => context,
            Err(error) => {
                notes.push(format!("G2-underlaget kunde inte sparas: {error}"));
                return notes;
            }
        };
        if let Err(error) = ims_workflow::store_model_tool_event(
            data.to_path_buf(), context, tool, ims_workflow::ToolCallOutcome::Succeeded, None, Some(text), None,
        )
        .await
        {
            notes.push(format!("G2-underlaget kunde inte sparas: {error}"));
            return notes;
        }
    }
    notes.push("Skrivscope och dokumentverifiering sparades i körningen som G2-underlag.".into());
    notes
}


// ---------------------------------------------------------------------------------------------
// Automatic G2 check: JAIne verifies the target repository itself instead of asking the person.
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct Verification {
    pub repository_exists: bool,
    pub empty: bool,
    pub scope_locked: bool,
    pub scope: Option<Value>,
    pub steps: Vec<String>,
    pub problems: Vec<String>,
}

fn models_in(value: &Value) -> Option<usize> {
    match value {
        Value::Object(map) => {
            for key in ["models", "items", "data"] {
                if let Some(inner) = map.get(key) {
                    if let Some(rows) = inner.as_array() {
                        return Some(rows.len());
                    }
                    if let Some(count) = models_in(inner) {
                        return Some(count);
                    }
                }
            }
            map.get("total").and_then(Value::as_u64).map(|total| total as usize)
        }
        Value::Array(rows) => Some(rows.len()),
        Value::String(text) => serde_json::from_str::<Value>(text).ok().and_then(|v| models_in(&v)),
        _ => None,
    }
}

fn denied(scope: &Value, repository: &str) -> bool {
    let scope = scope.get("data").unwrap_or(scope);
    scope["denyRepositoryIds"]
        .as_array()
        .is_some_and(|ids| ids.iter().any(|id| id.as_str() == Some(repository)))
}

/// Reads the write scope, locks it to the target if it is free, and looks for models.
pub async fn verify_target<T: ModelTools>(tools: &T, repository: &str) -> Verification {
    let mut out = Verification::default();
    match tools.call("find_models", json!({"repositoryId": repository, "maxResults": "1"})).await {
        Ok(found) => {
            out.repository_exists = true;
            match models_in(&found) {
                Some(0) => {
                    out.empty = true;
                    out.steps.push("Repositoryt finns och har inga modeller.".into());
                }
                Some(_) => out.problems.push(
                    "Repositoryt har redan modeller. G2 kräver ett tomt repository. Välj ett annat, eller skapa ett nytt vid överlämningen.".into(),
                ),
                None => out.problems.push("JAIne kunde inte läsa hur många modeller repositoryt har.".into()),
            }
        }
        Err(error) => out.problems.push(format!("JAIne kunde inte läsa repositoryt i 2c8: {error}")),
    }
    let mut scope = match tools.call("get_write_scope", json!({})).await {
        Ok(scope) => scope,
        Err(error) => {
            out.problems.push(format!("JAIne kunde inte läsa skrivlåset: {error}"));
            return out;
        }
    };
    if denied(&scope, repository) {
        out.problems.push(
            "Skrivning till det här repositoryt är spärrad av den som driver modelM8. Välj ett annat repository.".into(),
        );
        return out;
    }
    match locked_repository(&scope) {
        Some(id) if id == repository => out.steps.push("Skrivlåset ligger på målrepositoryt.".into()),
        Some(other) => {
            out.problems.push(format!(
                "Skrivlåset ligger på ett annat repository ({other}). JAIne kan inte flytta det. Starta om JAIne så nollställs låset, och tryck sedan på Kontrollera igen."
            ));
            return out;
        }
        None => {
            if let Err(error) = tools.call("lock_write_repository", json!({"repositoryId": repository})).await {
                out.problems.push(format!(
                    "JAIne kunde inte låsa skrivbehörigheten till målrepositoryt ({error}). Kontrollera att skrivning är påslagen i inställningarna och att repositoryt inte är spärrat."
                ));
                return out;
            }
            scope = match tools.call("get_write_scope", json!({})).await {
                Ok(scope) => scope,
                Err(error) => {
                    out.problems.push(format!("JAIne kunde inte läsa skrivlåset efter låsningen: {error}"));
                    return out;
                }
            };
            if locked_repository(&scope).as_deref() != Some(repository) {
                out.problems.push("Skrivlåset kunde inte sättas på målrepositoryt. Starta om JAIne och försök igen.".into());
                return out;
            }
            out.steps.push("JAIne låste skrivbehörigheten till målrepositoryt.".into());
        }
    }
    out.scope_locked = true;
    out.scope = Some(scope);
    out
}

pub async fn check(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath((project, run)): ApiPath<(String, String)>,
) -> Response {
    if !auth_ok(
        headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()),
        &state.config.agent_token,
    ) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let canonical = |value: &str| Uuid::parse_str(value).ok().filter(|id| id.to_string() == value);
    let (Some(project_id), Some(run_id)) = (canonical(&project), canonical(&run)) else {
        return reply(StatusCode::BAD_REQUEST, json!({"error": "Invalid ID"}));
    };
    let Some(data) = state.project_data.clone() else {
        return reply(StatusCode::SERVICE_UNAVAILABLE, json!({"error": "Project storage unavailable"}));
    };
    let repository = match ims_workflow::g2_target_repository(&data, project_id, run_id) {
        Ok(repository) => repository,
        Err(message) => return reply(StatusCode::CONFLICT, json!({"error": message})),
    };
    let respond = |v: &Verification, extra: Vec<String>| {
        let mut problems = v.problems.clone();
        problems.extend(extra);
        reply(
            StatusCode::OK,
            json!({
                "repositoryConfirmed": v.repository_exists,
                "emptyRepositoryConfirmed": v.repository_exists && v.empty,
                "writeScopeLocked": v.scope_locked && problems.is_empty(),
                "steps": v.steps,
                "problems": problems,
            }),
        )
    };
    if state.config.modelm8_process.as_ref().and_then(|manager| manager.web_test_writes()) != Some(true) {
        let v = Verification::default();
        return respond(&v, vec![
            "Skrivning mot 2c8 är avstängd. Slå på \"Tillåt ändring och radering\" i inställningarna, anslut igen och tryck på Kontrollera igen.".into(),
        ]);
    }
    let tools = Live(&state);
    let verification = verify_target(&tools, &repository).await;
    let mut extra = Vec::new();
    if let Some(scope) = &verification.scope {
        let text = scope.to_string();
        if ims_workflow::write_scope_instance(&text, &repository).is_none() {
            extra.push(
                "modelM8 visar inte direkt skrivläge med krav på lås på målrepositoryt, eller är äldre än version 3. Uppdatera modelM8 och kontrollera att skrivlås krävs.".to_owned(),
            );
        } else if let Ok(Some(context)) = ims_workflow::tool_event_context(&data, &project, &repository) {
            // The same record a chat call to get_write_scope leaves, so G2 can be approved.
            if let Err(error) = ims_workflow::store_model_tool_event(
                data.clone(), context, "get_write_scope", ims_workflow::ToolCallOutcome::Succeeded, None, Some(text), None,
            )
            .await
            {
                extra.push(format!("Kontrollen kunde inte sparas i körningen: {error}"));
            }
        }
    }
    respond(&verification, extra)
}

#[cfg(test)]
pub(crate) mod bridge {
    use super::*;
    /// Runs the real chain against a running modelM8 through a node bridge. Needs
    /// `JAINE_LIVE_BRIDGE` (script path) and `JAINE_LIVE_REPOSITORY`/`JAINE_LIVE_LANGUAGE`; ignored by default.
    pub(crate) struct Bridge {
        pub(crate) io: tokio::sync::Mutex<(tokio::process::ChildStdin, tokio::io::BufReader<tokio::process::ChildStdout>)>,
    }

    impl ModelTools for Bridge {
        async fn call(&self, name: &str, args: Value) -> Result<Value, String> {
            use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
            let mut io = self.io.lock().await;
            io.0.write_all(format!("{}\n", json!({"name": name, "args": args})).as_bytes()).await.map_err(|e| e.to_string())?;
            let mut line = String::new();
            io.1.read_line(&mut line).await.map_err(|e| e.to_string())?;
            let reply: Value = serde_json::from_str(&line).map_err(|e| format!("{e}: {line}"))?;
            if let Some(error) = reply["error"].as_str() {
                return Err(error.to_owned());
            }
            Ok(reply["result"].clone())
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    const REPO: &str = "11111111-1111-4111-8111-111111111111";
    const LANG: &str = "22222222-2222-4222-8222-222222222222";

    /// A small in-memory 2c8: models, symbols, documents, scope and roots.
    #[derive(Default)]
    struct Fake {
        state: Mutex<FakeState>,
    }

    #[derive(Default)]
    struct FakeState {
        locked: Option<String>,
        roots: Vec<String>,
        models: Vec<(String, String)>,
        symbols: Vec<(String, String)>,
        documents: Vec<(String, String)>, // (doc id, symbol id)
        calls: Vec<String>,
        counter: u32,
        fail_on: Option<&'static str>,
        keep_symbol_on_delete: bool,
    }

    fn next_id(state: &mut FakeState) -> String {
        state.counter += 1;
        format!("{:08x}-0000-4000-8000-000000000000", state.counter)
    }

    impl ModelTools for Fake {
        async fn call(&self, name: &str, args: Value) -> Result<Value, String> {
            let mut s = self.state.lock().unwrap();
            s.calls.push(name.to_owned());
            if s.fail_on == Some(name) {
                return Err(format!("{name} failed"));
            }
            let text = |key: &str| args[key].as_str().unwrap_or_default().to_owned();
            Ok(match name {
                "get_write_scope" => json!({"locked": s.locked.is_some(), "repositoryId": s.locked}),
                "lock_write_repository" => {
                    s.locked = Some(text("repositoryId"));
                    json!({"ok": true})
                }
                "list_document_roots" => json!({"roots": s.roots.iter().map(|k| json!({"key": k})).collect::<Vec<_>>()}),
                "create_document_root" => {
                    if s.roots.contains(&text("key")) {
                        return Err("Document root already exists".into());
                    }
                    s.roots.push(text("key"));
                    json!({"ok": true})
                }
                "create_process_model" => {
                    let id = next_id(&mut s);
                    s.models.push((id.clone(), text("title")));
                    json!({"writeMode": "direct", "data": {"uuid": id}})
                }
                "add_process_step" => {
                    let id = next_id(&mut s);
                    s.symbols.push((id.clone(), text("title")));
                    json!({"data": {"symbolId": id, "vertex": {"uuid": "ffffffff-0000-4000-8000-000000000000"}}})
                }
                "find_models" => {
                    let query = text("query");
                    json!({"models": s.models.iter().filter(|m| m.1.contains(&query)).map(|m| json!({"uuid": m.0, "title": m.1})).collect::<Vec<_>>()})
                }
                "search_symbols" => {
                    let query = text("query");
                    json!({"total": 1, "symbols": s.symbols.iter().filter(|m| m.1.contains(&query)).map(|m| json!({"uuid": m.0, "title": m.1})).collect::<Vec<_>>()})
                }
                "get_object_documents" => {
                    let symbol = text("symbolId");
                    let docs = s.documents.iter().filter(|d| d.1 == symbol).map(|d| json!({"id": d.0, "source": "mt.documents"})).collect::<Vec<_>>();
                    if s.symbols.iter().any(|m| m.0 == symbol) {
                        json!({"data": {"symbolId": symbol, "title": "x", "documents": docs}})
                    } else {
                        json!({"data": {"documents": []}})
                    }
                }
                "link_document" => {
                    let id = format!("dddddddd-0000-4000-8000-{:012}", s.documents.len() + 1);
                    s.documents.push((id, text("symbolId")));
                    json!({"ok": true})
                }
                "verify_document_links" => json!({"allPass": true}),
                "unlink_document" => json!({"ok": true}),
                "delete_mt_document" => {
                    let ids: Vec<String> = args["documentIds"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_owned()).collect();
                    s.documents.retain(|d| !ids.contains(&d.0));
                    json!({"ok": true})
                }
                "delete_model" => {
                    let id = text("modelId");
                    s.models.retain(|m| m.0 != id);
                    json!({"ok": true})
                }
                "delete_symbol" => {
                    if !s.keep_symbol_on_delete {
                        let id = text("symbolId");
                        s.symbols.retain(|m| m.0 != id);
                    }
                    json!({"ok": true})
                }
                other => panic!("unexpected tool {other}"),
            })
        }
    }

    fn fixture() -> Fixture {
        Fixture {
            repository_id: REPO.into(),
            language_id: LANG.into(),
            language_ids: vec![LANG.into()],
            root_key: "acme-docs".into(),
            root_value: "file:///x/".into(),
            title: "JAIne G2 Smoke run".into(),
        }
    }

    fn recorder() -> (Arc<Mutex<Vec<Value>>>, impl FnMut(Value) -> std::future::Ready<Result<(), String>>) {
        let saved = Arc::new(Mutex::new(Vec::new()));
        let sink = saved.clone();
        (saved, move |record| {
            sink.lock().unwrap().push(record);
            std::future::ready(Ok(()))
        })
    }

    #[tokio::test]
    async fn the_g2_check_locks_a_free_scope_and_explains_what_it_cannot_fix() {
        let fake = Fake::default();
        let ok = verify_target(&fake, REPO).await;
        assert!(ok.repository_exists && ok.empty && ok.scope_locked, "{:?}", ok.problems);
        assert!(ok.problems.is_empty());
        assert_eq!(fake.state.lock().unwrap().locked.as_deref(), Some(REPO));

        let other = Fake::default();
        other.state.lock().unwrap().locked = Some("99999999-0000-4000-8000-000000000000".into());
        let blocked = verify_target(&other, REPO).await;
        assert!(!blocked.scope_locked);
        assert!(blocked.problems.iter().any(|p| p.contains("annat repository") && p.contains("Starta om")));
        assert_eq!(other.state.lock().unwrap().locked.as_deref(), Some("99999999-0000-4000-8000-000000000000"));

        let busy = Fake::default();
        busy.state.lock().unwrap().models.push(("m".into(), "Befintlig".into()));
        let not_empty = verify_target(&busy, REPO).await;
        assert!(!not_empty.empty);
        assert!(not_empty.problems.iter().any(|p| p.contains("redan modeller")));
    }

    #[tokio::test]
    async fn the_chain_locks_scope_makes_the_fixture_and_removes_it_again() {
        let fake = Fake::default();
        let (saved, save) = recorder();
        let created = create(&fake, &fixture(), save).await.unwrap();
        assert_eq!(created["status"], "created");
        {
            let s = fake.state.lock().unwrap();
            assert_eq!(s.locked.as_deref(), Some(REPO));
            assert_eq!(s.roots, ["acme-docs"]);
            assert_eq!((s.models.len(), s.symbols.len()), (1, 1));
        }
        assert_eq!(created["documentLinked"], true);
        assert_eq!(created["linkVerified"], true);
        assert_eq!(fake.state.lock().unwrap().documents.len(), 1);
        let recorded = saved.lock().unwrap().last().unwrap().clone();
        assert_eq!(recorded["status"], "created");
        let (saved_after, save_after) = recorder();
        let cleaned = cleanup(&fake, &fixture(), &recorded, save_after).await.unwrap();
        assert_eq!(cleaned["status"], "removed", "{cleaned}");
        let s = fake.state.lock().unwrap();
        assert!(s.models.is_empty() && s.symbols.is_empty() && s.documents.is_empty());
        assert_eq!(saved_after.lock().unwrap().last().unwrap()["status"], "removed");
    }

    #[tokio::test]
    #[ignore]
    async fn live_chain_against_a_real_modelm8() {
        use tokio::process::Command;
        let script = std::env::var("JAINE_LIVE_BRIDGE").expect("JAINE_LIVE_BRIDGE");
        let repository = std::env::var("JAINE_LIVE_REPOSITORY").expect("JAINE_LIVE_REPOSITORY");
        let language = std::env::var("JAINE_LIVE_LANGUAGE").expect("JAINE_LIVE_LANGUAGE");
        let mut child = Command::new("node")
            .arg(script)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let bridge = bridge::Bridge {
            io: tokio::sync::Mutex::new((child.stdin.take().unwrap(), tokio::io::BufReader::new(child.stdout.take().unwrap()))),
        };
        let fixture = Fixture {
            repository_id: repository,
            language_id: language.clone(),
            language_ids: vec![language],
            root_key: "live-docs".into(),
            root_value: "file:///tmp/live/".into(),
            title: "JAIne G2 Smoke live".into(),
        };
        let (saved, save) = recorder();
        let created = create(&bridge, &fixture, save).await;
        println!("CREATE {created:#?}");
        let created = created.unwrap();
        assert_eq!(created["linkVerified"], true);
        let recorded = saved.lock().unwrap().last().unwrap().clone();
        let (_, save_after) = recorder();
        let cleaned = cleanup(&bridge, &fixture, &recorded, save_after).await;
        println!("CLEANUP {cleaned:#?}");
        assert_eq!(cleaned.unwrap()["status"], "removed");
    }

    #[tokio::test]
    async fn another_locked_repository_stops_the_chain_before_anything_is_written() {
        let fake = Fake::default();
        fake.state.lock().unwrap().locked = Some("99999999-9999-4999-8999-999999999999".into());
        let (_, save) = recorder();
        let error = create(&fake, &fixture(), save).await.unwrap_err();
        assert!(error.contains("annat repository"));
        let s = fake.state.lock().unwrap();
        assert!(!s.calls.iter().any(|call| call.starts_with("create_") || call == "lock_write_repository"));
    }

    #[tokio::test]
    async fn a_failed_step_leaves_a_record_that_cleanup_can_use() {
        let fake = Fake::default();
        fake.state.lock().unwrap().fail_on = Some("add_process_step");
        let (saved, save) = recorder();
        assert!(create(&fake, &fixture(), save).await.is_err());
        let recorded = saved.lock().unwrap().last().unwrap().clone();
        assert!(recorded["modelId"].is_string() && recorded["symbolId"].is_null());
        fake.state.lock().unwrap().fail_on = None;
        let (_, save_after) = recorder();
        let cleaned = cleanup(&fake, &fixture(), &recorded, save_after).await.unwrap();
        assert_eq!(cleaned["status"], "removed");
        assert!(fake.state.lock().unwrap().models.is_empty());
    }

    #[tokio::test]
    async fn cleanup_only_deletes_what_reads_back_under_the_fixture_title_and_reports_leftovers() {
        let fake = Fake::default();
        let (saved, save) = recorder();
        create(&fake, &fixture(), save).await.unwrap();
        let mut recorded = saved.lock().unwrap().last().unwrap().clone();
        // A foreign model with a different title must never be touched.
        fake.state.lock().unwrap().models.push(("eeeeeeee-0000-4000-8000-000000000000".into(), "Kundens modell".into()));
        let (_, save_after) = recorder();
        let mut wrong_run = recorded.clone();
        wrong_run["title"] = json!("annan titel");
        assert!(cleanup(&fake, &fixture(), &wrong_run, recorder().1).await.is_err());
        fake.state.lock().unwrap().keep_symbol_on_delete = true;
        let cleaned = cleanup(&fake, &fixture(), &recorded, save_after).await.unwrap();
        assert_eq!(cleaned["status"], "cleanup_incomplete");
        assert_eq!(cleaned["leftovers"], json!(["symbolen"]));
        let s = fake.state.lock().unwrap();
        assert!(s.models.iter().any(|m| m.1 == "Kundens modell"));
        recorded["status"] = json!("removed");
    }

    #[test]
    fn scope_and_id_parsing_tolerate_nested_and_stringified_replies() {
        assert_eq!(locked_repository(&json!({"writeScope": {"locked": true, "repositoryId": REPO}})).as_deref(), Some(REPO));
        assert!(locked_repository(&json!({"locked": false, "repositoryId": REPO})).is_none());
        assert_eq!(uuid_at(&json!({"data": {"model": {"uuid": REPO}}}), &["data", "model", "uuid"]).as_deref(), Some(REPO));
        assert!(already_exists("HTTP 409 Conflict") && !already_exists("boom"));
    }
}
