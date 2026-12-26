//! Every name the run gives something is checked against modelM8's naming rules
//! (check_titles) before it is written: in a proposal before it can be applied, and in each
//! write that creates or renames something. A name of a product, system or document keeps
//! the form its source gives it, so only the language rule leaves those alone.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Map, Value, json};

use super::gate::Backend;
use super::store::Store;

/// How often a work item's names are refused before they are let through.
const REFUSALS: i64 = 2;

/// Whether names that break the rules still stop the work item being built. A rule the model
/// cannot satisfy must not stop the run: after [`REFUSALS`] refusals, or when [`release`]
/// has been called, the names are accepted and noted for the user's review.
pub(super) fn enforced(store: &Store, run_id: &str) -> bool {
    let (refused, released) = store.name_refusals(run_id, &item(store, run_id));
    !released && refused < REFUSALS
}

/// Records what happens to names that break the rules; true when they are refused.
pub(super) fn judge(store: &Arc<Store>, run_id: &str, epoch: i64, lines: &[String]) -> bool {
    let refuse = enforced(store, run_id);
    let (kind, message, data) = if refuse {
        (
            "names.refused",
            "Namn avvisade mot namnreglerna.".to_owned(),
            json!({"item": item(store, run_id)}),
        )
    } else {
        let titles: Vec<&str> = lines.iter().filter_map(|line| titled(line)).collect();
        (
            "names.accepted",
            format!(
                "Namn släpptes igenom trots namnreglerna, kontrollera dem: {}",
                titles.join(", ")
            ),
            json!({"item": item(store, run_id), "names": titles}),
        )
    };
    let _ = store.activity(run_id, epoch, kind, &message, data);
    refuse
}

/// Stops enforcing the rules for the work item, if its names have been refused: called when
/// the model used up its reply without calling anything. True when it did so.
pub(super) fn release(store: &Arc<Store>, run_id: &str, epoch: i64) -> bool {
    let item = item(store, run_id);
    let (refused, released) = store.name_refusals(run_id, &item);
    refused > 0
        && !released
        && store
            .activity(
                run_id,
                epoch,
                "names.released",
                "Namnreglerna spärrar inte längre det här objektet: modellen kom inte vidare.",
                json!({"item": item}),
            )
            .is_ok()
}

fn item(store: &Store, run_id: &str) -> String {
    store
        .active_work_item(run_id)
        .ok()
        .flatten()
        .map(|item| item.id)
        .unwrap_or_default()
}

/// The name a line of [`listed`] is about.
fn titled(line: &str) -> Option<&str> {
    line.strip_prefix("- \"")?.split("\": ").next()
}

/// A name a call would write, with what it names and the language it is written in.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Name {
    pub(super) title: String,
    pub(super) object_type: String,
    /// The repository language of the write, when the call names one.
    pub(super) language_id: Option<String>,
}

fn push(out: &mut Vec<Name>, title: Option<&str>, object_type: &str, language_id: Option<&str>) {
    let Some(title) = title.map(str::trim).filter(|t| !t.is_empty()) else {
        return;
    };
    let name = Name {
        title: title.to_owned(),
        object_type: object_type.to_owned(),
        language_id: language_id.map(str::to_owned),
    };
    if !out.contains(&name) {
        out.push(name);
    }
}

fn texts(value: &Value) -> impl Iterator<Item = &str> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

