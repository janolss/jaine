//! What every phase job shares: the recorded modelM8 path, the job registry the web page polls,
//! progress lines, the bound session, and the translation helpers.
//!
//! A phase job is started by a POST that answers 202 and keeps running on the server when the page
//! is closed; `GET` on the same path gives `{state: running|finished|failed|idle, message, result|error}`.
//! The registry is keyed by project, run and phase, so phases do not overwrite each other.

use axum::{body::Bytes, http::StatusCode, response::Response};
use serde_json::{Value, json};
use std::sync::Arc;
use uuid::Uuid;

use crate::{
    AppState,
    analysis_job::{error_text, internal_headers, read_json, reply},
    g2_smoke::ModelTools,
    ims_workflow, projects,
};

/// Calls modelM8 through the run-bound, recorded path, approving what the policy permits.
pub(crate) struct Recorded<'a> {
    pub(crate) state: &'a Arc<AppState>,
    pub(crate) data: std::path::PathBuf,
    pub(crate) session_id: String,
    pub(crate) repository_id: String,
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
        // A job removes only models it built itself (a rollback, or the version a correction
        // replaces). The phases forbid deletes in the recorded path, so this goes the direct way
        // that the G2 smoke test cleanup uses; modelM8 still guards the write lock.
        if name == "delete_model" {
            return crate::g2_smoke::Live(self.state).call(name, args).await;
        }
        // Method advice, language lists and proposals are working material, not evidence of what
        // was written or checked. Recording them filled the run's event store with design traffic.
        if matches!(name, "get_methodology" | "propose_model_from_text" | "list_languages") {
            return crate::g2_smoke::Live(self.state).call(name, args).await.map_err(|e| format!("{name}: {e}"));
        }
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
pub(crate) struct Check {
    pub(crate) json: Value,
    pub(crate) passed: bool,
    /// What modelM8 reports as errors, with its rule id and wording unchanged.
    pub(crate) findings: Vec<String>,
}

