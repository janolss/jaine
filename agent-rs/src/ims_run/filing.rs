//! Puts the source files into the repository as documents, each marked with its type, with a
//! saved list per type, and links them to the symbols of a model. JAIne does this itself:
//! it follows from the file names and needs no judgement.

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use super::RunView;
use super::context::{self, Phase};
use super::documents::{self, DocumentType};
use super::engine::Cancel;
use super::gate::{Backend, Outcome, RunHandle};

/// Failures in a row after which the rest is left: something is wrong with all of them.
const GIVE_UP: usize = 5;

pub(super) enum Stop {
    /// A write may or may not have been made.
    Unknown(String),
    Failed(String),
}

fn done(outcome: Outcome) -> Result<Value, Stop> {
    match outcome {
        Outcome::Done { result, .. } => Ok(match result {
            Value::String(text) => serde_json::from_str(&text).unwrap_or(Value::String(text)),
            result => result,
        }),
        Outcome::Unknown { reason, .. } => Err(Stop::Unknown(reason)),
        other => Err(Stop::Failed(other.for_model("document"))),
    }
}

async fn call<B: Backend>(
    handle: &RunHandle<'_, B>,
    tool: &str,
    args: Value,
) -> Result<Value, Stop> {
    let Value::Object(args) = args else {
        return Err(Stop::Failed("invalid arguments".into()));
    };
    done(handle.execute(tool, args, true).await)
}

/// The repository's languages and document types, read once for many documents.
struct Filing<'a> {
    repository: &'a str,
    /// (id, locale), the default language first.
    languages: Vec<(String, String)>,
    types: HashMap<DocumentType, String>,
}

fn titles(languages: &[(String, String)], title: impl Fn(bool) -> String) -> Map<String, Value> {
    languages
        .iter()
        .map(|(id, locale)| (id.clone(), json!(title(locale.starts_with("sv")))))
        .collect()
}

/// The locale of a language row. 2c8 does not give one, so it is the decided language that
/// the row's name stands for; a repository with one language has the first decided.
fn locale_of(row: &Value, decided: &[String]) -> Option<String> {
    let name = row["name"].as_str().or_else(|| row["iso"].as_str());
    decided
        .iter()
        .find(|locale| name.is_some_and(|name| super::languages::same_language(locale, name)))
        .or_else(|| decided.first())
        .cloned()
}

impl<'a> Filing<'a> {
    async fn open<B: Backend>(
        handle: &RunHandle<'_, B>,
        repository: &'a str,
    ) -> Result<Filing<'a>, Stop> {
        let decided = handle
            .store
            .decided_languages(handle.run_id)
            .unwrap_or_default();
        let rows = super::languages::rows(handle.backend, repository, handle.call_timeout)
            .await
            .map_err(Stop::Failed)?;
        let mut languages: Vec<(bool, String, String)> = rows
            .iter()
            .filter_map(|row| {
                Some((
                    row["defaultLanguage"] != true && row["default"] != true,
                    row["uuid"]
                        .as_str()
                        .or_else(|| row["id"].as_str())?
                        .to_owned(),
                    row["locale"]
                        .as_str()
                        .map(str::to_owned)
                        .or_else(|| locale_of(row, &decided))
                        .unwrap_or_default(),
                ))
            })
            .collect();
        languages.sort_by_key(|(other, _, _)| *other);
        if languages.is_empty() {
            return Err(Stop::Failed(
                "the repository's languages are unknown".into(),
            ));
        }
        Ok(Filing {
            repository,
            languages: languages.into_iter().map(|(_, id, l)| (id, l)).collect(),
            types: HashMap::new(),
        })
    }

    /// The id of the document type, which is created when the repository has none so named.
    async fn type_id<B: Backend>(
        &mut self,
        handle: &RunHandle<'_, B>,
        kind: DocumentType,
    ) -> Result<String, Stop> {
        if let Some(id) = self.types.get(&kind) {
            return Ok(id.clone());
        }
        let read = call(
            handle,
            "list_document_types",
            json!({"repositoryId": self.repository}),
        )
        .await?;
        let found = ["/data/documentTypes", "/documentTypes", "/data"]
            .iter()
            .find_map(|path| read.pointer(path).and_then(Value::as_array))
            .into_iter()
            .flatten()
            .find(|row| {
                let named = |name: &str| {
                    let name = name.trim().to_lowercase();
                    name == kind.name(true).to_lowercase()
                        || name == kind.name(false).to_lowercase()
                };
                row["title"].as_str().is_some_and(named)
                    || row["titles"].as_object().is_some_and(|titles| {
                        titles
                            .values()
                            .any(|t| t["title"].as_str().is_some_and(named))
                    })
            })
            .and_then(|row| row["uuid"].as_str())
            .map(str::to_owned);
        let id = match found {
            Some(id) => id,
            None => {
                let titles: Map<String, Value> =
                    titles(&self.languages, |sv| kind.name(sv).to_owned())
                        .into_iter()
                        .map(|(id, title)| (id, json!({"title": title})))
                        .collect();
                let made = call(
                    handle,
                    "create_document_type",
                    json!({"repositoryId": self.repository, "body": {"titles": titles}}),
                )
                .await?;
                made.pointer("/data/uuid")
                    .or_else(|| made.get("uuid"))
                    .and_then(Value::as_str)
                    .ok_or_else(|| Stop::Failed("the document type got no id".into()))?
                    .to_owned()
            }
        };
        self.types.insert(kind, id.clone());
        Ok(id)
    }

    /// The document of a source file, made with its type unless it already exists.
    async fn document<B: Backend>(
        &mut self,
        handle: &RunHandle<'_, B>,
        file: &str,
        files: &[String],
    ) -> Result<String, Stop> {
        let kind = self.type_id(handle, DocumentType::of(file)).await?;
        let title = documents::title_among(file, files);
        let made = call(
            handle,
            "link_document",
            json!({"repositoryId": self.repository, "documentRootKey": "ims-sources",
                "relativePath": file, "title": title, "languageId": self.languages[0].0,
                "titles": titles(&self.languages, |_| title.clone()),
                "documentTypeIds": [kind]}),
        )
        .await?;
        made.pointer("/data/documentId")
            .or_else(|| made.get("documentId"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| Stop::Failed("the document got no id".into()))
    }
}