/// The names of a proposal: the process, the steps of its chain and the roles, documents and
/// systems of its activities.
pub(super) fn proposed(proposal: &Value, language_id: Option<&str>) -> Vec<Name> {
    let mut out = Vec::new();
    let process = proposal["processTitle"]
        .as_str()
        .or_else(|| proposal["title"].as_str());
    push(&mut out, process, "process", language_id);
    for node in proposal["chain"].as_array().into_iter().flatten() {
        if node["symbolId"].as_str().is_some_and(|id| !id.is_empty()) {
            continue;
        }
        let kind = node["objectType"]
            .as_str()
            .or_else(|| node["kind"].as_str())
            .unwrap_or("activity");
        push(&mut out, node["title"].as_str(), kind, language_id);
    }
    // A proposal lists an activity twice, and only one of the lists gives the types of what it
    // uses: a document must not be checked as a system because the other list leaves it out.
    let listed = |field: &str| -> Map<String, Value> {
        ["activities", "steps"]
            .iter()
            .flat_map(|key| proposal[*key].as_array().into_iter().flatten())
            .filter_map(|item| item[field].as_object())
            .flatten()
            .map(|(name, kind)| (name.clone(), kind.clone()))
            .collect()
    };
    let types = listed("usedByTypes");
    let controls = listed("controlledByTypes");
    let parts = |out: &mut Vec<Name>, item: &Value| {
        for role in texts(&item["performers"]).chain(item["performerTitle"].as_str()) {
            push(out, Some(role), "role", language_id);
        }
        for document in texts(&item["controlledBy"]).chain(texts(&item["documents"])) {
            let kind = controls
                .get(document)
                .and_then(Value::as_str)
                .unwrap_or("core_document");
            push(out, Some(document), kind, language_id);
        }
        for system in texts(&item["usedBy"]) {
            let kind = item["usedByTypes"][system]
                .as_str()
                .or_else(|| types.get(system).and_then(Value::as_str))
                .unwrap_or("application");
            push(out, Some(system), kind, language_id);
        }
    };
    for activity in proposal["activities"].as_array().into_iter().flatten() {
        push(
            &mut out,
            activity["title"].as_str(),
            "activity",
            language_id,
        );
        parts(&mut out, activity);
    }
    for step in proposal["steps"].as_array().into_iter().flatten() {
        let kind = step["objectType"].as_str().unwrap_or("activity");
        push(&mut out, step["title"].as_str(), kind, language_id);
        parts(&mut out, step);
        for object in texts(&step["inputs"]).chain(texts(&step["outputs"])) {
            push(&mut out, Some(object), "businessObject", language_id);
        }
    }
    out
}

/// The names a write would give: what it creates, and the titles it gives models. A symbol
/// renamed by id is not told apart from a product or system name, so it is left out.
pub(super) fn written(tool: &str, args: &Map<String, Value>) -> Vec<Name> {
    let mut out = Vec::new();
    let language = args.get("languageId").and_then(Value::as_str);
    let text = |key: &str| args.get(key).and_then(Value::as_str);
    let reused = |key: &str| text(key).is_some_and(|id| !id.is_empty());
    match tool {
        "create_process_model" => push(&mut out, text("title"), "process", language),
        "create_process_map" => {
            push(&mut out, text("title"), "processMap", language);
            for node in args
                .get("chain")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if node["symbolId"].as_str().is_none_or(str::is_empty) {
                    let kind = node["kind"].as_str().unwrap_or("process");
                    push(&mut out, node["title"].as_str(), kind, language);
                }
            }
        }
        "create_symbol" => push(
            &mut out,
            text("title"),
            text("objectType").unwrap_or("activity"),
            language,
        ),
        "add_process_step" if !reused("symbolId") => push(
            &mut out,
            text("title"),
            text("objectType").unwrap_or("activity"),
            language,
        ),
        "set_activity_performer" if !reused("performerSymbolId") => {
            push(&mut out, text("performerTitle"), "role", language);
        }
        "set_activity_controls" if !reused("controlsSymbolId") => {
            push(
                &mut out,
                text("controlsTitle"),
                text("objectType").unwrap_or("core_document"),
                language,
            );
        }
        "set_activity_used_by" if !reused("usedBySymbolId") => push(
            &mut out,
            text("usedByTitle"),
            text("objectTypeHint").unwrap_or("application"),
            language,
        ),
        "apply_model_proposal" => {
            if let Some(proposal) = args.get("proposal").filter(|p| p.is_object()) {
                out = proposed(proposal, language);
            }
        }
        "update_titles" => {
            let model_title = |item: &Map<String, Value>| {
                item.get("modelId").is_some()
                    && ["symbolId", "edgeId"]
                        .iter()
                        .all(|key| item.get(*key).is_none_or(Value::is_null))
            };
            if model_title(args) {
                push(&mut out, text("title"), "process", language);
                if let Some(titles) = args.get("titles").and_then(Value::as_object) {
                    for (id, title) in titles {
                        push(&mut out, title.as_str(), "process", Some(id));
                    }
                }
            }
            for item in args
                .get("items")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(item) = item.as_object().filter(|item| model_title(item)) else {
                    continue;
                };
                let language = item.get("languageId").and_then(Value::as_str).or(language);
                push(
                    &mut out,
                    item.get("title").and_then(Value::as_str),
                    "process",
                    language,
                );
            }
        }
        _ => {}
    }
    out
}