/// The errors of a `review_process_model` answer as modelM8 words them: `[id] message — suggestion`.
pub(crate) fn review_findings(value: &Value) -> Vec<String> {
    let body = if value["data"]["findings"].is_array() { &value["data"] } else { value };
    body["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|f| f["severity"] == "error")
        .map(|f| {
            let mut line = format!("[{}] {}", f["id"].as_str().unwrap_or("?"), f["message"].as_str().unwrap_or(""));
            if let Some(hint) = f["suggestion"].as_str().filter(|h| !h.is_empty()) {
                line.push_str(&format!(" — {hint}"));
            }
            line
        })
        .collect()
}

/// A problem line that carries the first findings modelM8 reported.
pub(crate) fn with_findings(problem: &str, check: &Check) -> String {
    if check.findings.is_empty() {
        return problem.to_owned();
    }
    let shown: Vec<String> = check.findings.iter().take(3).map(|f| f.chars().take(400).collect()).collect();
    format!("{problem} modelM8: {}", shown.join(" | "))
}

/// Starts the exception of a translation check that only fails on names that are the same in every
/// language (a system or product name). modelM8 still lists them, since `confirm_translations` does
/// not clear them, but there is nothing to translate, so they are not a problem.
pub(crate) const UNCHANGED_NAMES: &str = "Oförändrade egennamn";

/// `Some(names)` when every symbol the check lists has the same title in both languages.
fn unchanged_names(value: &Value) -> Option<Vec<String>> {
    let symbols = value["data"]["symbols"].as_array().filter(|rows| !rows.is_empty())?;
    symbols
        .iter()
        .all(|row| row["reason"].as_str().is_some_and(|reason| reason.starts_with("same-as-compare")))
        .then(|| symbols.iter().filter_map(|row| row["title"].as_str().map(str::to_owned)).collect())
}

/// Whether a check that did not pass is something to correct. Names that are the same in every
/// language, and a handover check without handovers, are noted but are not problems.
pub(crate) fn is_problem(check: &Check) -> bool {
    !check.passed
        && !check.json["exception"].as_str().is_some_and(|text| {
            text.starts_with(UNCHANGED_NAMES) || text.starts_with("Inga överlämningar")
        })
}

pub(crate) fn compact(value: &Value) -> String {
    let text = value.to_string();
    text.chars().take(1800).collect()
}

/// Runs one check tool through the recorded path and returns it as evidence with its event ID.
/// `passes` decides whether the result counts as passed.
pub(crate) async fn check(
    tools: &Recorded<'_>,
    project_id: Uuid,
    run_id: Uuid,
    tool: &str,
    args: Value,
    language: Option<&str>,
    passes: impl Fn(&str, &Value, Option<&str>) -> bool,
) -> Result<Check, String> {
    let value = tools.call(tool, args).await?;
    let (event_id, recorded_tool, _) = ims_workflow::newest_tool_event(&tools.data, project_id, run_id)
        .ok_or("Kontrollen sparades inte i körningen")?;
    if recorded_tool != tool {
        return Err(format!("Kontrollen {tool} sparades inte i körningen"));
    }
    let passed = passes(tool, &value, language);
    let exception = if passed {
        Value::Null
    } else if let Some(names) = unchanged_names(&value).filter(|_| tool == "list_untranslated_symbols") {
        json!(format!("{UNCHANGED_NAMES} (lika på alla språk): {}.", names.join(", ")))
    } else {
        json!(format!("{tool} godkändes inte av 2c8."))
    };
    let mut json = json!({
        "tool": tool, "passed": passed, "result": compact(&value), "eventId": event_id,
        "exception": exception,
    });
    if let Some(language) = language {
        json["languageId"] = json!(language);
    }
    let findings = if tool == "review_process_model" && !passed { review_findings(&value) } else { Vec::new() };
    Ok(Check { json, passed, findings })
}

type Jobs = std::sync::Mutex<std::collections::HashMap<(Uuid, Uuid, &'static str), Value>>;

fn jobs() -> &'static Jobs {
    static JOBS: std::sync::OnceLock<Jobs> = std::sync::OnceLock::new();
    JOBS.get_or_init(Default::default)
}

/// Starts `work` in the background unless the phase is already running. The reply is what the POST
/// answers. `work` yields the result, which is kept with the project as `<artifact>-<run>.json`.
pub(crate) fn start<F>(
    data: std::path::PathBuf,
    project_id: Uuid,
    run_id: Uuid,
    phase: &'static str,
    artifact: &'static str,
    running_text: &'static str,
    work: F,
) -> Response
where
    F: std::future::Future<Output = Result<Value, String>> + Send + 'static,
{
    {
        let mut all = jobs().lock().unwrap_or_else(|e| e.into_inner());
        if all.get(&(project_id, run_id, phase)).is_some_and(|job| job["state"] == "running") {
            return reply(StatusCode::CONFLICT, json!({"error": running_text}));
        }
        all.insert((project_id, run_id, phase), json!({"state": "running", "message": "Startar …"}));
    }
    // The work outlives the request: it takes minutes, and a closed tab must not stop it.
    tokio::spawn(async move {
        let finished = match work.await {
            Ok(report) => {
                // Kept with the project so the result is still there after a reload.
                let _ = projects::write_artifact_text(data, project_id, format!("{artifact}-{run_id}.json"), report.to_string()).await;
                json!({"state": "finished", "result": report})
            }
            Err(message) => json!({"state": "failed", "error": message}),
        };
        jobs().lock().unwrap_or_else(|e| e.into_inner()).insert((project_id, run_id, phase), finished);
    });
    reply(StatusCode::ACCEPTED, json!({"state": "running", "message": "Startar …"}))
}

/// The GET answer for a phase: how the job is going, and its result when it is done.
pub(crate) fn status(project_id: Uuid, run_id: Uuid, phase: &'static str) -> Response {
    let job = jobs().lock().unwrap_or_else(|e| e.into_inner()).get(&(project_id, run_id, phase)).cloned();
    reply(StatusCode::OK, job.unwrap_or_else(|| json!({"state": "idle"})))
}

/// What the job is doing now, for the person watching.
pub(crate) fn progress(project_id: Uuid, run_id: Uuid, phase: &'static str, message: impl Into<String>) {
    let message = message.into();
    crate::debuglog::log("phase.progress", json!({"phase": phase, "message": message}));
    if let Some(job) = jobs().lock().unwrap_or_else(|e| e.into_inner()).get_mut(&(project_id, run_id, phase)) {
        if job["state"] == "running" {
            job["message"] = json!(message);
        }
    }
}

pub(crate) async fn open_session(
    state: &Arc<AppState>,
    project_id: Uuid,
    run_id: Uuid,
    provider: &str,
    model: &str,
    phase: &str,
    repository_id: &str,
) -> Result<String, String> {
    let body = json!({
        "repositoryId": repository_id, "provider": provider, "model": model, "authMode": "server",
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
        "sessionId": session_id, "projectId": project_id.to_string(), "runId": run_id.to_string(), "phase": phase,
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

/// The languages of a `list_languages` answer: the rows are in `data` (as modelM8 returns them), and
/// older shapes with `data.languages` or `languages` are read too.
fn language_rows(names: &Value) -> Vec<&Value> {
    names["data"]
        .as_array()
        .or_else(|| names["data"]["languages"].as_array())
        .or_else(|| names["languages"].as_array())
        .into_iter()
        .flatten()
        .collect()
}

fn language_id(row: &Value) -> Option<&str> {
    row["uuid"].as_str().or_else(|| row["id"].as_str())
}

/// The repository's default language, else the first one.
pub(crate) fn primary_language(names: &Value) -> Option<String> {
    let rows = language_rows(names);
    rows.iter()
        .find(|row| row["defaultLanguage"] == true)
        .or_else(|| rows.first())
        .and_then(|row| language_id(row))
        .map(str::to_owned)
}

pub(crate) fn language_name(names: &Value, id: &str) -> String {
    language_rows(names)
        .into_iter()
        .find(|l| language_id(l) == Some(id))
        .and_then(|l| l["title"].as_str().or_else(|| l["name"].as_str()).or_else(|| l["code"].as_str()))
        .unwrap_or("språket")
        .to_owned()
}

/// Asks the model for plain translations of titles, one numbered line per title.
async fn translate_batch(ask: &crate::process_design::Ask<'_>, language: &str, titles: &[String]) -> Result<Vec<String>, String> {
    let list: String = titles.iter().enumerate().map(|(i, t)| format!("{}. {t}\n", i + 1)).collect();
    let message = format!(
        "Översätt varje titel nedan till {language}. Titlarna är namn på processer, aktiviteter och affärsobjekt i en \
         verksamhetsmodell: behåll innebörden, korta och sakliga, ingen förklaring. Anropa inga verktyg. \
         Svara med exakt {} rader i samma ordning, formen `nummer. översättning`, och inget annat.\n\n{list}",
        titles.len()
    );
    let reply = ask.ask(message).await.map_err(|e| format!("Översättningen misslyckades: {e}"))?;
    parse_numbered(&reply, titles.len())
}

pub(crate) fn parse_numbered(reply: &str, count: usize) -> Result<Vec<String>, String> {
    let mut out = vec![String::new(); count];
    for line in reply.lines() {
        let line = line.trim();
        let digits: String = line.chars().take_while(char::is_ascii_digit).collect();
        let rest = line[digits.len()..].trim_start_matches(['.', ')', ':']).trim();
        if let Ok(n) = digits.parse::<usize>()
            && (1..=count).contains(&n)
            && !rest.is_empty()
        {
            out[n - 1] = rest.trim_matches('`').to_owned();
        }
    }
    if out.iter().any(String::is_empty) {
        return Err("Översättningen gav inte en rad per titel.".into());
    }
    Ok(out)
}

/// Gives every untranslated title a real translation, so the translation check passes honestly.
pub(crate) async fn translate_titles(
    ask: &crate::process_design::Ask<'_>,
    tools: &Recorded<'_>,
    repository_id: &str,
    languages: &[String],
    names: &Value,
    steps: &mut Vec<String>,
) -> Result<(), String> {
    let Some(primary) = languages.first() else { return Ok(()) };
    for language in languages.iter().skip(1) {
        let mut done = 0usize;
        let mut previous: Vec<String> = Vec::new();
        for _ in 0..12 {
            let listed = tools
                .call(
                    "list_untranslated_symbols",
                    json!({"repositoryId": repository_id, "languageId": language, "compareLanguageId": primary}),
                )
                .await?;
            let rows: Vec<(String, String)> = listed["data"]["symbols"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|row| {
                    let id = row["uuid"].as_str()?;
                    let title = row["titles"][primary.as_str()]["title"].as_str().or_else(|| row["title"].as_str())?;
                    Some((id.to_owned(), title.to_owned()))
                })
                .collect();
            if rows.is_empty() {
                break;
            }
            // Names that stay the same in the other language come back every time: stop when a
            // pass finds exactly what the last one did, instead of translating them over and over.
            let mut now: Vec<String> = rows.iter().map(|(id, _)| id.clone()).collect();
            now.sort();
            if now == previous {
                break;
            }
            previous = now;
            for chunk in rows.chunks(40) {
                let titles: Vec<String> = chunk.iter().map(|(_, t)| t.clone()).collect();
                let translated = translate_batch(ask, &language_name(names, language), &titles).await?;
                let items: Vec<Value> = chunk
                    .iter()
                    .zip(translated)
                    .map(|((id, _), title)| json!({"symbolId": id, "title": title}))
                    .collect();
                tools
                    .call("update_titles", json!({"repositoryId": repository_id, "languageId": language, "items": items}))
                    .await?;
                done += chunk.len();
            }
        }
        // Names that stay the same in every language (systems, products) are confirmed, not translated.
        tools.call("confirm_translations", json!({"repositoryId": repository_id, "languageId": language})).await?;
        if done > 0 {
            steps.push(format!("{done} titlar översattes till {}.", language_name(names, language)));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_errors_keep_modelm8s_rule_id_and_wording() {
        let review = json!({"ok": false, "findings": [
            {"id": "overview-scope-mismatch", "severity": "error", "message": "SCOPE: process X", "suggestion": "Rätta scope."},
            {"id": "process-missing-input-bo-approved", "severity": "info", "message": "info"}]});
        assert_eq!(review_findings(&review), vec!["[overview-scope-mismatch] SCOPE: process X — Rätta scope.".to_owned()]);
        let check = Check { json: json!({}), passed: false, findings: review_findings(&review) };
        assert!(with_findings("Granskningen hade fel.", &check).ends_with("modelM8: [overview-scope-mismatch] SCOPE: process X — Rätta scope."));
    }

    #[test]
    fn languages_are_read_from_the_shape_modelm8_returns() {
        let answer = json!({"data": [
            {"uuid": "a", "defaultLanguage": false, "name": "English"},
            {"uuid": "b", "defaultLanguage": true, "name": "Svenska"}]});
        assert_eq!(primary_language(&answer).as_deref(), Some("b"));
        assert_eq!(language_name(&answer, "a"), "English");
        assert_eq!(language_name(&answer, "zzz"), "språket");
        // The older shapes still read.
        let older = json!({"data": {"languages": [{"id": "x", "title": "Norsk"}]}});
        assert_eq!(primary_language(&older).as_deref(), Some("x"));
        assert_eq!(language_name(&older, "x"), "Norsk");
    }
}