/// Makes a document of every source file, archived ones excepted, and a list for each type
/// used. Safe to repeat: an existing document, type or list is used again.
pub(super) async fn register<B: Backend>(
    handle: &RunHandle<'_, B>,
    view: &RunView,
    lists_offered: bool,
    cancel: &Cancel,
) -> Result<(), Stop> {
    let (store, run_id, epoch) = (handle.store, handle.run_id, handle.epoch);
    let Some(repository) = view.repository_id.as_deref() else {
        return Ok(());
    };
    let Ok(files) = store.source_names(run_id) else {
        return Ok(());
    };
    let wanted: Vec<&String> = files.iter().filter(|f| !documents::archived(f)).collect();
    if wanted.is_empty() || store.documents_registered(run_id, repository) {
        return Ok(());
    }
    let mut filing = Filing::open(handle, repository).await?;
    let (mut made, mut failed, mut in_a_row) = (0, Vec::new(), 0);
    for (index, file) in wanted.iter().enumerate() {
        if cancel.is_cancelled() {
            return Ok(());
        }
        if index % 25 == 0 {
            let _ = store.activity(
                run_id,
                epoch,
                "documents.registering",
                &format!(
                    "Källdokumenten läggs in i repot: {index} av {}",
                    wanted.len()
                ),
                json!({}),
            );
        }
        match filing.document(handle, file, &files).await {
            Ok(_) => (made, in_a_row) = (made + 1, 0),
            Err(Stop::Failed(why)) => {
                in_a_row += 1;
                failed.push(json!({"file": file, "error": context::clip(&why, 300)}));
                if in_a_row == GIVE_UP {
                    let _ = store.activity(
                        run_id,
                        epoch,
                        "documents.failed",
                        "Källdokumenten kunde inte läggas in i repot",
                        json!({"errors": failed}),
                    );
                    return Err(Stop::Failed(why));
                }
            }
            Err(unknown) => return Err(unknown),
        }
    }
    // A file that failed once is tried again after the others: a lost connection is usually
    // gone by then, and a file that is already there is found again, not made twice.
    let retry: Vec<String> = failed
        .iter()
        .filter_map(|row| row["file"].as_str().map(str::to_owned))
        .collect();
    failed.clear();
    for file in &retry {
        if cancel.is_cancelled() {
            return Ok(());
        }
        match filing.document(handle, file, &files).await {
            Ok(_) => made += 1,
            Err(Stop::Failed(why)) => {
                failed.push(json!({"file": file, "error": context::clip(&why, 300)}));
            }
            Err(unknown) => return Err(unknown),
        }
    }
    let mut lists = 0;
    if lists_offered {
        let kinds: Vec<(DocumentType, String)> = filing
            .types
            .iter()
            .map(|(kind, id)| (*kind, id.clone()))
            .collect();
        let (language, locale) = filing.languages[0].clone();
        for (kind, id) in kinds {
            let names = titles(&filing.languages, |sv| kind.list_name(sv).to_owned());
            match call(
                handle,
                "create_document_list",
                json!({"repositoryId": repository, "documentTypeId": id, "titles": names,
                    "languageId": language, "locale": locale}),
            )
            .await
            {
                Ok(_) => lists += 1,
                Err(Stop::Failed(why)) => {
                    failed.push(
                        json!({"list": kind.list_name(true), "error": context::clip(&why, 300)}),
                    );
                }
                Err(unknown) => return Err(unknown),
            }
        }
    }
    // Not recorded as done while a file is missing, so that the next start tries it again.
    let (kind, message) = if failed.is_empty() {
        (
            "documents.registered",
            format!("{made} källdokument finns i repot, {lists} dokumentlistor"),
        )
    } else {
        (
            "documents.failed",
            format!(
                "{made} källdokument finns i repot, {} saknas, {lists} dokumentlistor",
                failed.len()
            ),
        )
    };
    let _ = store.activity(
        run_id,
        epoch,
        kind,
        &message,
        json!({"repositoryId": repository, "documents": made, "lists": lists, "failed": failed}),
    );
    Ok(())
}