fn document(object_type: &str) -> bool {
    object_type.to_ascii_lowercase().contains("document")
}

fn proper_name(object_type: &str) -> bool {
    let kind = object_type.to_ascii_lowercase();
    ["application", "system"]
        .iter()
        .any(|word| kind.contains(word))
}

/// The issues that stop a write. A document is called what it is called, so no rule stops
/// its name; a product or system keeps its own name in every language.
fn stopping(issues: Vec<Value>) -> Vec<Value> {
    issues
        .into_iter()
        .filter(|issue| {
            let kind = issue["objectType"].as_str().unwrap_or_default();
            !document(kind) && (issue["rule"] != "title-language" || !proper_name(kind))
        })
        .collect()
}

/// What modelM8 finds wrong with the titles, in one language. An answer without its list
/// of issues is an error: the names are then not checked.
pub(super) async fn check<B: Backend>(
    backend: &B,
    titles: Vec<Value>,
    language: &str,
    timeout: Duration,
) -> Result<Vec<Value>, ()> {
    if titles.is_empty() {
        return Ok(Vec::new());
    }
    let read = tokio::time::timeout(
        timeout,
        backend.call(
            "check_titles",
            json!({"titles": titles, "language": language}),
        ),
    )
    .await
    .map_err(|_| ())?
    .map_err(|_| ())?;
    read.get("issues")
        .or_else(|| read.pointer("/data/issues"))
        .and_then(Value::as_array)
        .cloned()
        .ok_or(())
}

/// One line per name, with each rule it breaks once.
pub(super) fn listed(issues: &[Value]) -> Vec<String> {
    let mut names: Vec<(String, Vec<String>)> = Vec::new();
    for issue in issues {
        let title = issue["title"].as_str().unwrap_or_default().to_owned();
        let rule = issue["rule"].as_str().unwrap_or_default();
        let hint = issue["hint"].as_str().unwrap_or_default().trim();
        let found = format!("{rule}: {hint}");
        match names.iter_mut().find(|(name, _)| *name == title) {
            Some((_, rules)) if !rules.contains(&found) => rules.push(found),
            Some(_) => {}
            None => names.push((title, vec![found])),
        }
    }
    names
        .iter()
        .map(|(name, rules)| format!("- \"{name}\": {}", rules.join(" ")))
        .collect()
}

/// The language label of a repository language id, as list_languages gives the rows.
pub(super) fn language_of(rows: &[Value], id: &str) -> Option<String> {
    rows.iter()
        .find(|row| {
            ["uuid", "id", "languageId"]
                .iter()
                .any(|key| row[*key].as_str() == Some(id))
        })
        .and_then(|row| {
            ["locale", "code", "iso", "name", "title"]
                .iter()
                .find_map(|key| row[*key].as_str().filter(|s| !s.is_empty()))
                .map(str::to_owned)
        })
}