/// Links the source files to the document symbols and activities of a model just written.
/// Returns the number linked and what the agent is told.
pub(super) async fn link<B: Backend>(
    handle: &RunHandle<'_, B>,
    view: &RunView,
    model: &str,
    written: &Value,
) -> Result<(usize, String), Stop> {
    let none = (0, String::new());
    let (store, run_id) = (handle.store, handle.run_id);
    let (Some(repository), Ok(files)) = (view.repository_id.as_deref(), store.source_names(run_id))
    else {
        return Ok(none);
    };
    let flow = context::current_flow(store, view);
    let plan = documents::plan(written, flow.as_ref(), &files);
    if plan.links.is_empty() && plan.open.is_empty() && plan.unlinked.is_empty() {
        return Ok(none);
    }
    let pilot = Phase::of(store, view) == (Phase::Write { pilot: true });
    let mut filing = if plan.links.is_empty() {
        None
    } else {
        match Filing::open(handle, repository).await {
            Ok(filing) => Some(filing),
            Err(Stop::Failed(_)) => None,
            Err(unknown) => return Err(unknown),
        }
    };
    let (mut linked, mut open) = (Vec::new(), plan.open);
    for link in plan.links {
        let title = documents::title_among(&link.file, &files);
        let attached = match filing.as_mut() {
            Some(filing) => match filing.document(handle, &link.file, &files).await {
                Ok(id) if pilot => call(
                    handle,
                    "link_documents_to_exclusive_model_symbol",
                    json!({"repositoryId": repository, "modelId": model,
                        "symbolId": link.symbol_id, "documentIds": [id]}),
                )
                .await
                .map(|_| ()),
                Ok(id) => call(
                    handle,
                    "link_document",
                    json!({"repositoryId": repository, "symbolId": link.symbol_id,
                        "documentIds": [id]}),
                )
                .await
                .map(|_| ()),
                Err(stop) => Err(stop),
            },
            None => Err(Stop::Failed(String::new())),
        };
        match attached {
            Ok(()) => linked.push(format!("{title} → {}", link.symbol)),
            Err(Stop::Unknown(reason)) => return Err(Stop::Unknown(reason)),
            Err(Stop::Failed(_)) => open.push(format!(
                "Linking {} to \"{}\" (symbolId {}) failed.",
                json!(link.file),
                link.symbol,
                link.symbol_id
            )),
        }
    }
    let _ = store.activity(
        run_id,
        handle.epoch,
        "documents.linked",
        "Dokument länkade till modellen",
        json!({"linked": linked, "open": open, "unlinked": plan.unlinked}),
    );
    let mut note = String::new();
    if !linked.is_empty() {
        note.push_str(&format!(
            "\nJAIne has linked these files, do not link them again: {}.",
            linked.join("; ")
        ));
    }
    if !open.is_empty() {
        note.push_str("\nJAIne, documents still open:\n- ");
        note.push_str(&open.join("\n- "));
    }
    Ok((linked.len(), note))
}