/// The names that break the rules, as lines to show, checked in the language each is
/// written in (`default` when the call names none). Err when modelM8 could not check them.
pub(super) async fn problems<B: Backend>(
    backend: &B,
    names: &[Name],
    rows: &[Value],
    default: &str,
    timeout: Duration,
) -> Result<Vec<String>, String> {
    const UNCHECKED: &str = "modelM8 could not check the names (check_titles). Try again: nothing is written until its names are checked.";
    let mut groups: Vec<(String, Vec<&Name>)> = Vec::new();
    for name in names {
        let language = name
            .language_id
            .as_deref()
            .and_then(|id| language_of(rows, id))
            .unwrap_or_else(|| default.to_owned());
        match groups.iter_mut().find(|(l, _)| *l == language) {
            Some((_, list)) => list.push(name),
            None => groups.push((language, vec![name])),
        }
    }
    let mut lines = Vec::new();
    for (language, list) in groups {
        let titles = list
            .iter()
            .map(|n| json!({"title": n.title, "objectType": n.object_type}))
            .collect();
        let issues = check(backend, titles, &language, timeout)
            .await
            .map_err(|()| UNCHECKED.to_owned())?;
        let kept = stopping(issues);
        lines.extend(
            listed(&kept)
                .into_iter()
                .map(|line| format!("{line} (in {language})")),
        );
    }
    Ok(lines)
}

/// What the agent is told when names stop a write or a proposal.
/// The names a proposal would give once these are renamed in it.
pub(super) fn renamed(proposal: &Value, renames: &Map<String, Value>) -> Vec<Name> {
    let mut names = proposed(proposal, None);
    for name in &mut names {
        if let Some(new) = renames.get(&name.title).and_then(Value::as_str) {
            new.clone_into(&mut name.title);
        }
    }
    names
}

pub(super) fn refusal(lines: &[String]) -> String {
    format!(
        "{} name(s) break modelM8's naming rules or are not in the language they are written in. Processes and activities are named with an infinitive verb and a noun; roles, business objects and every other name are written in the language of the write (translate a role such as Account Manager); only a product, system or document keeps its own name. Rename these and call again:\n{}",
        lines.len(),
        lines.join("\n")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap()
    }

    #[test]
    fn no_rule_stops_the_name_of_a_document() {
        let issue = |kind: &str, rule: &str| json!({"objectType": kind, "rule": rule});
        let kept = stopping(vec![
            issue("core_document", "joint-name"),
            issue("mt_document", "title-length"),
            issue("core_document", "title-language"),
            issue("application", "joint-name"),
            issue("application", "title-language"),
            issue("role", "title-language"),
        ]);
        assert_eq!(
            kept,
            [
                issue("application", "joint-name"),
                issue("role", "title-language")
            ]
        );
    }

    #[test]
    fn a_requirement_that_controls_is_checked_as_a_requirement() {
        let names = proposed(
            &json!({
                "title": "Genomföra revision",
                "activities": [{"title": "Skriva rapport", "controlledBy": ["Svar inom två dagar"],
                    "controlledByTypes": {"Svar inom två dagar": "requirement"}}],
                "steps": [{"title": "Skriva rapport", "controlledBy": ["Svar inom två dagar"]}],
            }),
            Some("sv"),
        );
        let kinds: Vec<&str> = names
            .iter()
            .filter(|n| n.title == "Svar inom två dagar")
            .map(|n| n.object_type.as_str())
            .collect();
        assert!(
            !kinds.is_empty() && kinds.iter().all(|k| *k == "requirement"),
            "{kinds:?}"
        );
    }

    #[test]
    fn a_document_typed_in_one_list_is_not_a_system_in_the_other() {
        let names = proposed(
            &json!({
                "title": "Genomföra revision",
                "activities": [{"title": "Skriva rapport", "usedBy": ["Mall Revisionsrapport"],
                    "usedByTypes": {"Mall Revisionsrapport": "core_document"}}],
                "steps": [{"title": "Skriva rapport", "usedBy": ["Mall Revisionsrapport"]}],
            }),
            None,
        );
        let kinds: Vec<&str> = names
            .iter()
            .filter(|n| n.title == "Mall Revisionsrapport")
            .map(|n| n.object_type.as_str())
            .collect();
        assert_eq!(kinds, ["core_document"]);
    }

    #[test]
    fn a_proposal_names_its_process_steps_roles_documents_and_systems() {
        let proposal = json!({
            "proposalId": "p", "title": "Genomföra försäljning",
            "chain": [
                {"kind": "businessObject", "title": "Kundbehov", "objectType": "businessObject"},
                {"kind": "activity", "title": "Kvalificera affär", "objectType": "activity"},
                {"kind": "activity", "title": "Återanvänd", "objectType": "activity", "symbolId": "s"},
            ],
            "activities": [{"title": "Kvalificera affär", "performers": ["Account Manager"],
                "controlledBy": ["Qualification Template"], "usedBy": ["Cinode CRM"],
                "usedByTypes": {"Cinode CRM": "application"}}],
        });
        let names: Vec<(String, String)> = proposed(&proposal, None)
            .into_iter()
            .map(|n| (n.title, n.object_type))
            .collect();
        let pair = |t: &str, k: &str| (t.to_owned(), k.to_owned());
        assert_eq!(
            names,
            vec![
                pair("Genomföra försäljning", "process"),
                pair("Kundbehov", "businessObject"),
                pair("Kvalificera affär", "activity"),
                pair("Account Manager", "role"),
                pair("Qualification Template", "core_document"),
                pair("Cinode CRM", "application"),
            ]
        );
    }

    #[test]
    fn a_write_names_what_it_creates_and_the_titles_of_models() {
        let titles = |tool: &str, args: Value| -> Vec<String> {
            written(tool, &map(args))
                .into_iter()
                .map(|n| n.title)
                .collect()
        };
        assert_eq!(
            titles("create_process_model", json!({"title": "Hantera IT"})),
            ["Hantera IT"]
        );
        assert_eq!(
            titles("set_activity_performer", json!({"performerTitle": "Sales"})),
            ["Sales"]
        );
        assert!(
            titles(
                "set_activity_performer",
                json!({"performerTitle": "Sales", "performerSymbolId": "s"})
            )
            .is_empty()
        );
        assert!(titles("add_process_step", json!({"title": "X", "symbolId": "s"})).is_empty());
        assert!(
            titles(
                "update_titles",
                json!({"symbolId": "s", "title": "Manager Portal"})
            )
            .is_empty()
        );
        let renamed = written(
            "update_titles",
            &map(
                json!({"modelId": "m", "title": "Hantera IT", "languageId": "sv", "titles": {"en": "Manage IT"}}),
            ),
        );
        assert_eq!(renamed.len(), 2);
        assert_eq!(renamed[1].language_id.as_deref(), Some("en"));
        assert!(titles("link_document", json!({"title": "Sales Practice"})).is_empty());
    }

    #[test]
    fn a_language_id_is_told_by_its_row() {
        let rows = vec![
            json!({"uuid": "a", "name": "Svenska", "defaultLanguage": true}),
            json!({"uuid": "b", "locale": "en_US"}),
        ];
        assert_eq!(language_of(&rows, "a").as_deref(), Some("Svenska"));
        assert_eq!(language_of(&rows, "b").as_deref(), Some("en_US"));
        assert_eq!(language_of(&rows, "c"), None);
    }

    struct Rules;

    impl Backend for Rules {
        async fn call(
            &self,
            _tool: &str,
            args: Value,
        ) -> Result<Value, super::super::gate::BackendError> {
            let issues: Vec<Value> = args["titles"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|t| t["title"].as_str().is_some_and(|t| t.contains("Manager")))
                .map(|t| json!({"title": t["title"], "objectType": t["objectType"], "rule": "title-language", "hint": "Looks en."}))
                .collect();
            Ok(json!({"ok": issues.is_empty(), "issues": issues}))
        }
    }

    #[tokio::test]
    async fn a_product_keeps_its_name_but_a_role_is_translated() {
        let names = vec![
            Name {
                title: "Account Manager".into(),
                object_type: "role".into(),
                language_id: None,
            },
            Name {
                title: "Manager Portal".into(),
                object_type: "application".into(),
                language_id: None,
            },
        ];
        let lines = problems(&Rules, &names, &[], "sv_SE", Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(
            lines,
            ["- \"Account Manager\": title-language: Looks en. (in sv_SE)"]
        );
        assert!(refusal(&lines).starts_with("1 name(s)"));
    }
}
