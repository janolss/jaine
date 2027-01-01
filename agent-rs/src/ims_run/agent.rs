//! The run's agent: one general model loop that reads the mission, searches the sources,
//! uses modelM8 and reports through `ims_*` tools. JAIne supplies the versioned work
//! plan, persisted context, evidence tracking and the write gate.
//!
//! Nothing the agent says can change what the server knows to be true: a checkpoint is
//! verified only when a read followed the last write, a model is verified only when a
//! read returned its id, and approvals and machine verification are never agent events.

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Map, Value, json};

use super::budget::{self, Calibration};
use super::context::{self, Index, Marked, Method, Phase, clip};
use super::engine::{Job, Mode};
use super::gate::{self, Backend, Outcome, RunHandle};
use super::inference::{self, Failure, Policy};
use super::provision::{self, Provisioned};
use super::store::Store;
use super::toolset::{self, Toolset};
use super::{DecisionRequest, RunView, ToolClass};
use crate::provider::{LlmProvider, Message};

/// Rounds in a row without progress before a run stops and waits for the user: a guard against
/// a model that goes round in circles, not a limit on how large a job may be.
pub(crate) const MAX_ROUNDS: usize = 600;

/// Counts the rounds since the run last got further than it has been: one more document
/// inventoried or one more item of the work list done. Something redone does not count.
struct RoundLimit {
    best: usize,
    since: usize,
}

impl RoundLimit {
    fn reached(&mut self, round: usize, progress: usize) -> bool {
        if progress > self.best {
            self.best = progress;
            self.since = round;
        }
        round - self.since >= MAX_ROUNDS
    }
}

/// How far the run has got, in documents inventoried and items done.
fn progress_of(store: &Store, run_id: &str) -> usize {
    let done = store.work_items(run_id).map_or(0, |items| {
        items.iter().filter(|i| i.status == "done").count()
    });
    done + store.inventory(run_id).map_or(0, |sources| sources.len())
}
// Only choose a level the current model advertises. Never guess an unknown scale.
pub(super) fn next_effort(configured: Option<&str>, metadata: &Value) -> Option<String> {
    let levels = metadata["supportedReasoningEfforts"].as_array()?;
    let base = configured.or_else(|| metadata["defaultReasoningEffort"].as_str())?;
    let scale: &[&str] = if levels.iter().any(|v| v == "on") {
        &["off", "on"]
    } else {
        &["off", "none", "minimal", "low", "medium", "high", "xhigh"]
    };
    if !levels
        .iter()
        .all(|v| v.as_str().is_some_and(|s| scale.contains(&s)))
        || !levels.iter().any(|v| v == base)
    {
        return None;
    }
    let i = scale.iter().position(|v| *v == base)?;
    scale[i + 1..]
        .iter()
        .find(|level| levels.iter().any(|v| v.as_str() == Some(**level)))
        .map(|s| s.to_string())
}

/// Consecutive failures before a single retry at the next supported level.
const ESCALATE_AFTER_FAILURES: usize = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ToolRecovery {
    Normal,
    Redirected,
    Restarted,
}

/// Redirect after three redundant activation rounds or six status-only rounds.
const REDUNDANT_ROUNDS: usize = 3;
const IDLE_ROUNDS: usize = 6;
/// How many times in a row a call the model server could not read is given back to the model.
const MAX_MALFORMED_CALLS: usize = 3;
/// A tool not called for this many rounds loses its schema when the request does not fit.
const TOOL_KEPT_ROUNDS: usize = 25;
const MAX_NUDGES: usize = 3;
/// How much of a refusal is kept in the run's events.
const MAX_ERROR_TEXT: usize = 300;
const MAX_TOOL_TEXT: usize = 24 * 1024;
/// A page of a long result or artifact; with escaping it still fits in `MAX_TOOL_TEXT`.
const PAGE_CHARS: usize = 10_000;
/// The most of one repository fact a brief carries.
const FACT_BYTES: usize = 800;

/// What the source library gives the agent. B's adapter implements this; the mission
/// text is the whole assignment, never a split-up piece of it.
pub(crate) struct AgentContext {
    pub(crate) mission_text: String,
    pub(crate) manifest_summary: String,
    pub(crate) sources: Vec<super::inventory::SourceEntry>,
    /// Function schemas of the source tools (list, search, read), run without a write gate.
    pub(crate) tools: Vec<Value>,
}

pub(crate) trait Sources: Send + Sync {
    fn context(
        &self,
        data: &Path,
        project_id: &str,
        manifest_id: &str,
    ) -> Result<AgentContext, String>;
    fn call(
        &self,
        data: &Path,
        project_id: &str,
        manifest_id: &str,
        tool: &str,
        args: Map<String, Value>,
    ) -> Result<String, String>;
    fn inventory_read(
        &self,
        data: &Path,
        project: &str,
        manifest: &str,
        args: Map<String, Value>,
        _bytes: usize,
    ) -> Result<String, String> {
        self.call(data, project, manifest, "ims_source_read", args)
    }
    /// Whether the originals are the ones the manifest was made from.
    fn verify(&self, data: &Path, project_id: &str, manifest_id: &str) -> Result<(), String>;
    fn validate_refs(
        &self,
        _data: &Path,
        _project_id: &str,
        _manifest_id: &str,
        _refs: &[String],
    ) -> Result<(), String> {
        Ok(())
    }
    fn smoke_source_file(
        &self,
        _data: &Path,
        _project_id: &str,
        _manifest_id: &str,
        _source_id: &str,
        _relative_path: &str,
    ) -> Result<(String, String), String> {
        Err("Källfilens plats kan inte kontrolleras".into())
    }
    /// A readable original (id, path in the folder) the document smoke test can link.
    fn smoke_candidate(
        &self,
        _data: &Path,
        _project_id: &str,
        _manifest_id: &str,
    ) -> Option<(String, String)> {
        None
    }
}

/// Until the source adapter is connected, a run cannot start work.
pub(crate) struct NoSources;

impl Sources for NoSources {
    fn context(&self, _: &Path, _: &str, _: &str) -> Result<AgentContext, String> {
        Err("Källorna kan inte läsas.".into())
    }
    fn call(
        &self,
        _: &Path,
        _: &str,
        _: &str,
        _: &str,
        _: Map<String, Value>,
    ) -> Result<String, String> {
        Err("Källorna kan inte läsas.".into())
    }
    fn verify(&self, _: &Path, _: &str, _: &str) -> Result<(), String> {
        Err("Källtillgången är inte ansluten.".into())
    }
}

/// How many times a left-out result has been read in this process, this read included.
pub(super) fn count_read(run_id: &str, result_id: &str) -> usize {
    static READS: std::sync::Mutex<Vec<(String, String, usize)>> =
        std::sync::Mutex::new(Vec::new());
    let mut reads = READS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = reads
        .iter_mut()
        .find(|(r, i, _)| r == run_id && i == result_id)
    {
        entry.2 += 1;
        return entry.2;
    }
    reads.push((run_id.to_owned(), result_id.to_owned(), 1));
    1
}

fn run_tool_definitions() -> Vec<Value> {
    let f = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({"type": "function", "function": {
            "name": name, "description": description,
            "parameters": {"type": "object", "properties": properties, "required": required}
        }})
    };
    vec![
        f(
            "ims_report_step",
            "Report progress that the run state does not show already (short label, shown to the user). JAIne reports work item changes itself.",
            json!({"step": {"type": "string"}}),
            &["step"],
        ),
        f(
            "ims_save_artifact",
            "Save a versioned work result. Use name 'work-notes' for your own working memory. sourceRefs are the sourceId values of the source documents the content rests on, never artifact ids. With append, content is added to the end of the latest version.",
            json!({"name": {"type": "string"}, "kind": {"type": "string"}, "content": {"type": "string"}, "append": {"type": "boolean"},
                   "sourceRefs": {"type": "array", "items": {"type": "string"}}}),
            &["name", "kind", "content"],
        ),
        f(
            "ims_read_artifact",
            "Read an artifact by the name it was saved under (not its kind or id) and optional version, in pages. Pass nextOffset to read the next page.",
            json!({"name": {"type": "string"}, "version": {"type": "integer", "minimum": 1}, "offset": {"type": "integer", "minimum": 0}}),
            &["name"],
        ),
        f(
            "ims_record_plan_item",
            "Register the current artifact containing the evidence for a completed IMS plan item. Each item needs its own artifact. A newer artifact version makes the registration stale.",
            json!({"itemId": {"type": "string"}, "artifactId": {"type": "string"},
                   "changes": {"type": "array", "items": {"type": "object"}, "description": "Register only: corrections applied to the artifact before it is checked, {id, fields to replace}. Send only what is wrong instead of saving the register again."}}),
            &["itemId", "artifactId"],
        ),
        f(
            "ims_information_need",
            "Keep track of information the work needs but the sources may not give: a referenced document, a role, a responsibility. register when you find one; update when you have looked (status, reason, evidenceRefs); reopen when new material or a new reason makes another look worthwhile; list to see them all. A need you could not find is not_found for the scope you searched, and a non_blocking one does not stop the work. JAIne keeps them across context cuts and shows them in the brief; do not search again for a need that is not_found unless something has changed.",
            json!({"action": {"type": "string", "enum": ["register", "update", "reopen", "list"]},
                   "title": {"type": "string", "description": "What is needed, as the source names it. Identifies the need."},
                   "kind": {"type": "string", "enum": super::store::NEED_KINDS},
                   "status": {"type": "string", "enum": super::store::NEED_STATUSES},
                   "criticality": {"type": "string", "enum": ["blocking", "non_blocking"]},
                   "scopes": {"type": "array", "items": {"type": "string", "enum": ["run_sources", "repository_models", "repository_documents", "repository_directories", "previous_artifacts", "user_decisions", "methodology"]}, "description": "Where you looked."},
                   "reason": {"type": "string"},
                   "evidenceRefs": {"type": "array", "items": {"type": "string"}, "description": "sourceId values or result ids that show what you found."}}),
            &["action"],
        ),
        f(
            "ims_source_coverage",
            "List server counts and next unresolved documents. Exclude one unread superseded or archived document, or one template (read or not), with its sourceId and reason, or reopen it. Folder and file names are hints only.",
            json!({"action":{"type":"string","enum":["list","exclude","reopen"]},"sourceId":{"type":"string"},"reason":{"type":"string"}}),
            &["action"],
        ),
        f(
            "ims_flow_inventory",
            "Record the detail flows one source document describes, before the structure is decided. Read the whole document first. A detail flow has its own start and end and a sequence of steps; a section with its own steps, roles or result is its own flow, so one document often holds several. A practice that says in running text how something is done holds a flow too: the work it describes are the steps. For a document that describes no work (requirements or policy statements, a register) give noFlows instead. Leave archived or superseded documents and templates alone unless the register will cite them. After each new document JAIne supplies the next candidate and offset. Follow inventoryGuidance on each read. Do not fetch the source list again to find the next document.",
            json!({"sourceId": {"type": "string"},
                   "flows": {"type": "array", "items": {"type": "object", "properties": {
                       "id": {"type": "string", "description": "Short and unique in the run."}, "name": {"type": "string"},
                       "start": {"type": "string"}, "end": {"type": "string"},
                       "steps": {"type": "array", "items": {"type": "string"}},
                       "roles": {"type": "array", "items": {"type": "string"}},
                       "section": {"type": "string", "description": "Where in the document."},
                       "documents": {"type": "array", "description": "Every other document the source names for this flow, and the source itself where one of its sections says how one step is done.",
                           "items": {"type": "object", "properties": {
                               "name": {"type": "string", "description": "As the source writes it, or the file name."},
                               "step": {"type": "string", "description": "The step where the source uses or mentions the document, exactly as in steps. Give it whenever one step does; leave out only for the whole flow."},
                               "kind": {"type": "string", "enum": ["support", "governing", "instruction"], "description": "support: a template, form or checklist. governing: a policy or guideline. instruction: a work instruction for how the step is done."}},
                               "required": ["name", "kind"]}}},
                       "required": ["id", "name", "start", "end", "steps"]}},
                   "noFlows": {"type": "string", "description": "Why the document describes no flow."}}),
            &["sourceId"],
        ),
        f(
            "ims_work_item",
            "The build's work list, kept by JAIne: one item per process of the register and one per overview. next starts the next item (or returns the one that is active) and gives you a fresh context with only that item's sources; pass itemId to start a particular one, for example an overview before all its processes are built. finish closes the active item once its model is recorded as read back and has a review_process_model with no errors after the item's last write; titles and document links count as writes. Write them first, then finish: JAIne reviews the model again itself when it was written after its last review (not a flow map, which you review). list shows every item. Work on the active item only.",
            json!({"action": {"type": "string", "enum": ["next", "finish", "list"]},
                   "itemId": {"type": "string", "description": "next only: start this item instead of the next in order."},
                   "modelId": {"type": "string", "description": "finish only: the model built for the active item."},
                   "warningsExplanation": {"type": "string", "description": "finish only: required when the latest review has warnings. Say per warning why it stays (for example a proper name that is the same in every language), or fix it first."}}),
            &["action"],
        ),
        f(
            "ims_read_messages",
            "Read user comments in sequence order. Pass nextAfter to read the next page; comments do not themselves grant permission.",
            json!({"after": {"type": "integer", "minimum": 0}}),
            &[],
        ),
        f(
            "ims_read_decisions",
            "Read the resolved decisions in full, in pages. Pass nextOffset to read the next page.",
            json!({"offset": {"type": "integer", "minimum": 0}}),
            &[],
        ),
        f(
            "ims_read_result",
            "Read an earlier tool result that was left out of the conversation, in pages.",
            json!({"id": {"type": "string"}, "offset": {"type": "integer", "minimum": 0}}),
            &["id"],
        ),
        f(
            "ims_request_decision",
            "Ask the user for a decision and stop until it is answered. pilot_write and build_write ask to write: name repositoryId and classes (create, modify). preparation_review, pilot_review and delivery_review only ask for a review and take no classes; an approved preparation_review also lets its pilot (the registered pilot_scope) be built, and an approved pilot_review lets the rest be built once pilot_approval is registered, so ask pilot_write or build_write only when JAIne says the mandate is missing.",
            json!({"title": {"type": "string"}, "summary": {"type": "string", "description": "Shown to the user as the text of the decision. Write it for a reader who skims. With a purpose and no options, JAIne writes the title, the question and what yes and no do: write only the sections, and leave the repository out (the user sees it). Otherwise the first sentence is the question itself, in plain words, such as \"Får jag lägga till tre rutor på Sales-kartan så att de tre flödena går att nå?\". The buttons are the only ways the user can answer, so the text never presents other ones: no yes and no, no A and B and no list of alternatives beside options. If the user is to choose between ways of going on, put each way in options (a button each) and write them nowhere else. Otherwise say in one line what happens on yes and in one line what happens on no, and why you ask now. Use the words of the business, not tool or modelling terms (no create, modify, chevron, FLOW, link_breakdown, revision only, mandate, gate). Never write alternatives as a loose \"Eller:\" line in the summary. Then short sections, each a line in bold such as **Omfattning** followed by '- ' bullet points of one line each. No long paragraphs, no tables, no headings with #. Use real line breaks, never the two characters backslash and n. Write in the language of the assignment."},
                   "evidence": {"type": "array", "items": {"type": "string"}},
                   "purpose": {"type": "string", "enum": ["preparation_review", "pilot_write", "pilot_review", "build_write", "delivery_review"]},
                   "notDone": {"type": "string", "description": "Only when the user's last comment could not be carried out, wholly or in part: one plain sentence on what is not done and why. JAIne shows it first in the question."},
                   "repositoryId": {"type": "string"}, "area": {"type": "string"},
                   "languages": {"type": "array", "items": {"type": "string"}, "description": "All repository languages as codes like sv_SE and en_GB, the default first; each language with its own country (English is en_GB or en_US, never en_SE). Required for preparation_review and whenever a target repository is named; binding once approved."},
                   "kindChange": {"type": "object", "description": "Ask to change an overview on the work list between flow and grouping when the sources do not support its kind. Also how a level 1 detail flow that turns out to be several is split: kind is what it becomes and processes are the detail flows under it; ask before you create its model. JAIne changes the list when the user approves. A decision of its own: send no purpose, repositoryId or classes. The write mandate stays.",
                       "properties": {"itemId": {"type": "string"}, "kind": {"type": "string", "enum": ["flow", "grouping"]},
                           "processes": {"type": "array", "items": {"type": "object", "properties": {"id": {"type": "string"}, "name": {"type": "string"}}, "required": ["id", "name"]}}}, "required": ["itemId", "kind"]},
                   "newRepository": {"type": "object", "description": "Ask JAIne to create the target repository when it does not exist yet. JAIne creates it after approval. Send no repositoryId or classes; it may be part of the preparation_review.",
                       "properties": {"name": {"type": "string"}, "primaryLocale": {"type": "string", "description": "like sv_SE"}, "secondaryLocale": {"type": "string"}}, "required": ["name", "primaryLocale"]},
                   "classes": {"type": "array", "items": {"type": "string", "enum": ["create", "modify"]}},
                   "options": {"type": "array", "description": "Use when the user is to choose between two or more ways of going on (at most four). Each is a button with its own label. The first one is the way that needs the permissions asked for (classes); every other way is answered as 'do this instead' and grants nothing. Label: what the user chooses, in the words of the business, at most about eight words. consequence: one sentence on what happens. Leave options out for a plain yes or no.",
                       "items": {"type": "object", "properties": {"label": {"type": "string"}, "consequence": {"type": "string"}}, "required": ["label"]}}}),
            &["title", "summary"],
        ),
        f(
            "ims_record_model",
            "Record a model you built, so the user can follow it. The server marks it verified when a read returned its id.",
            json!({"modelId": {"type": "string"}, "title": {"type": "string"}}),
            &["modelId", "title"],
        ),
        f(
            "ims_save_checkpoint",
            "Save a checkpoint of the work so far (a point to branch from).",
            json!({"label": {"type": "string"}}),
            &["label"],
        ),
        f(
            "ims_resolve_write",
            "Reconciliation only: settle a write with unknown outcome after reading the repository. applied=true needs the modelId you found by reading.",
            json!({"opId": {"type": "string"}, "applied": {"type": "boolean"}, "modelId": {"type": "string"}, "evidence": {"type": "string"}}),
            &["opId", "applied", "evidence"],
        ),
        f(
            "ims_complete",
            "The assignment is done and verified. If the latest review_process_model of any model still reports errors, openFindings must explain each one (why it is correct or what is missing); otherwise fix them first.",
            json!({"summary": {"type": "string"},
                   "openFindings": {"type": "array", "items": {"type": "string"}}}),
            &["summary"],
        ),
        f(
            "ims_block",
            "You cannot go on. State what you tried and exactly what is needed.",
            json!({"reason": {"type": "string"}}),
            &["reason"],
        ),
    ]
}

const PILOT_LOCKED: &str = "the pilot was approved as it was then, and that approval stands: its evidence stays as approved. Do not save or record pilot_build again; later changes to the pilot model are part of the build and are reviewed like every other model.";
const REGISTER_LOCKED: &str = "after the pilot approval the register is not saved again. Correct it entry by entry: ims_record_plan_item with itemId \"register\", the artifactId it was recorded with and changes. JAIne keeps the change and lists it at the delivery; do not ask the user about it.";

#[derive(Debug, PartialEq)]
pub(crate) enum End {
    /// The run asked for a decision, completed or blocked itself.
    Settled,
    RestartBuild,
    Cancelled,
    Failed(String),
}

pub(crate) struct Drive<'a, P: LlmProvider, B: Backend> {
    pub(crate) provider: &'a P,
    pub(crate) backend: &'a B,
    pub(crate) store: &'a Arc<Store>,
    pub(crate) sources: &'a Arc<dyn Sources>,
    pub(crate) data: &'a Path,
    pub(crate) job: &'a Job,
    /// Function schemas of the modelM8 catalogue, before filtering.
    pub(crate) modelm8_tools: &'a Value,
    /// modelM8's own usage rules and method texts, passed on unchanged.
    pub(crate) method: Method,
    pub(crate) call_timeout: Duration,
    pub(crate) inference_policy: Policy,
}

/// A list of named things, such as languages or types, as names and ids only: the rest
/// of each entry fills the room and is cut off mid-way. Nothing for any other shape.
pub(super) fn names_and_ids(value: &Value) -> Option<String> {
    let entries = ["data", "documentTypes", "descriptionTypes"]
        .iter()
        .find_map(|key| value[*key].as_array())?;
    let named = entries
        .iter()
        .map(|entry| {
            let id = entry["uuid"].as_str()?;
            let mut names: Vec<&str> = entry["name"]
                .as_str()
                .or_else(|| entry["title"].as_str())
                .into_iter()
                .collect();
            if names.is_empty() {
                let titles = entry["titles"]
                    .as_object()
                    .into_iter()
                    .flat_map(|titles| titles.values());
                for title in titles.filter_map(|t| t["title"].as_str()) {
                    if !names.contains(&title) {
                        names.push(title);
                    }
                }
            }
            if names.is_empty() {
                return None;
            }
            let default = if entry["defaultLanguage"] == true {
                ", default"
            } else {
                ""
            };
            Some(format!("{} ({id}{default})", names.join(" / ")))
        })
        .collect::<Option<Vec<_>>>()?;
    let mut out = if named.is_empty() {
        "none".to_owned()
    } else {
        named.join("; ")
    };
    if let Some(total) = value["total"]
        .as_u64()
        .filter(|total| *total > entries.len() as u64)
    {
        out.push_str(&format!(
            "; {} of {total} shown, call the tool for the rest",
            entries.len()
        ));
    }
    Some(out)
}

/// The reads modelM8 says are worth doing about a repository for this phase's work,
/// done here so that the agent needs no rounds for them.
async fn repository_facts<P: LlmProvider, B: Backend>(
    d: &Drive<'_, P, B>,
    phase: Phase,
    repository: &str,
) -> String {
    let mut wanted: Vec<&str> = Vec::new();
    for activity in phase.activities() {
        let reads = d
            .method
            .index
            .as_ref()
            .and_then(|index| index.repository_reads.get(*activity));
        for tool in reads.into_iter().flatten() {
            if gate::classify(tool) == Some(ToolClass::Read) && !wanted.contains(&tool.as_str()) {
                wanted.push(tool);
            }
        }
    }
    let mut out = String::new();
    for tool in wanted {
        let read = tokio::time::timeout(
            d.call_timeout,
            d.backend.call(tool, json!({"repositoryId": repository})),
        );
        let result = tokio::select! {
            biased;
            () = d.job.cancel.cancelled() => break,
            result = read => result,
        };
        if let Ok(Ok(value)) = result {
            let shown = names_and_ids(&value).unwrap_or_else(|| value.to_string());
            out.push_str(&format!("{tool}: {}\n", clip(&shown, FACT_BYTES)));
        }
    }
    out
}

/// A conversation can only be continued when every tool call in it has its answer.
fn drop_unanswered(messages: &mut Vec<Message>) {
    if let Some(index) = messages.iter().rposition(|m| !m.tool_calls.is_empty()) {
        let answers = messages[index + 1..]
            .iter()
            .take_while(|m| m.role == "tool")
            .count();
        if answers < messages[index].tool_calls.len() {
            messages.truncate(index);
        }
    }
}

/// Each object a symbol search found: its title, and what it is called in other languages.
fn object_names(found: &Value) -> Vec<(String, Vec<String>)> {
    found["symbols"]
        .as_array()
        .or_else(|| found["data"]["symbols"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|symbol| {
            let name = symbol["title"].as_str()?.to_owned();
            let mut others: Vec<String> = symbol["titles"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(_, entry)| entry["title"].as_str())
                .filter(|title| !title.is_empty() && *title != name)
                .map(str::to_owned)
                .collect();
            others.sort();
            others.dedup();
            Some((name, others))
        })
        .collect()
}

/// The roles and systems the repository already has, for the model being built. A model reuses
/// an object only under its exact name, so the agent has to know the names.
async fn reusable_objects<P: LlmProvider, B: Backend>(
    d: &Drive<'_, P, B>,
    view: &RunView,
) -> Option<(&'static str, String)> {
    let repository = view.repository_id.as_deref()?;
    let item = d.store.active_work_item(&view.run_id).ok().flatten()?;
    let mut lines = String::new();
    for (kind, label) in [("ROLE", "Roles"), ("APPLICATION", "Systems")] {
        let args = json!({"repositoryId": repository, "objectType": kind, "maxResults": "500"});
        let read = d.backend.call("search_symbols", args);
        let Ok(Ok(found)) = tokio::time::timeout(d.call_timeout, read).await else {
            continue;
        };
        let names: Vec<String> = object_names(&super::delivery::parsed(found))
            .into_iter()
            .map(|(name, others)| match others.is_empty() {
                true => name,
                false => format!("{name} (= {})", others.join(" = ")),
            })
            .collect();
        if !names.is_empty() {
            lines.push_str(&format!("{label}: {}\n", names.join("; ")));
        }
    }
    // The register was written before the repository had objects: where a handover's object
    // exists by now, its name in the repository is the one that counts.
    if let Some(register) = context::register_value(d.store, view) {
        let register = super::handover_review::settled(d.store, view, register);
        let (taken, given) = super::chains::ends(&register, &item.id);
        if !taken.is_empty() || !given.is_empty() {
            let args = json!({"repositoryId": repository, "objectType": "BUSINESS_OBJECT", "maxResults": "500"});
            let read = d.backend.call("search_symbols", args);
            if let Ok(Ok(found)) = tokio::time::timeout(d.call_timeout, read).await {
                let names = object_names(&super::delivery::parsed(found));
                for registered in taken.iter().chain(&given) {
                    let wanted = registered.trim().to_lowercase();
                    // The register may name it in any of the repository's languages.
                    if let Some((name, _)) = names.iter().find(|(name, others)| {
                        std::iter::once(name)
                            .chain(others)
                            .any(|title| one_letter_apart(&title.to_lowercase(), &wanted))
                    }) {
                        lines.push_str(&format!(
                            "Handover object \"{registered}\" of this item exists as \"{name}\": write \"{name}\".\n"
                        ));
                    }
                }
            }
        }
    }
    (!lines.is_empty()).then(|| {
        (
            "existingObjects",
            format!(
                "# Objects already in the repository (kept by JAIne)\nEach object is stored once. Names in parentheses are the same object in another language. When the source means one of these, write its first name exactly as here, also when the source uses another word, the plural or another language for it. Give a new name only to something that is not in the list.\n{lines}"
            ),
        )
    })
}

/// Removes the models of steps that are being run again, after the user confirmed the list.
async fn remove_undone_models<P: LlmProvider, B: Backend>(
    d: &Drive<'_, P, B>,
    view: &RunView,
) -> Result<(), String> {
    let (store, run_id, epoch) = (d.store, d.job.run_id.as_str(), d.job.epoch);
    let models = store.pending_deletes(run_id).map_err(|e| e.to_string())?;
    let Some(repository) = view.repository_id.as_deref().filter(|_| !models.is_empty()) else {
        return Ok(());
    };
    let call = |tool: &'static str, args: Value| async move {
        match tokio::time::timeout(d.call_timeout, d.backend.call(tool, args)).await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(why)) => Err(format!("{why:?}")),
            Err(_) => Err("inget svar".to_owned()),
        }
    };
    // Without a lock modelM8 refuses the removal; with one already held this changes nothing.
    let _ = call("lock_write_repository", json!({"repositoryId": repository})).await;
    let total = models.len();
    for (at, (model, title)) in models.into_iter().enumerate() {
        let line = format!("Tar bort modeller som ska göras om ({} av {total})", at + 1);
        let _ = store.activity(run_id, epoch, "step.progress", &line, json!({}));
        let args = json!({"repositoryId": repository, "modelId": model});
        if let Err(why) = call("delete_model", args).await
            && !why.contains("404")
        {
            return Err(format!("Modellen \"{title}\" kunde inte tas bort: {why}"));
        }
        store.deleted(run_id, &model).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub(crate) async fn drive<P: LlmProvider, B: Backend>(d: Drive<'_, P, B>) -> End {
    let (store, run_id, epoch) = (d.store, d.job.run_id.as_str(), d.job.epoch);
    let Ok(Some(view)) = store.view(run_id) else {
        return End::Failed("run missing".into());
    };
    let load_context = tokio::task::spawn_blocking({
        let sources = d.sources.clone();
        let data = d.data.to_owned();
        let project_id = view.project_id.clone();
        let manifest_id = view.source_manifest_id.clone();
        let verify = d.job.mode == Mode::Reconcile;
        move || -> Result<AgentContext, String> {
            let context = sources.context(&data, &project_id, &manifest_id)?;
            if verify {
                sources
                    .verify(&data, &project_id, &manifest_id)
                    .map_err(|why| format!("Källorna har ändrats eller kan inte läsas: {why}"))?;
            }
            Ok(context)
        }
    });
    let context = tokio::select! {
        biased;
        () = d.job.cancel.cancelled() => return End::Cancelled,
        result = tokio::time::timeout(d.call_timeout, load_context) => result,
    };
    if let Err(why) = remove_undone_models(&d, &view).await {
        let _ = store.block(run_id, epoch, &why, json!({}));
        return End::Settled;
    }
    let ctx = match context {
        Ok(Ok(Ok(ctx))) => ctx,
        Ok(Ok(Err(why))) => {
            let _ = store.block(run_id, epoch, &why, json!({}));
            return End::Settled;
        }
        Ok(Err(_)) => return End::Failed("Källorna kunde inte läsas in.".into()),
        Err(_) => {
            return End::Failed("Inläsningen tog för lång tid.".into());
        }
    };
    if let Err(e) = store.remember_manifest(run_id, epoch, &ctx.sources) {
        return End::Failed(e.to_string());
    }
    // Nothing to settle: reconciling is only the check of sources and backend above.
    let mut mode = d.job.mode;
    let mut view = view;
    if mode == Mode::Reconcile && view.unresolved_operations.is_empty() {
        match store.finish_reconcile(run_id, epoch) {
            Ok(after) => {
                if after.state == super::RunState::WaitingForDecision {
                    return End::Settled;
                }
                view = after;
                mode = Mode::Continue;
            }
            Err(error) => return End::Failed(error.to_string()),
        }
    }
    let mut provisioned = None;
    match provision::carry_out(store, d.backend, run_id, epoch, d.call_timeout).await {
        Provisioned::Nothing => {}
        Provisioned::Continue(note) => {
            provisioned = Some(note);
            view = match store.view(run_id) {
                Ok(Some(view)) => view,
                _ => return End::Failed("Körningens sparade läge kunde inte läsas.".into()),
            };
        }
        Provisioned::Block(why) => {
            let _ = store.block(run_id, epoch, &why, json!({}));
            return End::Settled;
        }
    }
    // A user-selected new target must be free before any planning. Check again
    // when the decision is requested and immediately before creation.
    if mode != Mode::Reconcile
        && view.repository_id.is_none()
        && let Some(name) = &view.new_repository_name
    {
        let reason = match provision::named(d.backend, name, d.call_timeout).await {
            Ok(ids) if ids.is_empty() => None,
            Ok(_) => Some(format!(
                "Namnet ”{name}” är upptaget. Byt namn på det i 2c8 och välj Fortsätt, eller starta i nytt repo."
            )),
            Err(_) => Some(format!(
                "Kunde inte kontrollera om ”{name}” är ledigt. Välj Fortsätt."
            )),
        };
        if let Some(reason) = reason {
            let _ = store.block(run_id, epoch, &reason, json!({}));
            return End::Settled;
        }
    }
    // Nothing goes on in a repository that lacks what was decided.
    if mode != Mode::Reconcile
        && let Some(repository) = view.repository_id.as_deref()
    {
        if let Some(expected) = &view.approved_repository_name
            && let Err(why) =
                provision::verify_target(d.backend, repository, expected, d.call_timeout).await
        {
            let _ = store.block(run_id, epoch, &why, json!({}));
            return End::Settled;
        }
        let checked = match store.decided_languages(run_id) {
            Ok(decided) => {
                super::languages::verify(d.backend, repository, &decided, d.call_timeout).await
            }
            Err(error) => Err(error.to_string()),
        };
        if let Err(why) = checked {
            let _ = store.block(
                run_id,
                epoch,
                &format!("{why} Lägg till språken och välj Fortsätt."),
                json!({}),
            );
            return End::Settled;
        }
    }
    if mode != Mode::Reconcile {
        match pilot_setup(&d, &view).await {
            Setup::Nothing => {}
            Setup::Done(note) => {
                provisioned = Some(provisioned.map_or_else(
                    || note.clone(),
                    |earlier: String| format!("{earlier}\n{note}"),
                ));
                view = match store.view(run_id) {
                    Ok(Some(view)) => view,
                    _ => return End::Failed("Körningens sparade läge kunde inte läsas.".into()),
                };
            }
            Setup::Block(why) => {
                let _ = store.block(run_id, epoch, &why, json!({}));
                return End::Settled;
            }
        }
    }
    // Every source file becomes a document before anything links one, so that each gets its
    // type: a document used again keeps what it was made with. It waits for the pilot model,
    // since a new document type would ask for the smoke test again before it.
    if mode != Mode::Reconcile
        && view.instruction_version == "ims-plan-v3"
        && offered(&d, "link_document")
        && let Some(mandate) = view.mandate.as_ref()
        && matches!(
            store.pilot_to_set_up(run_id, &mandate.decision_id),
            Ok(None)
        )
    {
        let handle = RunHandle {
            store,
            backend: d.backend,
            run_id,
            epoch,
            call_timeout: d.call_timeout,
        };
        let lists = offered(&d, "create_document_list");
        match super::filing::register(&handle, &view, lists, &d.job.cancel).await {
            // The run goes on: the model is built, and links make their own documents.
            Ok(()) | Err(super::filing::Stop::Failed(_)) => {}
            Err(super::filing::Stop::Unknown(reason)) => {
                let _ = store.block(
                    run_id,
                    epoch,
                    &format!("Oklart om en ändring blev gjord ({reason}). Inga fler ändringar före kontroll."),
                    json!({}),
                );
                return End::Settled;
            }
        }
    }
    match super::delivery::build_start_map(&d, mode).await {
        Ok(false) => {}
        Ok(true) => {
            view = match store.view(run_id) {
                Ok(Some(view)) => view,
                _ => return End::Failed("Körningens sparade läge kunde inte läsas.".into()),
            };
        }
        Err(why) => {
            let _ = store.block(run_id, epoch, &why, json!({}));
            return End::Settled;
        }
    }
    let phase = Phase::of(store, &view);
    if view.mandate.is_some() && !d.backend.write_ready() {
        return End::RestartBuild;
    }
    let mut own = run_tool_definitions();
    if mode != Mode::Reconcile && store.detail_enabled(run_id).unwrap_or(false) {
        own.push(super::detail::tool());
        own.push(super::proposal_review::tool());
        own.push(super::proposal_review::draw_tool());
        own.push(super::identity::tool());
        own.push(super::handover_review::tool());
    }
    if ctx.sources.is_empty() || view.instruction_version != "ims-plan-v3" {
        own.retain(|t| t["function"]["name"] != "ims_source_coverage");
    }
    own.extend(ctx.tools.iter().cloned());
    let mut allowed = gate::exposed_schemas(d.modelm8_tools)
        .as_array()
        .cloned()
        .unwrap_or_default();
    if mode != Mode::Reconcile && store.detail_enabled(run_id).unwrap_or(false) {
        allowed.retain(|tool| {
            let name = tool["function"]["name"]
                .as_str()
                .or_else(|| tool["name"].as_str());
            !matches!(
                name,
                Some("propose_model_from_text" | "apply_model_proposal")
            )
        });
    }
    let earlier = store
        .active_tools(run_id, phase.as_str())
        .unwrap_or_default();
    let mut tools = Toolset::new(
        allowed,
        own,
        phase,
        mode,
        &earlier,
        toolset::full_catalogue()
            || (phase == Phase::Write { pilot: false }
                && store.detail_enabled(run_id).unwrap_or(false)),
    );
    let source_tool = |name: &str| ctx.tools.iter().any(|t| t["function"]["name"] == name);
    let piloted = context::pilot_approved(store, run_id);
    let (system, system_parts) =
        context::system_prompt(&d.method, &view.instruction_version, phase, piloted);
    let repository = match view.repository_id.as_deref() {
        Some(id) => repository_facts(&d, phase, id).await,
        None => String::new(),
    };
    context::seed_work(store, &view);
    let mut resumed = None;
    if mode != Mode::Reconcile && draft_missing(store, &view) {
        match draft_next(&d).await {
            Ok(result) => resumed = result.map(|r| r.to_string()),
            Err(_) if d.job.cancel.is_cancelled() => return End::Cancelled,
            Err(reason) if super::detail::invalid_graph(&reason) => return End::Failed(reason),
            Err(reason) => resumed = Some(json!({"ok":false,"error":reason}).to_string()),
        }
    }
    let mut brief = context::brief(store, &view, &ctx, mode, &repository);
    brief.extend(reusable_objects(&d, &view).await);
    let mut state = context::State::of(&view).with_next(context::next_decision(store, &view));
    // The same start as the last worker's: its conversation goes on instead of a new brief.
    let prefix = super::store::digest(&format!("{system}{}", tools.schemas()));
    let history = (d.job.mode == Mode::Continue)
        .then(|| store.transcript(run_id, &prefix).ok().flatten())
        .flatten()
        .and_then(|saved| serde_json::from_str::<Vec<Message>>(&saved).ok())
        .filter(|saved| saved.len() > 1);
    let continued = history.is_some();
    let mut pending_brief = Some(if continued {
        Value::Null
    } else {
        context::measures(&brief)
    });
    let mut messages = match history {
        Some(mut messages) => {
            drop_unanswered(&mut messages);
            let now: Vec<_> = brief
                .iter()
                .filter(|(part, _)| {
                    matches!(
                        *part,
                        "runState"
                            | "decidedLanguages"
                            | "repositoryContext"
                            | "userDecisions"
                            | "phaseInstructions"
                            | "nextSource"
                            | "nextDecision"
                    )
                })
                .cloned()
                .collect();
            messages.push(Message::new(
                "user",
                format!(
                    "Run state update (replaces earlier values):\n\n{}",
                    context::joined(&now)
                ),
            ));
            messages
        }
        None => vec![
            Message::new("system", system.clone()),
            Message::new("user", context::joined(&brief)),
        ],
    };
    if let Some(note) = provisioned {
        messages.push(Message::new(
            "user",
            format!("Run state update (replaces earlier values):\n{note}"),
        ));
    }
    if let Some(result) = resumed {
        messages.push(Message::new(
            "user",
            format!("The missing detail draft has been made and reviewed:\n{result}"),
        ));
    }
    let handle = RunHandle {
        store,
        backend: d.backend,
        run_id,
        epoch,
        call_timeout: d.call_timeout,
    };
    let mut reads_since_write = String::new();
    let mut wrote_since_read = false;
    let mut review_errors: std::collections::HashMap<String, i64> =
        std::collections::HashMap::new();
    // Proposals whose names broke the naming rules: they are not applied.
    let mut unchecked_proposals: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    // What each proposal holds, so that renamed names can be checked without proposing again.
    let mut proposals: std::collections::HashMap<String, Value> = std::collections::HashMap::new();
    let mut nudges = 0;
    let mut round = 0;
    let mut stage_shown = None;
    let mut reconcile_reads = 0;
    let mut warned = false;
    let mut last_reduction = None;
    let system_digest = super::store::digest(&messages[0].content);
    let mut previous_prefix: Vec<(String, usize)> = Vec::new();
    let mut last_refusal: Option<(String, String)> = None;
    let mut previous_tools: Option<String> = None;
    let previous_context = store.last_inference_context(run_id).ok().flatten();
    // The messages already written to the debug log, so each is written once.
    let mut logged: Vec<String> = Vec::new();
    // Tool calls that failed one after another; a build that keeps failing gets more reasoning.
    let mut failed_streak = 0;
    // A work item may need to read a source already inventoried in an earlier context.
    // Remember successful reads even when the budget later trims their text.
    let mut read_sources: std::collections::HashSet<String> = messages
        .iter()
        .filter(|m| m.tool_name.as_deref() == Some("ims_source_read"))
        .filter_map(|m| serde_json::from_str::<Value>(&m.content).ok())
        .filter_map(|page| page["sourceId"].as_str().map(str::to_owned))
        .collect();
    let mut idle_streak = 0;
    let mut redundant_rounds = 0;
    let mut recovery = ToolRecovery::Normal;
    let mut recovery_attempted = false;
    let mut direct_call_failed = false;
    let mut failure_attempted = false;
    let mut direct_tools = Vec::<String>::new();
    // Calls in a row that the model server could not read.
    let mut malformed_calls = 0;
    let mut used_at: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut effort: Option<Option<String>> = None;
    let mut metadata: Option<(String, Value)> = None;
    let mut model_in_use: Option<String> = None;
    let mut limit = RoundLimit {
        best: progress_of(store, run_id),
        since: 0,
    };
    'rounds: while !limit.reached(round, progress_of(store, run_id)) {
        round += 1;
        // Only when it changes, so that a step the model reports stays until then.
        let stage = store.stage(run_id);
        if stage != stage_shown {
            if let Some(line) = &stage {
                let _ = store.activity(run_id, epoch, "step.progress", line, json!({}));
            }
            stage_shown = stage;
        }
        if d.job.cancel.is_cancelled() {
            return End::Cancelled;
        }
        let current = match store.view(run_id) {
            Ok(Some(view)) => view,
            _ => return End::Failed("Körningens sparade läge kunde inte läsas.".into()),
        };
        if current.instruction_version == "ims-plan-v3"
            && current.state == super::RunState::Running
            && phase != Phase::of(store, &current)
            && current.mandate.is_some()
        {
            return End::RestartBuild;
        }
        if mode == Mode::Reconcile && current.state == super::RunState::Running {
            mode = Mode::Continue;
        }
        if idle_streak >= IDLE_ROUNDS
            || redundant_rounds >= REDUNDANT_ROUNDS
            // A repeated administrative round ignores the redirect. Give real calls
            // the normal retry budget so the model can correct invalid arguments.
            || (recovery == ToolRecovery::Redirected && idle_streak > 0 && !direct_call_failed)
        {
            let details = json!({"rounds":idle_streak,"tools":direct_tools});
            if recovery == ToolRecovery::Restarted {
                let why = if direct_call_failed {
                    "AI-modellen misslyckades med verktygen sex gånger. Se loggen.".to_owned()
                } else if direct_tools.is_empty() {
                    "AI-modellen rapporterar bara och arbetar inte.".to_owned()
                } else {
                    format!(
                        "AI-modellen försöker slå på verktyg som redan är på ({}).",
                        direct_tools.join(", ")
                    )
                };
                let _ = store.block(run_id, epoch, &why, details);
                return End::Settled;
            }
            let mut instruction = String::from(
                "You have only loaded tools and reported steps. Reporting and activation are paused until a working tool succeeds. Call the working tool directly with its required arguments.",
            );
            if !direct_tools.is_empty() {
                instruction.push_str(&format!(" Already available: {}.", direct_tools.join(", ")));
            }
            if recovery == ToolRecovery::Normal {
                recovery = ToolRecovery::Redirected;
                recovery_attempted = false;
                instruction.push_str(
                    " Use the results already in this conversation. Do not repeat writes.",
                );
                messages.push(Message::new("user", instruction));
                let _ = store.activity(
                    run_id,
                    epoch,
                    "tools.redirect",
                    "AI-modellen ombads använda verktygen direkt.",
                    details,
                );
            } else {
                recovery = ToolRecovery::Restarted;
                if mode == Mode::Fresh {
                    mode = Mode::Continue;
                }
                let mut brief = context::brief(store, &current, &ctx, mode, &repository);
                brief.extend(reusable_objects(&d, &current).await);
                pending_brief = Some(context::measures(&brief));
                let text = format!(
                    "{}\n\n{instruction} Resume from this saved state. Do not repeat writes. Check recent results first if needed.",
                    context::joined(&brief)
                );
                read_sources.clear();
                messages = vec![
                    Message::new("system", system.clone()),
                    Message::new("user", text),
                ];
                state =
                    context::State::of(&current).with_next(context::next_decision(store, &current));
                let _ = store.activity(
                    run_id,
                    epoch,
                    "tools.recovery",
                    "Avbrutet. Fortsätter från sparat läge.",
                    details,
                );
            }
            direct_call_failed = false;
            idle_streak = 0;
            redundant_rounds = 0;
        }
        let recovering = recovery != ToolRecovery::Normal;
        let role = context::reasoning_role(store, &current);
        // The model the run was started with is the one in use until the user picks another.
        let in_use = model_in_use.get_or_insert_with(|| current.agent.model.clone());
        if *in_use != current.agent.model {
            if d.provider.set_model(&current.agent.model) {
                let _ = store.activity(
                    run_id,
                    epoch,
                    "model.switched",
                    "Modellen byttes",
                    json!({"from": *in_use, "to": current.agent.model}),
                );
                *in_use = current.agent.model.clone();
            } else {
                return End::Failed("Leverantören kan inte byta AI-modell under körningen.".into());
            }
        }
        let configured = current.agent.effort_for(role);
        let retry = (recovering && idle_streak == 0 && !recovery_attempted)
            || (matches!(role, "build" | "wrapup")
                && failed_streak >= ESCALATE_AFTER_FAILURES
                && !failure_attempted);
        if (configured.is_some() || retry) && metadata.as_ref().is_none_or(|(id, _)| id != in_use) {
            let meta = tokio::select! {
                biased;
                ()=d.job.cancel.cancelled()=>return End::Cancelled,
                result=tokio::time::timeout(Duration::from_secs(3),d.provider.reasoning_metadata(in_use))=>result.unwrap_or(Value::Null),
            };
            metadata = Some((in_use.clone(), meta));
        }
        let meta = metadata
            .as_ref()
            .filter(|(id, _)| id == in_use)
            .map_or(&Value::Null, |(_, v)| v);
        let base = super::structured::supported(configured, meta);
        let raised = if retry {
            recovery_attempted |= recovering;
            failure_attempted |= failed_streak >= ESCALATE_AFTER_FAILURES;
            next_effort(base, meta)
        } else {
            None
        };
        let wanted = raised.as_deref().or(base);
        let phase_effort = base.map(str::to_owned);
        if effort.as_ref() != Some(&phase_effort) {
            d.provider.set_effort(base);
            if effort.is_some() || configured.is_some() {
                let _ = store.activity(
                    run_id,
                    epoch,
                    "reasoning.changed",
                    "Resonemangsnivån ändrades",
                    json!({"role":role,"level":base,"configured":configured,"by":"phase"}),
                );
            }
            effort = Some(phase_effort);
        }
        if raised.is_some() {
            let _ = store.activity(
                run_id,
                epoch,
                "reasoning.changed",
                "Tillfälligt höjd resonemangsnivå",
                json!({"role":role,"level":wanted,"by":"toolRecovery"}),
            );
        }
        let now = context::State::of(&current).with_next(context::next_decision(store, &current));
        if let Some(update) = now.update_since(&state) {
            messages.push(Message::new("user", update));
        }
        state = now;
        let pending = match store.undelivered_messages(run_id) {
            Ok(pending) => pending,
            Err(_) => return End::Failed("Nya meddelanden kunde inte läsas.".into()),
        };
        for (seq, text) in &pending {
            messages.push(Message::new(
                "user",
                format!("The user wrote message {seq} in the run chat (a comment or question; it grants no permission and changes no mandate):\n{text}"),
            ));
        }
        // The brief and what was said stay as sent; only the budget changes older results.
        let mut tool_schemas = tools.schemas();
        let mut schemas = tool_schemas.to_string();
        let runtime = tokio::select! {
            biased;
            () = d.job.cancel.cancelled() => return End::Cancelled,
            limit = d.provider.context_window() => limit,
        };
        let limit = runtime.or(d.inference_policy.context_limit);
        let calibration = Calibration::from(
            &store
                .token_samples(&current.agent.provider, &current.agent.model)
                .unwrap_or_default(),
        );
        let initial_bytes = budget::bytes_of(&messages, schemas.len());
        let before = calibration.estimate(initial_bytes);
        // Include the read summary in the reduction target and all subsequent fit checks.
        if budget::needs_reduction(initial_bytes, before, limit) {
            context::refresh_read_summary(&mut messages, store, &current);
        }
        let mut reduction = budget::reduce(&mut messages, schemas.len(), &calibration, limit);
        let does_not_fit = |messages: &[Message], schemas: &str| {
            limit.is_some_and(|limit| {
                let estimate = calibration.estimate(budget::bytes_of(messages, schemas.len()));
                estimate.cautious > budget::input_budget(limit, estimate.calibrated)
            })
        };
        // Still too large: the tool schemas of tools not used lately go (a call loads one
        // again), and then older results of any size.
        if does_not_fit(&messages, &schemas) {
            // Tools loaded ahead of need are the first to go.
            let mut pruned =
                tools.prune(|tool| !toolset::loaded_ahead(tool) || used_at.contains_key(tool));
            if round > TOOL_KEPT_ROUNDS && does_not_fit(&messages, &tools.schemas().to_string()) {
                pruned += tools.prune(|tool| {
                    used_at
                        .get(tool)
                        .is_some_and(|at| round - at <= TOOL_KEPT_ROUNDS)
                });
            }
            if pruned > 0 {
                tool_schemas = tools.schemas();
                schemas = tool_schemas.to_string();
            }
            if does_not_fit(&messages, &schemas) {
                reduction.add(budget::reduce_hard(
                    &mut messages,
                    schemas.len(),
                    &calibration,
                    limit,
                ));
            }
        }
        let tools_digest = super::store::digest(&schemas);
        let tool_count = tool_schemas.as_array().map_or(0, Vec::len);
        for result in &reduction.moved {
            if store
                .keep_result(run_id, &result.id, &result.tool, &result.content)
                .is_err()
            {
                return End::Failed("Ett resultat kunde inte sparas.".into());
            }
        }
        let compacted = !reduction.moved.is_empty();
        let mut context = inference::composition(
            &messages,
            tool_count,
            schemas.len(),
            d.inference_policy.context_limit,
        );
        let bytes = budget::bytes_of(&messages, schemas.len());
        let estimate = calibration.estimate(bytes);
        context["reasoningRole"] = json!(role);
        context["configuredEffort"] = json!(configured);
        context["requestedEffort"] = json!(wanted);
        context["task"] = json!(if raised.is_some() {
            "toolRecovery"
        } else {
            "agentLoop"
        });
        context["requestBytes"] = json!(bytes);
        context["estimatedInputTokens"] = json!(estimate.likely);
        context["tokenEstimateMethod"] = json!(if estimate.calibrated {
            "calibratedOnEarlierRequests"
        } else {
            "bytesPerTokenRuleOfThumb"
        });
        context["budget"] = budget::report(estimate, limit);
        context["phase"] = json!(phase.as_str());
        context["systemDigest"] = json!(system_digest);
        context["toolDigest"] = json!(tools_digest);
        let changed = |key: &str, digest: &str| {
            if round > 1 {
                Some(false)
            } else {
                previous_context
                    .as_ref()
                    .and_then(|context| context[key].as_str())
                    .map(|previous| previous != digest)
            }
        };
        context["systemChanged"] = json!(changed("systemDigest", &system_digest));
        context["toolsChanged"] = match &previous_tools {
            Some(previous) => json!(*previous != tools_digest),
            None => json!(changed("toolDigest", &tools_digest)),
        };
        let chunks: Vec<_> = messages
            .iter()
            .map(|message| {
                let text = serde_json::to_string(message).unwrap_or_default();
                (super::store::digest(&text), text.len())
            })
            .collect();
        context["commonMessageBytes"] = json!(
            chunks
                .iter()
                .zip(&previous_prefix)
                .take_while(|(a, b)| a == b)
                .map(|(a, _)| a.1)
                .sum::<usize>()
        );
        previous_prefix = chunks;
        previous_tools = Some(tools_digest);
        context["systemPromptBytes"] = json!(messages[0].content.len());
        context["userPromptBytes"] = json!(ctx.mission_text.len());
        context["compacted"] = json!(compacted);
        context["movedResults"] = json!(reduction.results);
        if compacted {
            context["reduction"] = json!({
                "tokensBefore": before.cautious, "tokensAfter": estimate.cautious,
                "results": reduction.results, "reasoning": reduction.reasoning, "arguments": reduction.arguments,
                "callsSincePrevious": last_reduction.map(|previous| round - previous),
            });
            last_reduction = Some(round);
        }
        if round == 1 {
            context["systemParts"] = system_parts.clone();
        }
        if let Some(parts) = pending_brief.take() {
            context["briefParts"] = parts;
        }
        context["workerContextReason"] = json!((round == 1).then_some(match d.job.mode {
            Mode::Fresh => "newRun",
            Mode::Continue if continued => "continuedConversation",
            Mode::Continue => "continuation",
            Mode::Reconcile => "resumeAndReconcile",
        }));
        // Said once for each worker; the request is sent either way.
        let over = context["budget"]["overBudget"].as_bool() == Some(true);
        if !warned && (over || limit.is_none()) {
            warned = true;
            let message = match limit {
                Some(limit) => format!(
                    "Anropet blir ca {} tokens och ryms inte i gränsen {limit} med {} för svaret.",
                    estimate.cautious,
                    budget::REPLY_TOKENS
                ),
                None => "Leverantören anger ingen kontextgräns.".to_owned(),
            };
            let _ = store.activity(
                run_id,
                epoch,
                "context.warning",
                &message,
                context["budget"].clone(),
            );
        }
        if crate::debuglog::enabled() {
            log_request(run_id, epoch, round, &messages, &tool_schemas, &mut logged);
        }
        let deadline = tokio::time::Instant::now() + d.inference_policy.total(d.provider);
        let mut attempt = 1;
        let (assistant, trace) = loop {
            let request = inference::Attempt {
                job: d.job,
                policy: d.inference_policy,
                deadline,
                iteration: round,
                number: attempt,
                phase: current.step.as_deref(),
                agent: &current.agent,
                context: &context,
            };
            let reply = {
                let _restore = raised
                    .as_deref()
                    .map(|level| super::structured::Temporary::new(d.provider, base, level));
                request.ask(d.provider, &messages, &tool_schemas).await
            };
            match reply {
                Ok(result) => break result,
                Err(Failure::Cancelled) => return End::Cancelled,
                Err(error) => {
                    let why = error.description();
                    // The model wrote a tool call the server could not read. Nothing was done; tell
                    // the model and let it write the call again, a few times before giving up.
                    if error.malformed_call() && malformed_calls < MAX_MALFORMED_CALLS {
                        malformed_calls += 1;
                        let said = match &error {
                            Failure::Provider(provider_error) => {
                                crate::provider::ProviderError::detail(provider_error)
                                    .unwrap_or_default()
                            }
                            _ => String::new(),
                        };
                        let _ = store.report_progress(
                            run_id,
                            epoch,
                            "AI-modellens verktygsanrop kunde inte läsas. Ber om nytt.",
                        );
                        messages.push(Message::new("user", format!(
                            "Your last tool call could not be read by the model server, so nothing was done ({}). Write the call again as valid JSON arguments: quote every string the same way, close every array and object, and save a long text in parts with append.",
                            clip(&said, 200)
                        )));
                        continue 'rounds;
                    }
                    let retry_at = tokio::time::Instant::now() + Duration::from_secs(2);
                    if attempt >= 2 || !error.retryable() || retry_at >= deadline {
                        let _ = store.block(run_id, epoch, &why, json!({"iteration": round}));
                        return End::Settled;
                    }
                    let _ = store.report_progress(run_id, epoch, &format!("{why} Försöker igen."));
                    tokio::select! {
                        biased;
                        () = d.job.cancel.cancelled() => return End::Cancelled,
                        () = tokio::time::sleep_until(retry_at) => {}
                    }
                    attempt += 1;
                    context["systemChanged"] = json!(false);
                    context["toolsChanged"] = json!(false);
                    context["compacted"] = json!(false);
                    context["movedResults"] = json!(0);
                    if let Some(context) = context.as_object_mut() {
                        context.remove("reduction");
                    }
                    context["workerContextReason"] = Value::Null;
                }
            }
        };
        malformed_calls = 0;
        if let Some((seq, _)) = pending.last()
            && store.acknowledge_messages(run_id, epoch, *seq).is_err()
        {
            return End::Failed("Kunde inte notera att meddelandena lästs.".into());
        }
        if crate::debuglog::enabled() {
            crate::debuglog::log(
                "ims.reply",
                json!({"runId": run_id, "epoch": epoch, "iteration": round, "message": &assistant}),
            );
            logged.push(serde_json::to_string(&assistant).unwrap_or_default());
        }
        let calls = assistant.tool_calls.clone();
        let reply = assistant.content.trim().to_owned();
        messages.push(assistant);
        if calls.is_empty() {
            nudges += 1;
            if nudges > MAX_NUDGES {
                let step = store
                    .view(run_id)
                    .ok()
                    .flatten()
                    .and_then(|view| view.step)
                    .map(|step| format!(" vid steget ”{}”", clip(&step, 120)))
                    .unwrap_or_default();
                let why = if trace.truncated() {
                    format!(
                        "AI-modellen nådde gränsen för svarslängd {} gånger i rad utan att anropa något verktyg{step}. Den resonerar för länge i stället för att svara. Välj Fortsätt för ett nytt försök. Hjälper det inte: sänk resonemangsnivån för fasen, eller stoppa och starta om körningen.",
                        MAX_NUDGES + 1
                    )
                } else {
                    format!(
                        "AI-modellen svarade {} gånger i rad utan text eller verktygsanrop{step}. Välj Fortsätt för ett nytt försök.",
                        MAX_NUDGES + 1
                    )
                };
                let _ = store.block(
                    run_id,
                    epoch,
                    &why,
                    json!({"lastReply": clip(&reply, 500), "cutOffAtLengthLimit": trace.truncated(), "repliesInARow": MAX_NUDGES + 1}),
                );
                return End::Settled;
            }
            if trace.truncated() && super::names::release(store, run_id, epoch) {
                messages.push(Message::new("user", "Your reply was cut off at the length limit before it did anything. The naming rules no longer stop this work item: stop renaming, and apply your latest proposal (apply_model_proposal) or repeat the write as it stands now. The user checks the names at review."));
                continue;
            }
            messages.push(Message::new("user", if trace.truncated() {
                "Your reply was cut off at the length limit before it did anything. Stop weighing alternatives: take the best one you have and call the tool now, its checks will judge it. If a name keeps failing, do not try other forms of the same word: a participle of the activity's verb is a status echo in every form, so name the result as a noun (a plan, report, decision, list or basis) or change the wording of the activity. Note open doubts in work-notes. A large artifact does not fit in one reply: save it in parts of at most 8000 characters, the first without append and the later ones with append=true. The parts are joined exactly as sent, so one JSON object may be split between two entries of a list: the first part opens it, a later part goes on with the comma and the last part closes it."
            } else {
                "Continue the work with tools, or finish with ims_complete, ims_request_decision or ims_block."
            }));
            continue;
        }
        nudges = 0;
        let administrative = calls.iter().all(|call| {
            matches!(
                call.function.name.as_str(),
                toolset::ACTIVATE | "ims_report_step"
            )
        });
        let mut read_this_round = std::collections::HashSet::new();
        let mut loaded_new = false;
        let mut redundant = false;
        let mut did_work = false;
        // The call that asks for a fresh context, and what every other call of the answer got.
        let mut restart: Option<(String, String)> = None;
        let mut others: Vec<String> = Vec::new();
        let single_call = calls.len() == 1;
        for call in calls {
            // The review JAIne ran for a finish call, shown if the call is refused.
            let mut finish_review = None;
            // A call that was sent is always awaited; only between calls may the run end.
            if d.job.cancel.is_cancelled() {
                return End::Cancelled;
            }
            if store.current_epoch(run_id).ok() != Some(epoch) {
                return End::Cancelled;
            }
            let tool_trace = trace.tool();
            let name = call.function.name.clone();
            used_at.insert(name.clone(), round);
            let listed = tools.is_known(&name)
                || toolset::MANAGED.contains(&name.as_str())
                || tool_schemas.as_array().is_some_and(|tools| {
                    tools
                        .iter()
                        .any(|tool| tool["function"]["name"] == name.as_str())
                });
            let label = if listed {
                name.as_str()
            } else {
                "Okänt verktyg"
            };
            let activity = |kind, mut data: Value| {
                data["toolName"] = json!(listed.then_some(name.as_str()));
                tool_trace.attach(&mut data);
                let _ = store.activity(run_id, epoch, kind, label, data);
            };
            let tool_error = |reason: &str, why: &str| {
                activity(
                    "tool.completed",
                    json!({"ok": false, "errorKind": reason, "error": clip(why, MAX_ERROR_TEXT)}),
                );
            };
            activity("tool.started", json!({}));
            if crate::debuglog::enabled() {
                crate::debuglog::log(
                    "ims.tool.call",
                    json!({"runId": run_id, "epoch": epoch, "iteration": round, "tool": &name, "args": &call.function.arguments}),
                );
            }
            let mut args = match call.arguments() {
                Ok(args) => args,
                Err(error) => {
                    tool_error("invalidArguments", &error.to_string());
                    let mut message =
                        Message::new("tool", json!({"error": error.to_string()}).to_string());
                    message.tool_name = Some(name);
                    messages.push(message);
                    continue;
                }
            };
            let reviewed_model = args
                .get("modelId")
                .and_then(Value::as_str)
                .map(str::to_owned);
            if args.values().any(budget::repeats_placeholder) {
                let why = "an argument holds the line JAIne puts where older text was taken out. Nothing was done. Write the content itself; read a saved artifact with ims_read_artifact.";
                tool_error("placeholderArgument", why);
                let mut message = Message::new("tool", json!({"error": why}).to_string());
                message.tool_name = Some(name);
                messages.push(message);
                continue;
            }
            if name == "ims_source_read"
                && let Some(id) = args.get("sourceId").and_then(Value::as_str)
            {
                read_this_round.insert(id.to_owned());
            }
            if name == "ims_flow_inventory"
                && args
                    .get("sourceId")
                    .and_then(Value::as_str)
                    .is_some_and(|id| read_this_round.contains(id))
            {
                let why = "Inspect the source text returned in this round before recording its inventory.";
                tool_error("unseenSource", why);
                let mut message = Message::new("tool", json!({"error":why}).to_string());
                message.tool_name = Some(name);
                messages.push(message);
                continue;
            }
            if recovering && matches!(name.as_str(), toolset::ACTIVATE | "ims_report_step") {
                let why = "Call the working tool directly. Reporting and activation are paused during recovery.";
                tool_error("toolLoop", why);
                let mut message = Message::new("tool", json!({"error":why}).to_string());
                message.tool_name = Some(name);
                messages.push(message);
                continue;
            }
            if name == toolset::ACTIVATE {
                let wanted: Vec<&str> = args
                    .get("names")
                    .and_then(Value::as_array)
                    .map(|v| v.iter().filter_map(Value::as_str).collect())
                    .unwrap_or_default();
                let (known, unknown): (Vec<&str>, Vec<&str>) =
                    wanted.into_iter().partition(|tool| tools.is_known(tool));
                // A tool that writes is of no use before there is a mandate to write.
                let (later, known): (Vec<&str>, Vec<&str>) = known.into_iter().partition(|tool| {
                    current.mandate.is_none() && gate::classify(tool) != Some(ToolClass::Read)
                });
                let mut loaded = Vec::new();
                let mut already = Vec::new();
                for tool in known {
                    if loaded.contains(&tool) || already.contains(&tool) {
                        continue;
                    }
                    if tools.is_active(tool) {
                        already.push(tool);
                        if !direct_tools.iter().any(|name| name == tool) {
                            direct_tools.push(tool.to_owned());
                        }
                        used_at.insert(tool.to_owned(), round);
                        continue;
                    }
                    if tools.activate(tool) {
                        if store.add_tool(run_id, phase.as_str(), tool).is_err() {
                            return End::Failed("De valda verktygen kunde inte sparas.".into());
                        }
                        loaded.push(tool);
                    }
                }
                loaded_new |= !loaded.is_empty();
                redundant |= !already.is_empty();
                activity(
                    "tool.completed",
                    json!({"ok": !loaded.is_empty() || !later.is_empty() || !already.is_empty(), "loaded":loaded, "alreadyLoaded":already}),
                );
                let mut answer = json!({"loaded": loaded, "notAvailable": unknown});
                if !already.is_empty() {
                    answer["alreadyLoaded"] = json!(already);
                    answer["note"] = json!(
                        "The tools in alreadyLoaded were in your tool list before this call. Call them directly; loading them again does nothing."
                    );
                }
                if !later.is_empty() {
                    answer["needsWriteMandate"] = json!(later);
                    answer["note"] =
                        json!("These write; they are loaded once a write decision is approved.");
                }
                let mut message = Message::new("tool", answer.to_string());
                message.tool_name = Some(name);
                messages.push(message);
                continue;
            }
            // Without a mandate the gate refuses a write; loading its schema would not help.
            if tools.is_known(&name)
                && !tools.is_active(&name)
                && (current.mandate.is_some() || gate::classify(&name) == Some(ToolClass::Read))
            {
                tools.activate(&name);
                if store.add_tool(run_id, phase.as_str(), &name).is_err() {
                    return End::Failed("De valda verktygen kunde inte sparas.".into());
                }
                // A read is harmless to run at once. A write is not sent on guessed arguments.
                if gate::classify(&name) != Some(ToolClass::Read) {
                    let why = format!(
                        "{name} was not loaded; it is now. Nothing was changed. Call it again following its schema."
                    );
                    tool_error("toolNotLoaded", &why);
                    let mut message = Message::new("tool", json!({"error": why}).to_string());
                    message.tool_name = Some(name);
                    messages.push(message);
                    continue;
                }
            }
            if name == "create_process_model"
                && view.instruction_version == "ims-plan-v3"
                && !matches!(store.pilot_model_exists(run_id), Ok(true))
            {
                let valid = match store.latest_smoke_source(run_id) {
                    Ok(Some((source_id, relative, expected))) => {
                        checked_smoke_source(&d, &view, source_id, relative)
                            .await
                            .is_ok_and(|(_, digest)| digest == expected)
                    }
                    _ => false,
                };
                if !valid {
                    let why = "Dokumenttestets källfil har ändrats eller saknas. Testet görs om.";
                    tool_error("smokeSourceCheckFailed", why);
                    let mut message = Message::new("tool", json!({"error": why}).to_string());
                    message.tool_name = Some(name);
                    messages.push(message);
                    continue;
                }
            }
            if name == "run_ims_document_smoke" {
                let source_id = args
                    .get("sourceId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let relative = args
                    .get("relativePath")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                match checked_smoke_source(&d, &view, source_id, relative).await {
                    Ok((path, digest)) => {
                        args.insert("expectedSourceFile".into(), json!(path));
                        args.insert("expectedSourceSha256".into(), json!(digest));
                        args.insert("probeId".into(), json!(uuid::Uuid::new_v4().to_string()));
                    }
                    Err(why) => {
                        tool_error("smokeSourceCheckFailed", &why);
                        let mut message = Message::new("tool", json!({"error": why}).to_string());
                        message.tool_name = Some(name);
                        messages.push(message);
                        continue;
                    }
                }
            }
            let mut settled = false;
            // A search that found nothing, made again against the same sources, says the same.
            let search_query = args
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let repeated: Option<String> = if name == "ims_source_search" {
                let query = search_query.as_str();
                store.earlier_search(run_id, query, &view.source_manifest_id).ok().flatten().filter(|found| *found == 0).and_then(|_| {
                    store.note_search(run_id, query, &view.source_manifest_id, 0).ok()?;
                    let _ = store.activity(run_id, epoch, "search.reused", "Upprepad sökning; förra svaret används", json!({"previousMatches": 0, "sourceRegistryChanged": false, "queryChars": query.chars().count()}));
                    Some(json!({"status": "already_investigated", "query": query, "previousMatches": 0, "sourceRegistryChanged": false,
                        "note": "The same search of the same sources found nothing before. Record it with ims_information_need (not_found, run_sources) and go on, or search for something different."}).to_string())
                })
            } else {
                None
            };
            // Without the root model the run of the coverage check is not kept for the delivery.
            let coverage_unrecorded = name == "verify_process_coverage"
                && view.instruction_version == "ims-plan-v3"
                && (args.get("rootModelId").and_then(Value::as_str).is_none()
                    || args.get("repositoryId").and_then(Value::as_str)
                        != view.repository_id.as_deref());
            let guide_inventory = name == "ims_source_read"
                && mode != Mode::Reconcile
                && context::inventory_stage(&current);
            let text: String = if let Some(text) = repeated.clone() {
                text
            } else if source_tool(&name) {
                if name == "ims_source_read"
                    && !args.contains_key("offset")
                    && let Some(id) = args.get("sourceId").and_then(Value::as_str)
                {
                    if guide_inventory {
                        if let Ok(progress) = store.source_progress(run_id, id) {
                            args.insert(
                                "offset".into(),
                                json!(if progress.complete { 0 } else { progress.upto }),
                            );
                        }
                    } else if !read_sources.contains(id) {
                        args.insert("offset".into(), json!(0));
                    }
                }
                let (data, project, manifest, tool, a) = (
                    d.data.to_owned(),
                    view.project_id.clone(),
                    view.source_manifest_id.clone(),
                    name.clone(),
                    args.clone(),
                );
                let sources = d.sources.clone();
                let window = guide_inventory.then(|| {
                    budget::inventory_budget(
                        budget::bytes_of(&messages, schemas.len()),
                        &calibration,
                        limit,
                    )
                });
                // The adapter is synchronous file work; keep it off the async threads.
                let read = tokio::task::spawn_blocking(move || match window {
                    Some(bytes) => sources.inventory_read(&data, &project, &manifest, a, bytes),
                    None => sources.call(&data, &project, &manifest, &tool, a),
                });
                let mut answer = tokio::select! {
                    biased;
                    () = d.job.cancel.cancelled() => return End::Cancelled,
                    result = tokio::time::timeout(d.call_timeout, read) => match result {
                        // Source pages already have a character limit. Byte truncation
                        // can cut UTF-8/escaped JSON before its pagination metadata.
                        Ok(Ok(Ok(text))) if guide_inventory => text,
                        Ok(Ok(Ok(text))) => clip(&text, MAX_TOOL_TEXT),
                        Ok(Ok(Err(why))) => json!({"error": why}).to_string(),
                        Ok(Err(_)) => json!({"error": "the source read failed"}).to_string(),
                        Err(_) => json!({"error": READ_TIMED_OUT}).to_string(),
                    },
                };
                if name == "ims_source_read"
                    && note_progress(store, run_id, &args, &mut answer, guide_inventory).is_err()
                {
                    return End::Failed("Hur långt källan lästs kunde inte noteras.".into());
                }
                if name == "ims_source_read"
                    && !answer.starts_with("{\"error\"")
                    && let Some(id) = args.get("sourceId").and_then(Value::as_str)
                {
                    read_sources.insert(id.to_owned());
                }
                answer
            } else if name.starts_with("ims_") {
                let mut untranslated = false;
                if name == "ims_work_item"
                    && view.instruction_version == "ims-plan-v3"
                    && mode != Mode::Reconcile
                    && context::pilot_approved(store, run_id)
                    && let Some((model, kind)) = stale_on_finish(store, run_id, &args)
                {
                    let handle = RunHandle {
                        store,
                        backend: d.backend,
                        run_id,
                        epoch,
                        call_timeout: d.call_timeout,
                    };
                    let review = tokio::select! {
                        biased;
                        () = d.job.cancel.cancelled() => return End::Cancelled,
                        review = review_of(&d, &handle, &view, &model, kind) => review,
                    };
                    if let Some(review) = review {
                        if load_corrections(store, run_id, phase, &mut tools, &current, &review)
                            .is_err()
                        {
                            return End::Failed("De valda verktygen kunde inte sparas.".into());
                        }
                        match record_review(store, &view, mode, epoch, &review, Some(&model)) {
                            Ok(Some(saved)) => {
                                review_errors.insert(saved.model, saved.errors);
                                untranslated = store.translations_open(run_id, &model);
                                finish_review = Some(review_for_model(&review));
                            }
                            Ok(None) => {}
                            Err(why) => {
                                let _ = store.block(run_id, epoch, why, json!({}));
                                return End::Settled;
                            }
                        }
                    }
                }
                let mut wrong = Vec::new();
                if name == "ims_request_decision"
                    && args.get("purpose").and_then(Value::as_str) == Some("delivery_review")
                {
                    match super::delivery::prepare(&d, mode).await {
                        Ok(found) => wrong = found,
                        Err(why) => {
                            let _ = store.block(run_id, epoch, why, json!({}));
                            return End::Settled;
                        }
                    }
                }
                let result = if untranslated {
                    Err("the model is NOT ready for delivery: some titles are missing or identical across languages. Write every language with update_titles, then finish; only real proper names go in unchangedTitles of review_process_model.".to_owned())
                } else {
                    run_tool(
                        &d,
                        mode,
                        &name,
                        &args,
                        tool_trace,
                        &reads_since_write,
                        wrote_since_read,
                        review_errors.values().filter(|n| **n > 0).count(),
                        &mut settled,
                        &mut reconcile_reads,
                        single_call,
                    )
                    .await
                };
                if let Err(reason) = &result
                    && super::detail::invalid_graph(reason)
                {
                    return End::Failed(reason.clone());
                }
                if name == "ims_draw_detail" {
                    if let Err(why) = &result {
                        let item = store
                            .active_work_item(run_id)
                            .ok()
                            .flatten()
                            .map(|i| i.name)
                            .unwrap_or_else(|| "Pilot".into());
                        let message = format!("{item} – {why}");
                        let key = (name.clone(), message.clone());
                        if last_refusal.as_ref() == Some(&key) {
                            return End::Failed(message);
                        }
                        last_refusal = Some(key);
                        let _ = store.activity(run_id, epoch, "step.progress", &message, json!({}));
                    } else {
                        last_refusal = None
                    }
                }
                match result {
                    Ok(text) => text,
                    Err(mut why) => {
                        for problem in &wrong {
                            why.push(' ');
                            why.push_str(problem);
                        }
                        json!({"error": why}).to_string()
                    }
                }
            } else {
                let has_repo = d.modelm8_tools.as_array().is_some_and(|tools| {
                    tools.iter().any(|t| {
                        t["function"]["name"] == name.as_str()
                            && t["function"]["parameters"]["properties"]
                                .get("repositoryId")
                                .is_some()
                    })
                });
                let class = gate::classify(&name);
                let review_target = args
                    .get("modelId")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let navigation_root = (name == "get_navigation_tree"
                    && args.get("repositoryId").and_then(Value::as_str)
                        == view.repository_id.as_deref())
                .then(|| {
                    args.get("rootModelId")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .flatten();
                let coverage_request = (name == "verify_process_coverage"
                    && args.get("repositoryId").and_then(Value::as_str)
                        == view.repository_id.as_deref())
                .then(|| {
                    args.get("rootModelId").and_then(Value::as_str).map(|root| {
                        (
                            root.to_owned(),
                            args.get("expected").cloned().unwrap_or(Value::Null),
                        )
                    })
                })
                .flatten();
                let full_document_review = name == "verify_document_links"
                    && args.get("repositoryId").and_then(Value::as_str)
                        == view.repository_id.as_deref()
                    && args.get("languageId").is_none_or(Value::is_null)
                    && args.get("documentIds").is_none_or(|value| {
                        value.is_null() || value.as_array().is_some_and(Vec::is_empty)
                    })
                    && args.get("requireRootsIfDocuments").and_then(Value::as_bool) != Some(false);
                if name == "update_titles"
                    && phase == (Phase::Write { pilot: true })
                    && store.pilot_review_state(run_id).is_ok_and(|state| {
                        state.is_some_and(|pilot| {
                            !pilot.current && names_unknown_symbol(&args, &pilot.symbols)
                        })
                    })
                    && let Err(why) = review_pilot_again(&d, mode).await
                {
                    let _ = store.block(run_id, epoch, &why, json!({}));
                    return End::Settled;
                }
                super::context::draw_handovers(store, &view, &name, &mut args);
                if name == "review_process_model" {
                    with_proper_names(store, run_id, &mut args);
                }
                // Names are checked in the run's default language, from the first proposal on.
                let default_language =
                    if view.instruction_version == "ims-plan-v3" && mode != Mode::Reconcile {
                        store
                            .decided_languages(run_id)
                            .ok()
                            .and_then(|languages| languages.into_iter().next())
                    } else {
                        None
                    };
                if name == "propose_model_from_text"
                    && let Some(language) = &default_language
                    && args.get("language").is_none_or(Value::is_null)
                {
                    args.insert("language".into(), json!(language));
                }
                // Names corrected on apply are checked as the proposal will then have them.
                let mut renamed_wrong = None;
                if name == "apply_model_proposal"
                    && let Some(language) = &default_language
                    && let Some(id) = args.get("proposalId").and_then(Value::as_str)
                    && let Some(renames) = args.get("renames").and_then(Value::as_object)
                    && let Some(proposal) = proposals.get(id)
                {
                    let names = super::names::renamed(proposal, renames);
                    match super::names::problems(d.backend, &names, &[], language, d.call_timeout)
                        .await
                    {
                        Ok(lines)
                            if lines.is_empty()
                                || !super::names::judge(store, run_id, epoch, &lines) =>
                        {
                            unchecked_proposals.remove(id);
                        }
                        Ok(lines) => renamed_wrong = Some(super::names::refusal(&lines)),
                        Err(why) => renamed_wrong = Some(why),
                    }
                }
                let unchecked_proposal = (name == "apply_model_proposal")
                    .then(|| args.get("proposalId").and_then(Value::as_str))
                    .flatten()
                    .filter(|id| {
                        unchecked_proposals.contains(*id) && super::names::enforced(store, run_id)
                    })
                    .map(str::to_owned);
                // An overview is a process map. Its model is still made with create_process_model
                // (create_process_map needs one), and its name is checked as a map's; the map
                // tool is offered at once.
                let overview = name == "create_process_model"
                    && store
                        .active_work_item(run_id)
                        .is_ok_and(|item| item.is_some_and(|item| item.is_overview()));
                if overview
                    && tools.activate("create_process_map")
                    && store
                        .add_tool(run_id, phase.as_str(), "create_process_map")
                        .is_err()
                {
                    return End::Failed("De valda verktygen kunde inte sparas.".into());
                }
                if current.mandate.is_some() && name == "create_process_model" {
                    let title = args
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let _ = store.activity(
                        run_id,
                        epoch,
                        "step.progress",
                        &format!("Skapar processmodell för {title}"),
                        json!({}),
                    );
                }
                let execute = handle.execute_traced(&name, args, has_repo, Some(tool_trace));
                let outcome = if let Some(why) = renamed_wrong {
                    Outcome::Refused {
                        reason: format!(
                            "{why}\nSend apply_model_proposal with the same proposalId and all your renames, these corrected. Do not propose again."
                        ),
                    }
                } else if let Some(id) = unchecked_proposal {
                    Outcome::Refused {
                        reason: format!(
                            "the proposal {id} has names that break modelM8's naming rules. Do not propose again: call apply_model_proposal with proposalId {id} and renames {{\"name as the proposal has it\": \"corrected name\"}} for only those names."
                        ),
                    }
                } else if class == Some(ToolClass::Read) {
                    tokio::select! {
                        biased;
                        () = d.job.cancel.cancelled() => return End::Cancelled,
                        result = execute => result,
                    }
                } else {
                    execute.await
                };
                if current.mandate.is_some()
                    && let Outcome::Refused { reason } = &outcome
                    && matches!(
                        gate::classify(&name),
                        Some(ToolClass::Create | ToolClass::Modify)
                    )
                {
                    let key = (name.clone(), reason.clone());
                    let item = store
                        .active_work_item(run_id)
                        .ok()
                        .flatten()
                        .map(|i| i.name)
                        .unwrap_or_else(|| name.clone());
                    let message = format!("{item} – {reason}");
                    if last_refusal.as_ref() == Some(&key) {
                        return End::Failed(message);
                    }
                    last_refusal = Some(key);
                    let _ = store.activity(run_id, epoch, "step.progress", &message, json!({}));
                } else if matches!(&outcome, Outcome::Done { op_id: Some(_), .. }) {
                    last_refusal = None
                }
                let mut proposal_note = None;
                if name == "propose_model_from_text"
                    && let Some(language) = &default_language
                    && let Outcome::Done { result, .. } = &outcome
                {
                    let proposal = result
                        .get("data")
                        .filter(|data| data.get("proposalId").is_some())
                        .unwrap_or(result);
                    if let Some(id) = proposal["proposalId"].as_str() {
                        proposals.insert(id.to_owned(), proposal.clone());
                    }
                    let names = super::names::proposed(proposal, None);
                    let checked =
                        super::names::problems(d.backend, &names, &[], language, d.call_timeout)
                            .await;
                    let problem = match checked {
                        Ok(lines) if lines.is_empty() => None,
                        Ok(lines) if !super::names::judge(store, run_id, epoch, &lines) => None,
                        Ok(lines) => Some(format!(
                            "this proposal is NOT applied as it stands: {} Do not propose again: call apply_model_proposal with this proposalId and renames {{\"name as the proposal has it\": \"corrected name\"}} for only these names.",
                            super::names::refusal(&lines)
                        )),
                        Err(why) => Some(why),
                    };
                    if let Some(problem) = problem {
                        if let Some(id) = proposal["proposalId"].as_str() {
                            unchecked_proposals.insert(id.to_owned());
                        }
                        proposal_note = Some(problem);
                    }
                }
                let mut model_recorded = false;
                match (&outcome, class) {
                    (Outcome::Done { result, .. }, Some(ToolClass::Read)) => {
                        wrote_since_read = false;
                        if name == "review_process_model" {
                            if load_corrections(store, run_id, phase, &mut tools, &current, result)
                                .is_err()
                            {
                                return End::Failed("De valda verktygen kunde inte sparas.".into());
                            }
                            match record_review(
                                store,
                                &view,
                                mode,
                                epoch,
                                result,
                                review_target.as_deref(),
                            ) {
                                Ok(Some(saved)) => {
                                    model_recorded = saved.recorded;
                                    review_errors.insert(saved.model, saved.errors);
                                }
                                Ok(None) => {}
                                Err(why) => {
                                    let _ = store.block(run_id, epoch, why, json!({}));
                                    return End::Settled;
                                }
                            }
                        }
                        if view.instruction_version == "ims-plan-v3"
                            && mode != Mode::Reconcile
                            && let Some(root) = navigation_root.as_deref()
                        {
                            let items = store.work_items(run_id).unwrap_or_default();
                            let in_order =
                                super::delivery::tree_problems(&items, result).is_empty();
                            let saved = match navigation_models_of(result, root) {
                                Some(models) if in_order => {
                                    store.record_navigation_review(run_id, epoch, root, &models)
                                }
                                _ => store.clear_navigation_review(run_id, epoch),
                            };
                            if saved.is_err() {
                                let _ = store.block(
                                    run_id,
                                    epoch,
                                    "Navigationskontrollen kunde inte sparas. Görs om.",
                                    json!({}),
                                );
                                return End::Settled;
                            }
                        }
                        if view.instruction_version == "ims-plan-v3"
                            && mode != Mode::Reconcile
                            && let Some((root, expected)) = coverage_request.as_ref()
                        {
                            let saved = match process_coverage_of(result, expected, root) {
                                Some((count, models, passed)) => store.record_coverage_review(
                                    run_id, epoch, root, count, &models, passed,
                                ),
                                None => store.clear_coverage_review(run_id, epoch),
                            };
                            if saved.is_err() {
                                let _ = store.block(
                                    run_id,
                                    epoch,
                                    "Täckningskontrollen kunde inte sparas. Görs om.",
                                    json!({}),
                                );
                                return End::Settled;
                            }
                        }
                        if full_document_review
                            && view.instruction_version == "ims-plan-v3"
                            && mode != Mode::Reconcile
                        {
                            let (passed, documents, language_count) = document_review_of(result);
                            let passed = passed
                                && store
                                    .decided_languages(run_id)
                                    .is_ok_and(|decided| language_count >= decided.len() as i64);
                            if store
                                .record_document_review(
                                    run_id,
                                    epoch,
                                    passed,
                                    documents,
                                    language_count,
                                )
                                .is_err()
                            {
                                let _ = store.block(
                                    run_id,
                                    epoch,
                                    "Dokumentkontrollen kunde inte sparas. Görs om.",
                                    json!({}),
                                );
                                return End::Settled;
                            }
                        }
                        if mode == Mode::Reconcile {
                            reconcile_reads += 1;
                        }
                        if reads_since_write.len() < 1_000_000 {
                            reads_since_write.push_str(&result.to_string());
                        }
                    }
                    (Outcome::Done { .. }, Some(_)) => {
                        wrote_since_read = true;
                        reads_since_write.clear();
                    }
                    _ => {}
                }
                if let Outcome::Unknown { reason, op_id } = &outcome {
                    activity(
                        "tool.completed",
                        json!({"ok": false, "outcome": "unknown", "opId": op_id}),
                    );
                    // Further writes are refused; the run waits for Fortsätt and a read-back.
                    let _ = store.block(run_id, epoch, &format!("Oklart om en ändring blev gjord ({reason}). Inga fler ändringar före kontroll."), json!({}));
                    return End::Settled;
                }
                // A built model is always reviewed next, so JAIne does that itself.
                let review = match &outcome {
                    Outcome::Done { result, .. }
                        if view.instruction_version == "ims-plan-v3"
                            && mode != Mode::Reconcile
                            && matches!(
                                name.as_str(),
                                "apply_model_proposal" | "create_process_map"
                            ) =>
                    {
                        match result
                            .pointer("/data/modelId")
                            .and_then(Value::as_str)
                            .or(review_target.as_deref())
                        {
                            Some(model) => tokio::select! {
                                biased;
                                () = d.job.cancel.cancelled() => return End::Cancelled,
                                review = review_of(&d, &handle, &view, model, None) => review.map(|review| (model.to_owned(), result, review)),
                            },
                            None => None,
                        }
                    }
                    _ => None,
                };
                let mut linked_note = String::new();
                let review = match review {
                    Some((model, written, review))
                        if name == "apply_model_proposal" && offered(&d, "link_document") =>
                    {
                        match super::filing::link(&handle, &view, &model, written).await {
                            Err(super::filing::Stop::Unknown(reason)) => {
                                let _ = store.block(run_id, epoch, &format!("Oklart om en ändring blev gjord ({reason}). Inga fler ändringar före kontroll."), json!({}));
                                return End::Settled;
                            }
                            Err(super::filing::Stop::Failed(_)) => Some((model, written, review)),
                            Ok((linked, note)) => {
                                linked_note = clip(&note, MAX_TOOL_TEXT / 4);
                                // The links are writes, so the model is reviewed after them.
                                let review = match linked {
                                    0 => review,
                                    _ => review_of(&d, &handle, &view, &model, None)
                                        .await
                                        .unwrap_or(review),
                                };
                                Some((model, written, review))
                            }
                        }
                    }
                    review => review,
                };
                match review {
                    Some((model, written, review)) => {
                        if load_corrections(store, run_id, phase, &mut tools, &current, &review)
                            .is_err()
                        {
                            return End::Failed("De valda verktygen kunde inte sparas.".into());
                        }
                        match record_review(store, &view, mode, epoch, &review, Some(&model)) {
                            Ok(Some(saved)) => {
                                model_recorded = saved.recorded;
                                review_errors.insert(saved.model, saved.errors);
                            }
                            Ok(None) => {}
                            Err(why) => {
                                let _ = store.block(run_id, epoch, why, json!({}));
                                return End::Settled;
                            }
                        }
                        wrote_since_read = false;
                        reads_since_write.push_str(&review.to_string());
                        let mut text = written_and_reviewed(written, &review);
                        if model_recorded && text.len() + 1 + RECORDED.len() <= MAX_TOOL_TEXT {
                            text.push(' ');
                            text.push_str(RECORDED);
                        }
                        // The symbols last in the result are what may be cut, not the links.
                        let room = MAX_TOOL_TEXT.saturating_sub(linked_note.len());
                        format!("{}{linked_note}", clip(&text, room))
                    }
                    None => match &outcome {
                        Outcome::Done { result, .. } if name == "review_process_model" => {
                            let mut presented = review_for_model(result);
                            if presented.to_string().len() <= MAX_TOOL_TEXT
                                && view.instruction_version == "ims-plan-v3"
                                && mode != Mode::Reconcile
                                && let Some(target) = review_target.as_deref()
                                && checked_languages(store, run_id, result)
                            {
                                super::compact::review(&mut presented, target);
                            }
                            review_message(presented, model_recorded)
                        }
                        Outcome::Done { result, .. }
                            if name == "propose_model_from_text"
                                && view.instruction_version == "ims-plan-v3"
                                && mode != Mode::Reconcile =>
                        {
                            let text = super::compact::proposal(result)
                                .filter(|text| text.len() <= MAX_TOOL_TEXT)
                                .unwrap_or_else(|| clip(&outcome.for_model(&name), MAX_TOOL_TEXT));
                            // What stops the proposal is said whole, after the proposal.
                            match &proposal_note {
                                Some(note) => format!("{text}\n\nJAIne: {note}"),
                                None => text,
                            }
                        }
                        _ => clip(&outcome.for_model(&name), MAX_TOOL_TEXT),
                    },
                }
            };
            let mut text = text;
            if coverage_unrecorded && !text.starts_with("{\"error\"") {
                text.push_str("\n\nJAIne: this run was NOT kept as the coverage check for the delivery, because rootModelId (the TechSeed overview model, the root of the navigation tree) or the run's repositoryId is missing. Run it again with both, and with one expected entry for every row of the register, the overview included.");
            }
            // The completion refuses a model whose titles are missing or identical across
            // languages, so a review that found this says so while it can still be fixed.
            if name == "review_process_model"
                && !text.starts_with("{\"error\"")
                && let Some(model) = reviewed_model.as_deref()
                && store.translations_open(run_id, model)
            {
                text.push_str("\n\nJAIne: this model is NOT ready for delivery: some titles are missing or identical across languages. Write every language with update_titles and review again; only real proper names go in unchangedTitles.");
            }
            let failed = text.starts_with("{\"error\"");
            if failed && let Some(hint) = error_hint(&name, &text) {
                text.push_str("\n\nJAIne: ");
                text.push_str(hint);
            }
            did_work |= !failed && name != "ims_report_step";
            if failed {
                failed_streak += 1;
            } else if name != "ims_report_step" {
                failed_streak = 0;
                failure_attempted = false;
            }
            let mut completed = json!({"ok": !failed});
            if failed
                && let Ok(answer) = serde_json::from_str::<Value>(&text)
                && let Some(why) = answer["error"].as_str()
            {
                completed["error"] = json!(clip(why, MAX_ERROR_TEXT));
            }
            if !failed
                && repeated.is_none()
                && name == "ims_source_search"
                && let Ok(found) = serde_json::from_str::<Value>(&text)
                && let Some(matches) = found["matches"].as_array()
            {
                let _ = store.note_search(
                    run_id,
                    &search_query,
                    &view.source_manifest_id,
                    matches.len() as i64,
                );
            }
            if !failed
                && name == "ims_source_read"
                && let Ok(read) = serde_json::from_str::<Value>(&text)
                && let (Some(id), Some(source)) = (read["sourceId"].as_str(), read["name"].as_str())
                && store.note_source_read(run_id, id, source).is_err()
            {
                return End::Failed("Den lästa källan kunde inte noteras.".into());
            }
            activity("tool.completed", completed);
            // A refused finish says what the review JAIne ran for it found.
            if failed && let Some(review) = finish_review {
                text.push_str(&format!(
                    "\n\nJAIne ran review_process_model for this finish, as the model was written after its last review:\n{}",
                    clip(&review.to_string(), MAX_TOOL_TEXT)
                ));
            }
            if crate::debuglog::enabled() {
                crate::debuglog::log(
                    "ims.tool.result",
                    json!({"runId": run_id, "epoch": epoch, "iteration": round, "tool": &name, "text": &text}),
                );
            }
            // A new work item, and the next document of the inventory, start from a short brief
            // of their own. It is applied when every call of this answer has had its result.
            if (name == "ims_work_item" || name == "ims_flow_inventory")
                && serde_json::from_str::<Value>(&text).is_ok_and(|v| v["contextRestart"] == true)
            {
                if let Some((earlier, said)) = restart.replace((name.clone(), text.clone())) {
                    others.push(format!("{earlier}: {said}"));
                }
            } else {
                others.push(format!("{name}: {text}"));
            }
            let mut message = Message::new("tool", text);
            message.tool_name = Some(name);
            messages.push(message);
            if settled {
                save_transcript(store, run_id, epoch, &prefix, &messages);
                return End::Settled;
            }
        }
        if loaded_new || did_work {
            idle_streak = 0;
            redundant_rounds = 0;
            recovery = ToolRecovery::Normal;
            direct_tools.clear();
        } else if administrative || recovering {
            direct_call_failed |= !administrative;
            idle_streak += 1;
            redundant_rounds += usize::from(redundant);
        }
        if let Some((tool, said)) = restart
            && let Ok(Some(fresh)) = store.view(run_id)
        {
            let mut brief = context::brief(store, &fresh, &ctx, mode, &repository);
            brief.extend(reusable_objects(&d, &fresh).await);
            pending_brief = Some(context::measures(&brief));
            let system = messages[0].clone();
            let done = if tool == "ims_work_item" {
                "JAIne started this item and reported it as the current step"
            } else {
                "JAIne saved the inventory of one source"
            };
            let mut text = format!("{}\n\n{done}: {said}", context::joined(&brief));
            if !others.is_empty() {
                text.push_str(&format!(
                    "\n\nThe other calls of the same answer got:\n{}",
                    others.join("\n")
                ));
            }
            read_sources.clear();
            messages = vec![system, Message::new("user", text)];
            state = context::State::of(&fresh).with_next(context::next_decision(store, &fresh));
            reads_since_write.clear();
        }
        save_transcript(store, run_id, epoch, &prefix, &messages);
    }
    let _ = store.block(
        run_id,
        epoch,
        "Stegsgränsen nådd. Välj Fortsätt.",
        json!({}),
    );
    End::Settled
}

const READ_TIMED_OUT: &str = "the source read timed out";

/// Keeps how far a source has been read from its start, so that an inventory of it is only
/// taken once all of it has been read.
fn note_progress(
    store: &Store,
    run_id: &str,
    args: &Map<String, Value>,
    answer: &mut String,
    guide: bool,
) -> Result<(), super::StoreError> {
    let Some(source) = args.get("sourceId").and_then(Value::as_str) else {
        return Ok(());
    };
    let progress = store.source_progress(run_id, source)?;
    let mut read = serde_json::from_str::<Value>(answer).unwrap_or_default();
    let next = match read["offset"].as_u64() {
        Some(_) if read["hasMore"] == true && !read["nextOffset"].is_u64() => progress,
        Some(offset) => progress.after(
            offset,
            read["nextOffset"]
                .as_u64()
                .filter(|_| read["hasMore"].as_bool() != Some(false)),
        ),
        // A source whose first page cannot be read cannot be asked to be read to its end. A
        // call with bad arguments or one that ran out of time says nothing about the source.
        None => super::inventory::Progress {
            failed: progress.failed
                || (!progress.complete
                    && progress.upto == 0
                    && args.len() == 2
                    && args.get("offset").and_then(Value::as_u64) == Some(0)
                    && read["error"]
                        .as_str()
                        .is_some_and(|why| why != READ_TIMED_OUT)),
            ..progress
        },
    };
    store.set_source_progress(run_id, source, next)?;
    if guide && read["offset"].is_u64() {
        // The next missing page can be before this one when the model followed a search hit.
        read["inventoryGuidance"] = if next.complete {
            json!({"complete":true, "instruction":"The entire source has been read. If inventorying it, record it now with ims_flow_inventory."})
        } else {
            json!({"complete":false, "instruction":"Read this page next. Do not call ims_flow_inventory yet.",
                "ims_source_read":{"sourceId":source,"offset":next.upto}})
        };
        *answer = read.to_string();
    }
    Ok(())
}

/// What this request adds to the conversation already logged; from the first message that
/// differs, so a shortened history is shown as it is now sent.
fn log_request(
    run_id: &str,
    epoch: i64,
    iteration: usize,
    messages: &[Message],
    tools: &Value,
    logged: &mut Vec<String>,
) {
    let now: Vec<String> = messages
        .iter()
        .map(|message| serde_json::to_string(message).unwrap_or_default())
        .collect();
    let from = now
        .iter()
        .zip(logged.iter())
        .take_while(|(a, b)| a == b)
        .count();
    let names: Vec<&Value> = tools
        .as_array()
        .into_iter()
        .flatten()
        .map(|tool| &tool["function"]["name"])
        .collect();
    crate::debuglog::log(
        "ims.request",
        json!({"runId": run_id, "epoch": epoch, "iteration": iteration,
        "fromMessage": from, "messageCount": messages.len(), "messages": &messages[from..], "tools": names}),
    );
    *logged = now;
}

/// Only saves work already done; a failure means the next worker starts from a brief.
fn save_transcript(store: &Store, run_id: &str, epoch: i64, prefix: &str, messages: &[Message]) {
    if let Ok(text) = serde_json::to_string(messages) {
        let _ = store.save_transcript(run_id, epoch, prefix, &text);
    }
}

/// What a model needs to know to make a failed call right, for the failures seen most.
fn error_hint(tool: &str, text: &str) -> Option<&'static str> {
    let invalid = text.contains("Input validation error")
        || text.contains("is required")
        || text.contains("required with");
    match tool {
        "update_titles" if invalid => Some(
            "update_titles takes languageId (top level or per item) and items [{symbolId (a UUID taken from the model, not a name), currentTitle (the symbol's title now, in any language), title (the new title)}]. Every item needs all three; send the items you have ids for.",
        ),
        "move_canvas_vertices" if invalid => Some(
            "move_canvas_vertices takes vertices [{id, x, y}] with numbers for x and y on every vertex. Read the vertices with list_canvas_vertices first and send each vertex's id and its new x and y.",
        ),
        "ims_record_plan_item" if text.contains("must be JSON like") => Some(
            "Save the evidence artifact as JSON of exactly that shape (one entry per model, with that model's errors and warnings from its latest review) and record it again.",
        ),
        "link_document" if text.contains("404") => Some(
            "the symbol id does not exist in the repository (it may have been mistyped or lost from your notes). Find it with search_symbols or get_object_documents and use the id it returns.",
        ),
        "delete_canvas_edge" | "delete_canvas_vertex" | "move_canvas_vertices"
            if text.contains("was not loaded") =>
        {
            Some("the tool is loaded now: call it again with its arguments.")
        }
        _ => None,
    }
}

#[cfg(test)]
pub(super) fn error_hint_for_tests(tool: &str, text: &str) -> Option<&'static str> {
    error_hint(tool, text)
}

/// One page of a long text, for the read tools.
fn page(text: &str, args: &Map<String, Value>) -> Result<(String, Option<usize>), String> {
    let offset = match args.get("offset") {
        Some(value) => value
            .as_u64()
            .and_then(|v| usize::try_from(v).ok())
            .ok_or("invalid offset")?,
        None => 0,
    };
    let total = text.chars().count();
    if offset > total {
        return Err(format!(
            "offset {offset} is past the end: the text is {total} characters long, and the first page starts at offset 0"
        ));
    }
    let page: String = text.chars().skip(offset).take(PAGE_CHARS).collect();
    let next = offset + page.chars().count();
    Ok((page, (next < total).then_some(next)))
}

enum Setup {
    /// Nothing to set up; the agent goes on as usual.
    Nothing,
    /// Tells the agent what JAIne did, or what is left for it.
    Done(String),
    /// A write has an unknown outcome.
    Block(String),
}

/// The part of an approved pilot that needs no judgement: the document smoke test (which
/// makes the document root and type it needs) and the empty pilot model. Both go through
/// the write gate like any other write. What fails is left to the agent.
async fn pilot_setup<P: LlmProvider, B: Backend>(d: &Drive<'_, P, B>, view: &RunView) -> Setup {
    let (store, run_id) = (&d.job.store, d.job.run_id.as_str());
    let has_smoke = d.modelm8_tools.as_array().is_some_and(|tools| {
        tools.iter().any(|tool| {
            tool["function"]["name"] == "run_ims_document_smoke"
                || tool["name"] == "run_ims_document_smoke"
        })
    });
    let (Some(mandate), Some(repository)) = (view.mandate.as_ref(), view.repository_id.as_deref())
    else {
        return Setup::Nothing;
    };
    if view.instruction_version != "ims-plan-v3" || !has_smoke {
        return Setup::Nothing;
    }
    let Ok(Some(title)) = store.pilot_to_set_up(run_id, &mandate.decision_id) else {
        return Setup::Nothing;
    };
    let Some((source_id, relative)) =
        d.sources
            .smoke_candidate(d.data, &view.project_id, &view.source_manifest_id)
    else {
        return Setup::Nothing;
    };
    let Ok((file, digest)) =
        checked_smoke_source(d, view, source_id.clone(), relative.clone()).await
    else {
        return Setup::Nothing;
    };
    let handle = RunHandle {
        store,
        backend: d.backend,
        run_id,
        epoch: d.job.epoch,
        call_timeout: d.call_timeout,
    };
    let left = |what: &str, why: &Outcome| {
        Setup::Done(format!(
            "JAIne tried {what} for the approved pilot and it did not succeed: {}. Do the remaining setup yourself.",
            why.for_model(what)
        ))
    };
    let unknown = |reason: &str| {
        Setup::Block(format!(
            "En skrivning har okänt utfall ({reason}). Inga fler skrivningar skickas före avstämning."
        ))
    };
    let name = Path::new(&relative)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(&relative)
        .to_owned();
    let smoke = json!({"repositoryId": repository, "documentRootKey": "ims-sources", "relativePath": relative, "sourceId": source_id, "title": name,
        "expectedSourceFile": file, "expectedSourceSha256": digest, "probeId": uuid::Uuid::new_v4().to_string()});
    match handle
        .execute(
            "run_ims_document_smoke",
            smoke.as_object().cloned().unwrap_or_default(),
            true,
        )
        .await
    {
        Outcome::Done { .. } => {}
        Outcome::Unknown { reason, .. } => return unknown(&reason),
        other => return left("the document smoke test", &other),
    }
    let language = default_language(d, repository).await;
    let Some(language) = language else {
        return Setup::Done("JAIne ran the document smoke test for the approved pilot and it passed. Create the pilot model yourself.".into());
    };
    let model = json!({"repositoryId": repository, "title": title, "languageId": language});
    match handle
        .execute(
            "create_process_model",
            model.as_object().cloned().unwrap_or_default(),
            true,
        )
        .await
    {
        Outcome::Done { result, .. } => {
            let id = result
                .pointer("/data/uuid")
                .or_else(|| result.pointer("/data/model/uuid"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            register_repository_setup(d, mandate.decision_id.as_str(), repository, id);
            if store.detail_enabled(run_id).unwrap_or(false) {
                return Setup::Done(format!(
                    "The pilot setup and document smoke test passed. Use ims_draw_detail for the approved pilot {title} without arguments. The model already exists. Default languageId {language}."
                ));
            }
            Setup::Done(format!(
                "JAIne has done the setup of the approved pilot: the document smoke test passed (document root ims-sources, document type in place) and the empty pilot model \"{title}\" exists with modelId {id}; default languageId {language}. Do not create a document root, document type, smoke test or model for it. Propose with propose_model_from_text, then apply_model_proposal with that proposalId and modelId."
            ))
        }
        Outcome::Unknown { reason, .. } => unknown(&reason),
        other => left("creating the pilot model", &other),
    }
}

/// Where text that opens as a JSON object stops being one, for the model to mend it.
fn json_problem(content: &str) -> Option<String> {
    if !content.trim_start().starts_with('{') {
        return None;
    }
    let error = serde_json::from_str::<Value>(content).err()?;
    let line_start: usize = content
        .split_inclusive('\n')
        .take(error.line().saturating_sub(1))
        .map(str::len)
        .sum();
    let at = line_start + error.column().saturating_sub(1);
    let near: String = content
        .char_indices()
        .skip_while(|(index, _)| *index < at)
        .map(|(_, c)| c)
        .take(60)
        .collect();
    Some(format!("not valid JSON: {error}, at {near:?}"))
}

/// What JAIne itself verified about the target repository: it is bound to the run, it has
/// the decided languages (checked when this worker started), the write scope is the approved
/// one, the document structure passed the smoke test and the empty pilot model exists.
/// Nothing the agent says goes into it, so it is registered without the agent.
fn register_repository_setup<P: LlmProvider, B: Backend>(
    d: &Drive<'_, P, B>,
    decision_id: &str,
    repository: &str,
    pilot_model: &str,
) {
    let (store, run_id) = (&d.job.store, d.job.run_id.as_str());
    let languages = store.decided_languages(run_id).unwrap_or_default();
    let mut checks = vec![
        json!({"type": "repository_exists", "passed": true}),
        json!({"type": "write_scope_verified", "passed": true, "decisionId": decision_id}),
        json!({"type": "document_structure_verified", "passed": true}),
        json!({"type": "pilot_model_created", "passed": !pilot_model.is_empty(), "modelId": pilot_model}),
    ];
    if !languages.is_empty() {
        checks.push(
            json!({"type": "required_languages_verified", "passed": true, "languages": languages}),
        );
    }
    let passed = checks.iter().all(|check| check["passed"] == true);
    let content = json!({"type": "repository_setup_evidence", "origin": "verified_tool_results", "repositoryId": repository, "checks": checks}).to_string();
    let outcome = if !passed {
        "not_all_checks_passed"
    } else {
        match store.register_verified_evidence(
            run_id,
            d.job.epoch,
            "repository_setup",
            "repository-setup",
            &content,
        ) {
            Ok(true) => "registered",
            Ok(false) => "unchanged",
            Err(_) => "failed",
        }
    };
    let _ = store.activity(run_id, d.job.epoch, "evidence.auto", "Underlag sparat", json!({
        "itemId": "repository_setup", "origin": "verified_tool_results", "outcome": outcome,
        "checks": checks.iter().map(|c| json!({"type": c["type"], "passed": c["passed"]})).collect::<Vec<_>>()}));
}

/// The `build` and `review` evidence, written from the work list and the stored reviews once
/// every item is done. Nothing the agent says goes into them. The review evidence is left to
/// the agent when a model still has errors, since it must explain those.
pub(super) fn register_build_evidence(
    store: &Store,
    run_id: &str,
    epoch: i64,
) -> Result<(), String> {
    register_build_evidence_with(store, run_id, epoch, &[])
}

/// The navigation exceptions of the review evidence JAIne writes: those it holds already, and
/// those the agent recorded with its own review artifact, the newer reason for a model winning.
fn navigation_exceptions(store: &Store, run_id: &str, added: &[Value]) -> Vec<Value> {
    let mut kept: Vec<Value> = store
        .artifact_by_name(run_id, "review-evidence")
        .ok()
        .flatten()
        .and_then(|(_, content)| serde_json::from_str::<Value>(&content).ok())
        .and_then(|v| {
            v.get("navigationExceptions")
                .and_then(Value::as_array)
                .cloned()
        })
        .unwrap_or_default();
    for exception in added {
        kept.retain(|e| e.get("modelId") != exception.get("modelId"));
        kept.push(json!({"modelId": exception["modelId"], "reason": exception["reason"]}));
    }
    kept
}

/// The navigation exceptions of an artifact the agent saved for review: each needs a modelId
/// and a reason.
pub(super) fn agent_navigation_exceptions(content: &str) -> Result<Vec<Value>, String> {
    let Some(found) = serde_json::from_str::<Value>(content)
        .ok()
        .and_then(|v| v.get("navigationExceptions").cloned())
    else {
        return Ok(Vec::new());
    };
    let list = found
        .as_array()
        .ok_or("navigationExceptions must be a list of {modelId, reason}")?;
    for exception in list {
        let named = exception
            .get("modelId")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty());
        let reasoned = exception
            .get("reason")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty());
        if !named || !reasoned {
            return Err("each entry of navigationExceptions needs a modelId and a reason".into());
        }
    }
    Ok(list.clone())
}

pub(super) fn register_build_evidence_with(
    store: &Store,
    run_id: &str,
    epoch: i64,
    exceptions: &[Value],
) -> Result<(), String> {
    let Ok(Some(view)) = store.view(run_id) else {
        return Err("the run could not be read".into());
    };
    let Ok(items) = store.work_items(run_id) else {
        return Err("the work list could not be read".into());
    };
    if items.is_empty() || items.iter().any(|item| item.status != "done") {
        return Err("the work list is not finished".into());
    }
    let artifact = |item: &str| {
        let id = view
            .plan_items
            .iter()
            .find(|i| i.id == item)?
            .artifact_id
            .as_deref()?;
        store
            .artifact(run_id, id)
            .ok()
            .flatten()
            .map(|(_, content, _)| (id.to_owned(), content))
    };
    let skipped = |reason: &str| {
        let _ = store.activity(run_id, epoch, "evidence.auto", "Underlaget kunde inte sparas", json!({"itemId": "build", "origin": "work_list", "outcome": "skipped", "reason": reason}));
        Err(reason.to_owned())
    };
    let (Some((pilot_build, _)), Some((_, approval))) =
        (artifact("pilot_build"), artifact("pilot_approval"))
    else {
        return skipped("the pilot_build or pilot_approval evidence is not current");
    };
    let Ok(approval) = serde_json::from_str::<Value>(&approval) else {
        return skipped("the pilot_approval evidence is not JSON");
    };
    let applied: Vec<&str> = approval["decisions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|d| d["appliesTo"] == "all")
        .filter_map(|d| d["id"].as_str())
        .collect();
    let processes: Vec<Value> = items
        .iter()
        .map(|item| {
            json!({
        "processId": item.id, "modelId": item.model_id, "pilotBuildArtifactId": pilot_build,
        "pilotReviewDecisionId": approval["pilotReviewDecisionId"], "appliedDecisionIds": applied})
        })
        .collect();
    let build = json!({"type": "build_evidence", "origin": "work_list", "processes": processes})
        .to_string();
    let mut outcome = vec![(
        "build",
        store.register_verified_evidence(run_id, epoch, "build", "build-evidence", &build),
    )];
    if let Ok(Some(counts)) = store.model_review_counts(run_id)
        && counts.iter().all(|(_, errors, _)| *errors == 0)
    {
        let models: Vec<Value> = counts.iter().map(|(model, errors, warnings)| json!({"modelId": model, "errors": errors, "warnings": warnings})).collect();
        let mut review =
            json!({"type": "review_evidence", "origin": "stored_reviews", "models": models});
        let exceptions = navigation_exceptions(store, run_id, exceptions);
        if !exceptions.is_empty() {
            review["navigationExceptions"] = json!(exceptions);
        }
        let review = review.to_string();
        outcome.push((
            "review",
            store.register_verified_evidence(run_id, epoch, "review", "review-evidence", &review),
        ));
    }
    for (item, result) in outcome {
        let _ = store.activity(run_id, epoch, "evidence.auto", "Underlag registrerat av JAIne", json!({
            "itemId": item, "origin": "work_list", "outcome": match result { Ok(true) => "registered", Ok(false) => "unchanged", Err(_) => "failed" }}));
    }
    Ok(())
}

async fn checked_smoke_source<P: LlmProvider, B: Backend>(
    d: &Drive<'_, P, B>,
    view: &RunView,
    source_id: String,
    relative: String,
) -> Result<(String, String), String> {
    let sources = d.sources.clone();
    let data = d.data.to_owned();
    let project = view.project_id.clone();
    let manifest = view.source_manifest_id.clone();
    let check = tokio::task::spawn_blocking(move || {
        sources.smoke_source_file(&data, &project, &manifest, &source_id, &relative)
    });
    tokio::select! {
        biased;
        () = d.job.cancel.cancelled() => Err("Körningen stoppades.".into()),
        result = tokio::time::timeout(d.call_timeout, check) => match result {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err("Dokumenttestets källa kunde inte kontrolleras.".into()),
            Err(_) => Err("Kontrollen tog för lång tid.".into()),
        },
    }
}

/// The model id and error count of a `review_process_model` result.
pub(crate) fn process_coverage_of(
    result: &Value,
    expected: &Value,
    root: &str,
) -> Option<(i64, Vec<String>, bool)> {
    uuid::Uuid::parse_str(root).ok()?;
    let expected = expected
        .as_array()
        .filter(|items| !items.is_empty() && items.len() <= 10_000)?;
    let data = result.get("data")?;
    let rows = data.get("rows")?.as_array()?;
    if data.get("failingOnly").and_then(Value::as_bool) == Some(true) {
        return failing_only_coverage_of(data, rows, expected);
    }
    if rows.len() != expected.len() || data.get("total")?.as_u64()? != expected.len() as u64 {
        return None;
    }
    let reported_pass = data.get("allPass").and_then(Value::as_bool)?;
    if reported_pass
        != rows
            .iter()
            .all(|row| row.get("pass").and_then(Value::as_bool) == Some(true))
    {
        return None;
    }
    let mut ids = std::collections::BTreeSet::new();
    let mut passed = true;
    for (row, input) in rows.iter().zip(expected) {
        if row.get("expected")? != input {
            return None;
        }
        let reachable = row.get("reachableFromRoot").and_then(Value::as_bool)?;
        passed &= row.get("covered").and_then(Value::as_bool) == Some(true)
            && row.get("pass").and_then(Value::as_bool) == Some(reachable);
        for matched in row.get("matches")?.as_array()? {
            let id = matched.get("modelId")?.as_str()?;
            uuid::Uuid::parse_str(id).ok()?;
            ids.insert(id.to_owned());
        }
    }
    Some((expected.len() as i64, ids.into_iter().collect(), passed))
}

/// A coverage answer that holds only the rows that failed (`failingOnly`): the counts must
/// add up to the register that was sent, every row returned must be one of its rows in
/// order, and the models covered are those the server says every row matched.
fn failing_only_coverage_of(
    data: &Value,
    rows: &[Value],
    expected: &[Value],
) -> Option<(i64, Vec<String>, bool)> {
    let total = data.get("total")?.as_u64()?;
    let passed_rows = data.get("passCount")?.as_u64()?;
    if total != expected.len() as u64 || passed_rows + rows.len() as u64 != total {
        return None;
    }
    let all_pass = data.get("allPass").and_then(Value::as_bool)?;
    if all_pass != rows.is_empty() {
        return None;
    }
    let mut from = 0;
    for row in rows {
        if row.get("pass").and_then(Value::as_bool) != Some(false) {
            return None;
        }
        let at = expected[from..]
            .iter()
            .position(|input| Some(input) == row.get("expected"))?;
        from += at + 1;
    }
    let mut ids = std::collections::BTreeSet::new();
    for id in data.get("matchedModelIds")?.as_array()? {
        let id = id.as_str()?;
        uuid::Uuid::parse_str(id).ok()?;
        ids.insert(id.to_owned());
    }
    Some((expected.len() as i64, ids.into_iter().collect(), all_pass))
}

pub(crate) fn navigation_models_of(result: &Value, root: &str) -> Option<Vec<String>> {
    uuid::Uuid::parse_str(root).ok()?;
    let roots = result.get("data")?.get("roots")?.as_array()?;
    if roots.len() != 1 || roots[0].get("modelId")?.as_str()? != root {
        return None;
    }
    let mut stack = vec![&roots[0]];
    let mut models = std::collections::BTreeSet::new();
    let mut count = 0usize;
    while let Some(node) = stack.pop() {
        count += 1;
        if count > 10_000 {
            return None;
        }
        let id = node.get("modelId")?.as_str()?;
        uuid::Uuid::parse_str(id).ok()?;
        models.insert(id.to_owned());
        for child in node.get("children")?.as_array()? {
            stack.push(child);
        }
    }
    Some(models.into_iter().collect())
}

pub(crate) fn document_review_of(result: &Value) -> (bool, i64, i64) {
    let data = result.get("data");
    let documents = data
        .and_then(|v| v.get("documentCount"))
        .and_then(Value::as_i64)
        .filter(|n| *n >= 0)
        .unwrap_or(0);
    let langs = data
        .and_then(|v| v.get("languageIds"))
        .and_then(Value::as_array);
    let language_count = langs.map_or(0, |v| v.len() as i64);
    let passed = data.is_some_and(|v| {
        v.get("allPass").and_then(Value::as_bool) == Some(true)
            && v.get("truncated").and_then(Value::as_bool) == Some(false)
            && v.get("documentCount").and_then(Value::as_i64) == Some(documents)
            && documents > 0
            && language_count > 0
            && langs.is_some_and(|ids| {
                let mut unique = std::collections::HashSet::new();
                ids.iter().all(|id| {
                    id.as_str()
                        .is_some_and(|s| !s.is_empty() && unique.insert(s))
                })
            })
            && documents
                .checked_mul(language_count)
                .is_some_and(|expected| {
                    v.get("checkedCount").and_then(Value::as_i64) == Some(expected)
                })
            && v.get("rootCount")
                .and_then(Value::as_i64)
                .is_some_and(|n| n > 0)
    });
    (passed, documents, language_count)
}

/// Whether a review's language check covered every decided language.
fn checked_languages(store: &Store, run_id: &str, result: &Value) -> bool {
    let parsed;
    let object = match result {
        Value::String(text) => {
            parsed = serde_json::from_str::<Value>(text).unwrap_or(Value::Null);
            &parsed
        }
        other => other,
    };
    store.decided_languages(run_id).is_ok_and(|decided| {
        decided.is_empty()
            || object["translations"]["languages"]
                .as_array()
                .is_some_and(|rows| super::languages::check(&decided, rows).is_ok())
    })
}

pub(super) struct SavedReview {
    pub(super) model: String,
    pub(super) errors: i64,
    pub(super) recorded: bool,
}

const RECORDED: &str =
    "JAIne recorded this model from read-back. Skip ims_record_model. Review findings still apply.";

/// Saves what a review of the target model showed: findings, translations and, for a model
/// this run made, that it was read back. Returns the model and its error count.
pub(super) fn record_review(
    store: &Store,
    view: &RunView,
    mode: Mode,
    epoch: i64,
    result: &Value,
    target: Option<&str>,
) -> Result<Option<SavedReview>, &'static str> {
    let mut recorded = false;
    let run_id = view.run_id.as_str();
    let Some((model, errors, warnings)) =
        review_errors_of(result).filter(|(model, ..)| target == Some(model.as_str()))
    else {
        return Ok(None);
    };
    if view.instruction_version == "ims-plan-v3" {
        store
            .record_model_review(run_id, epoch, &model, errors, warnings)
            .map_err(|_| "Granskningen kunde inte sparas. Görs om vid Fortsätt.")?;
        let kind = result
            .get("overviewKind")
            .and_then(Value::as_str)
            .filter(|kind| matches!(*kind, "flow" | "grouping"));
        store.record_review_kind(run_id, epoch, &model, kind)
            .map_err(|_| "Modellgranskningen kunde inte sparas; granska modellen igen efter återupptagning.")?;
        // A check that did not cover every decided language does not pass.
        if let Some((passed, symbols, unchanged)) = translations_of(result) {
            store
                .record_translation_review(
                    run_id,
                    epoch,
                    &model,
                    passed && checked_languages(store, run_id, result),
                    &symbols,
                    &unchanged,
                )
                .map_err(|_| "Språkkontrollen kunde inte sparas. Görs om vid Fortsätt.")?;
        }
        // The review read the model back, so a model the run created needs no extra call.
        if mode != Mode::Reconcile
            && matches!(store.created_model(run_id, &model), Ok(true))
            && let Some(title) = result.get("modelTitle").and_then(Value::as_str)
        {
            store
                .record_model(run_id, epoch, &model, title, true)
                .map_err(|_| "Modellen kunde inte noteras. Granskas om vid Fortsätt.")?;
            recorded = true;
        }
    }
    Ok(Some(SavedReview {
        model,
        errors,
        recorded,
    }))
}

/// Loads what is needed to correct a review's findings, so that the agent does not have to
/// search for the tools one at a time. The gate still decides what may run.
fn load_corrections(
    store: &Store,
    run_id: &str,
    phase: Phase,
    tools: &mut toolset::Toolset,
    view: &RunView,
    review: &Value,
) -> Result<(), super::StoreError> {
    if view.mandate.is_none() {
        return Ok(());
    }
    for tool in correction_tools(review) {
        if tools.activate(&tool) {
            store.add_tool(run_id, phase.as_str(), &tool)?;
        }
    }
    Ok(())
}

/// Whether a title change names a symbol the last review did not see.
fn names_unknown_symbol(args: &Map<String, Value>, known: &[String]) -> bool {
    let items = args
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object);
    std::iter::once(args)
        .chain(items)
        .filter_map(|entry| entry.get("symbolId").and_then(Value::as_str))
        .any(|id| !known.iter().any(|symbol| symbol == id))
}

/// The tools a review names for correcting what it found.
fn correction_tools(review: &Value) -> Vec<String> {
    let parsed;
    let review = match review {
        Value::String(text) => {
            parsed = serde_json::from_str::<Value>(text).unwrap_or_default();
            &parsed
        }
        review => review,
    };
    review["correctionTools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

/// Reviews the pilot after changes made since its last review, so that what JAIne knows about
/// the pilot is current.
async fn review_pilot_again<P: LlmProvider, B: Backend>(
    d: &Drive<'_, P, B>,
    mode: Mode,
) -> Result<(), String> {
    let (store, run_id, epoch) = (d.store, d.job.run_id.as_str(), d.job.epoch);
    let Some(pilot) = store
        .pilot_review_state(run_id)
        .map_err(|e| e.to_string())?
    else {
        return Ok(());
    };
    let view = store
        .view(run_id)
        .map_err(|e| e.to_string())?
        .ok_or("run not found")?;
    let handle = RunHandle {
        store,
        backend: d.backend,
        run_id,
        epoch,
        call_timeout: d.call_timeout,
    };
    if let Some(review) = review_of(d, &handle, &view, &pilot.model, None).await {
        record_review(store, &view, mode, epoch, &review, Some(&pilot.model))?;
    }
    Ok(())
}

/// The repository's default language id.
pub(super) async fn default_language<P: LlmProvider, B: Backend>(
    d: &Drive<'_, P, B>,
    repository: &str,
) -> Option<String> {
    let languages = tokio::time::timeout(
        d.call_timeout,
        d.backend
            .call("list_languages", json!({"repositoryId": repository})),
    )
    .await;
    let read = languages.ok()?.ok()?;
    crate::simple_web::first_array(&read)?
        .iter()
        .find(|row| row["defaultLanguage"] == true || row["default"] == true)
        .and_then(|row| row["uuid"].as_str().or_else(|| row["id"].as_str()))
        .map(str::to_owned)
}

/// The model a `finish` call closes when it was written after its last review, with the
/// overview kind to review it as. Links and titles written after the review JAIne ran on the
/// written model make it stale. A flow map is left to the agent, which knows its detail models.
fn stale_on_finish(
    store: &Store,
    run_id: &str,
    args: &Map<String, Value>,
) -> Option<(String, Option<&'static str>)> {
    if args.get("action").and_then(Value::as_str) != Some("finish") {
        return None;
    }
    let model = args.get("modelId").and_then(Value::as_str)?;
    let item = store.active_work_item(run_id).ok().flatten()?;
    let kind = match item.form.as_str() {
        "flow" => return None,
        "grouping" => Some("grouping"),
        _ => None,
    };
    let own = item.model_id.as_deref().is_none_or(|own| own == model);
    (own && !store.model_review_current(run_id, model)).then(|| (model.to_owned(), kind))
}

/// How often a flow is refused for a missing handover before it is let through.
const HANDOVER_REFUSALS: i64 = 1;

/// Why a detail flow cannot be closed yet: the area's flow map is drawn from the business
/// objects its flows take in and give out, so each settled one has to be in the model.
async fn handovers_missing<P: LlmProvider, B: Backend>(
    d: &Drive<'_, P, B>,
    view: &RunView,
    model: &str,
) -> Option<String> {
    if !offered(d, "get_detail_process_scope") {
        return None;
    }
    let item = d.store.active_work_item(&view.run_id).ok().flatten()?;
    let register = context::register_value(d.store, view)?;
    // With drafted details the register is only where to look: nothing is written back to it.
    let drafted = d.store.detail_enabled(&view.run_id).unwrap_or(false);
    let register = super::handover_review::settled_for(d.store, view, register, &item.id);
    let (taken, given) = super::chains::ends(&register, &item.id);
    if taken.is_empty() && given.is_empty() {
        return None;
    }
    let args = json!({"repositoryId": view.repository_id.as_deref()?, "modelId": model});
    let read = d.backend.call("get_detail_process_scope", args);
    let mut scope = super::delivery::parsed(
        tokio::time::timeout(d.call_timeout, read)
            .await
            .ok()?
            .ok()?,
    );
    // The scope names what goes in first and comes out last. What one activity hands to the
    // next is given out all the same, and the flow holds each object only once.
    if !unmatched(&scope, &taken, &given).missing.is_empty() {
        let args = json!({"repositoryId": view.repository_id.as_deref()?, "modelId": model});
        let read = d.backend.call("get_process_flow", args);
        if let Ok(Ok(flow)) = tokio::time::timeout(d.call_timeout, read).await {
            add_passed_on(&mut scope, &super::delivery::parsed(flow));
        }
    }
    let found = unmatched(&scope, &taken, &given);
    // A name the register has a letter wrong is the model's: the register takes it.
    for (old, new) in found.renamed.iter().filter(|_| !drafted) {
        let note = format!("Överlämningen ”{old}” heter ”{new}”, som i modellen.");
        record_adjustment(
            d,
            &handover_changes(&register, &item.id, old, None, Some(new)),
            &note,
        );
    }
    let why = missing_objects(&scope, &taken, &given)?;
    // One reminder. After it the model is what holds, and the register follows.
    let refused = d.store.handover_refusals(&view.run_id, &item.id);
    if refused < HANDOVER_REFUSALS {
        let why = format!(
            "{why} If the sources show that the flow hands over something else or nothing, just finish again: the register then follows the model. Do not ask the user."
        );
        let _ = d.store.activity(
            &view.run_id,
            d.job.epoch,
            "handovers.refused",
            &why,
            json!({"item": item.id}),
        );
        return Some(why);
    }
    for (takes, object) in &found.missing {
        let _ = d.store.note_handover_finding(
            &view.run_id,
            d.job.epoch,
            &item.id,
            *takes,
            object,
            model,
        );
        if drafted {
            continue;
        }
        let note = format!(
            "Överlämningen ”{object}” {} ”{}” finns inte i modellen och är borttagen.",
            if *takes { "in till" } else { "ut från" },
            item.name
        );
        // Read for each: the changes made just before are part of it.
        let register = context::register_value(d.store, view)?;
        record_adjustment(
            d,
            &handover_changes(&register, &item.id, object, Some(*takes), None),
            &note,
        );
    }
    None
}

/// A question the build does not stop for: one about the register, which JAIne keeps up to date
/// itself, or one that would turn a flow into a grouping because its handovers do not fit.
fn stops_over_the_register(
    store: &Store,
    run_id: &str,
    request: &DecisionRequest,
    kind_change: Option<&crate::ims_run::KindChange>,
) -> Option<String> {
    if !context::pilot_approved(store, run_id) {
        return None;
    }
    if let Some(change) = kind_change {
        let view = store.view(run_id).ok().flatten()?;
        let register = context::register_value(store, &view)?;
        // As approved: handovers dropped during the build do not make it a grouping.
        let approved = view
            .plan_items
            .iter()
            .find(|i| i.id == "register")
            .and_then(|i| i.artifact_id.as_deref())
            .and_then(|id| store.artifact(run_id, id).ok().flatten())
            .and_then(|(_, content, _)| serde_json::from_str::<Value>(&content).ok())
            .unwrap_or(register);
        let handed = approved["processes"].as_array().is_some_and(|processes| {
            processes.iter().any(|p| {
                p["id"] == change.item_id.as_str()
                    && p["handovers"].as_array().is_some_and(|h| !h.is_empty())
            })
        });
        return (change.kind == "grouping" && handed).then(|| {
            "a flow stays a flow when handovers do not fit: draw it with create_process_map, which draws what the models hold and places the rest beside. Do not ask the user".to_owned()
        });
    }
    if !request.classes.is_empty() || request.new_repository.is_some() {
        return None;
    }
    let text = format!("{} {}", request.title, request.summary).to_lowercase();
    ["registret", "the register", "överlämning", "handover"]
        .iter()
        .any(|word| text.contains(word))
        .then(|| {
            "do not ask the user about the register or a handover: correct the register with ims_record_plan_item (itemId \"register\", changes) as the sources and the built models show it, and go on".to_owned()
        })
}

/// Lays a change over the register.
fn record_adjustment<P: LlmProvider, B: Backend>(
    d: &Drive<'_, P, B>,
    changes: &[Value],
    note: &str,
) {
    let _ = d.store.activity(
        &d.job.run_id,
        d.job.epoch,
        "register.adjusted",
        note,
        json!({"changes": changes, "note": note}),
    );
}

/// The areas' handover lists with the object of one flow renamed, or dropped on the side
/// given (`Some(true)`: what the flow takes in).
fn handover_changes(
    register: &Value,
    flow: &str,
    object: &str,
    drop_taken: Option<bool>,
    new_name: Option<&str>,
) -> Vec<Value> {
    let mut changes = Vec::new();
    for area in register["processes"].as_array().into_iter().flatten() {
        let Some(handovers) = area["handovers"].as_array() else {
            continue;
        };
        let concerns = |h: &Value| {
            h["object"].as_str() == Some(object)
                && match drop_taken {
                    Some(true) => h["to"] == flow,
                    Some(false) => h["from"] == flow,
                    None => h["to"] == flow || h["from"] == flow,
                }
        };
        if !handovers.iter().any(concerns) {
            continue;
        }
        let kept: Vec<Value> = handovers
            .iter()
            .filter(|h| new_name.is_some() || !concerns(h))
            .map(|h| {
                let mut h = h.clone();
                if let Some(name) = new_name
                    && h["object"].as_str() == Some(object)
                {
                    h["object"] = name.into();
                }
                h
            })
            .collect();
        changes.push(json!({"id": area["id"], "handovers": kept}));
    }
    changes
}

/// What the agent changed, in the user's words.
fn adjustment_note(register: &Value, changes: &[Value]) -> String {
    let parts: Vec<String> = changes
        .iter()
        .map(|change| {
            let id = change["id"].as_str().unwrap_or("");
            let old = register["processes"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|p| p["id"] == id)
                .and_then(|p| p["name"].as_str());
            let name = old
                .or_else(|| change["name"].as_str())
                .unwrap_or("registret");
            if change["remove"] == true {
                return format!("”{name}” togs bort");
            }
            if old.is_none() && !id.is_empty() {
                return format!("”{name}” lades till");
            }
            let fields: Vec<&str> = change
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(key, _)| match key.as_str() {
                    "id" => None,
                    "name" => Some("namn"),
                    "parent" => Some("område"),
                    "input" => Some("indata"),
                    "output" => Some("utdata"),
                    "handovers" => Some("överlämningar"),
                    "kind" => Some("typ"),
                    _ => Some("uppgifter"),
                })
                .collect();
            format!("”{name}”: {} rättade", fields.join(", "))
        })
        .collect();
    format!("{}.", parts.join("; "))
}

/// A correction of the register after the pilot approval: laid over it, and the work list
/// follows.
async fn adjust_register<P: LlmProvider, B: Backend>(
    d: &Drive<'_, P, B>,
    changes: &[Value],
) -> Result<(), String> {
    let (store, run_id) = (d.store, d.job.run_id.as_str());
    let err = |error: crate::ims_run::StoreError| error.to_string();
    let view = store.view(run_id).map_err(err)?.ok_or("run not found")?;
    let before = context::register_value(store, &view).ok_or("there is no register")?;
    let mut after = before.clone();
    super::register::apply_changes(&mut after, changes)?;
    let processes = after["processes"]
        .as_array()
        .filter(|v| !v.is_empty())
        .ok_or("the register needs processes")?;
    // Only what the change itself breaks: the register was approved as it is.
    if let Some(problem) = super::register::structure_error(processes)
        && before["processes"]
            .as_array()
            .is_some_and(|old| super::register::structure_error(old).is_none())
    {
        return Err(problem);
    }
    let items = store.work_items(run_id).map_err(err)?;
    if let Some(active) = items.iter().find(|item| item.status == "active")
        && active.kind != "L0"
        && !processes.iter().any(|p| p["id"] == active.id.as_str())
    {
        return Err(format!(
            "{} is being built: finish it before it is taken away",
            active.name
        ));
    }
    let renamed: Vec<Value> = processes
        .iter()
        .filter(|p| {
            !before["processes"]
                .as_array()
                .is_some_and(|old| old.iter().any(|o| o["name"] == p["name"]))
        })
        .cloned()
        .collect();
    if !renamed.is_empty() {
        let decided = store.decided_languages(run_id).map_err(err)?;
        let language = register_language(&after, &decided)?;
        if let Some(problem) =
            register_name_problems(d.backend, &renamed, &language, d.call_timeout).await?
        {
            return Err(problem);
        }
    }
    // A built process that is taken away leaves its model in the repository, outside the tree.
    let left: Vec<&super::store::WorkItem> = items
        .iter()
        .filter(|item| item.kind != "L0" && item.model_id.is_some())
        .filter(|item| !processes.iter().any(|p| p["id"] == item.id.as_str()))
        .collect();
    let mut note = adjustment_note(&before, changes);
    for item in &left {
        note.push_str(&format!(
            " Modellen ”{}” finns kvar i repot utan plats i registret.",
            item.name
        ));
    }
    let left: Vec<&str> = left
        .iter()
        .filter_map(|item| item.model_id.as_deref())
        .collect();
    let _ = store.activity(
        run_id,
        d.job.epoch,
        "register.adjusted",
        &note,
        json!({"changes": changes, "note": note, "left": left}),
    );
    store
        .sync_work_items(
            run_id,
            &super::register::with_approved_changes(
                processes.clone(),
                &store.decision_history(run_id).map_err(err)?,
            ),
        )
        .map_err(err)
}

/// Adds the business objects inside the flow to the scope: one an activity produces counts as
/// given out, one an activity works on as taken in.
fn add_passed_on(scope: &mut Value, flow: &Value) {
    let steps = flow["steps"]
        .as_array()
        .or_else(|| flow["data"]["steps"].as_array());
    for step in steps.into_iter().flatten() {
        if step["objectType"] != "BUSINESS_OBJECT" {
            continue;
        }
        for (side, key) in [("inputs", "secondaryOutputs"), ("outputs", "inputs")] {
            if step[side].as_array().is_some_and(|flows| !flows.is_empty())
                && let Some(scope) = scope.as_object_mut()
                && let Some(list) = scope.entry(key).or_insert_with(|| json!([])).as_array_mut()
            {
                list.push(json!({"title": step["title"]}));
            }
        }
    }
}

/// How the handovers of a flow compare with its model: the register's names that are a letter
/// off the model's, and those the model does not hold (`true`: what it takes in).
struct Unmatched {
    renamed: Vec<(String, String)>,
    missing: Vec<(bool, String)>,
}

/// The register names objects in the run's default language; the scope may answer in another,
/// so every name of an object counts.
fn unmatched(scope: &Value, taken: &[&str], given: &[&str]) -> Unmatched {
    let titles = |keys: &[&str]| -> Vec<String> {
        keys.iter()
            .flat_map(|key| scope[*key].as_array().into_iter().flatten())
            .flat_map(|object| {
                object["titles"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .chain(std::iter::once(&object["title"]))
            })
            .filter_map(|title| Some(title.as_str()?.trim().to_owned()))
            .collect()
    };
    let mut found = Unmatched {
        renamed: Vec::new(),
        missing: Vec::new(),
    };
    for (takes, objects, names) in [
        (true, taken, titles(&["inputs"])),
        (false, given, titles(&["outputs", "secondaryOutputs"])),
    ] {
        for object in objects {
            let wanted = object.trim().to_lowercase();
            if names.iter().any(|name| name.to_lowercase() == wanted) {
                continue;
            }
            // A name the register misspells by a letter is the object that is already there.
            match names
                .iter()
                .find(|name| one_letter_apart(&name.to_lowercase(), &wanted))
            {
                Some(name) => found.renamed.push(((*object).to_owned(), name.clone())),
                None => found.missing.push((takes, (*object).to_owned())),
            }
        }
    }
    found
}

/// What the model of a flow still lacks of its settled handovers, as the agent is told.
fn missing_objects(scope: &Value, taken: &[&str], given: &[&str]) -> Option<String> {
    let missing: Vec<String> = unmatched(scope, taken, given)
        .missing
        .iter()
        .map(|(takes, object)| {
            format!(
                "\"{object}\" as a business object the flow {}",
                if *takes { "takes in" } else { "gives out" }
            )
        })
        .collect();
    (!missing.is_empty()).then(|| {
        format!(
            "Add {} to the model, with a FLOW into or out of an activity, then finish again.",
            missing.join(" and ")
        )
    })
}

/// Whether a question offers ways to go on rather than asking yes or no.
fn asks_to_choose(text: &str) -> bool {
    let text = text.to_lowercase();
    text.contains("alternativ b")
        || text.contains("option b")
        || text
            .split_inclusive(['.', '?', '!', '\n', ':'])
            .filter(|sentence| sentence.ends_with('?'))
            .any(|sentence| {
                let sentence = sentence.trim_start_matches(|c: char| !c.is_alphabetic());
                sentence.starts_with("vilk") || sentence.starts_with("which")
            })
}

/// Equal, or in a longer name different by one letter written, left out or added.
fn one_letter_apart(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let (mut long, mut short): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if long.len() < short.len() {
        std::mem::swap(&mut long, &mut short);
    }
    if short.len() < 12 || long.len() - short.len() > 1 {
        return false;
    }
    let at = long.iter().zip(&short).take_while(|(x, y)| x == y).count();
    let skipped = usize::from(long.len() == short.len());
    long.get(at + 1..) == short.get(at + skipped..)
}

pub(super) fn offered<P: LlmProvider, B: Backend>(d: &Drive<'_, P, B>, tool: &str) -> bool {
    d.modelm8_tools.as_array().is_some_and(|tools| {
        tools
            .iter()
            .any(|offered| offered["function"]["name"] == tool)
    })
}

/// The review of a model just written; `None` leaves the agent to ask for it.
pub(super) async fn review_of<P: LlmProvider, B: Backend>(
    d: &Drive<'_, P, B>,
    handle: &RunHandle<'_, B>,
    view: &RunView,
    model: &str,
    overview_kind: Option<&str>,
) -> Option<Value> {
    let offered = d.modelm8_tools.as_array().is_some_and(|tools| {
        tools
            .iter()
            .any(|tool| tool["function"]["name"] == "review_process_model")
    });
    let repository = view.repository_id.as_deref().filter(|_| offered)?;
    let mut args = json!({"repositoryId": repository, "modelId": model})
        .as_object()
        .cloned()?;
    if let Some(kind) = overview_kind {
        args.insert("overviewKind".into(), json!(kind));
    }
    with_proper_names(handle.store, handle.run_id, &mut args);
    match handle.execute("review_process_model", args, true).await {
        Outcome::Done { result, .. } => match result {
            Value::String(text) => serde_json::from_str(&text).ok(),
            result => Some(result),
        },
        _ => None,
    }
}

/// Adds to a review the titles already declared proper names on the same model, so that the
/// agent does not have to repeat them each time the model is reviewed again. A name is not
/// carried to other models: there the same word may still need translating.
fn with_proper_names(store: &Store, run_id: &str, args: &mut Map<String, Value>) {
    let Some(model) = args.get("modelId").and_then(Value::as_str) else {
        return;
    };
    let mut names = match args.get("unchangedTitles") {
        Some(Value::Array(names)) => names.clone(),
        None | Some(Value::Null) => Vec::new(),
        // Left as it is, for modelM8 to say what is wrong with it.
        Some(_) => return,
    };
    for name in store.proper_names(run_id, model) {
        let name = Value::String(name);
        if !names.contains(&name) {
            names.push(name);
        }
    }
    if !names.is_empty() {
        args.insert("unchangedTitles".into(), Value::Array(names));
    }
}

/// A review as the agent reads it. Left out are the general advice and the lists of every
/// symbol and title, which JAIne keeps and which filled most of the history.
fn review_for_model(review: &Value) -> Value {
    let mut review = match review {
        Value::String(text) => match serde_json::from_str::<Value>(text) {
            Ok(review) => review,
            Err(_) => return Value::String(text.clone()),
        },
        review => review.clone(),
    };
    if let Some(review) = review.as_object_mut() {
        for advice in ["methodologyNotes", "nextSuggestedTools"] {
            review.remove(advice);
        }
        if let Some(check) = review
            .get_mut("translations")
            .and_then(Value::as_object_mut)
        {
            check.remove("symbolIds");
            check.remove("forms");
        }
    }
    review
}

fn review_message(mut view: Value, recorded: bool) -> String {
    let text = view.to_string();
    if recorded
        && text.len() < MAX_TOOL_TEXT
        && let Some(object) = view.as_object_mut()
        && !object.contains_key("jaineRegistration")
    {
        object.insert("jaineRegistration".into(), json!(RECORDED));
        let annotated = view.to_string();
        if annotated.len() <= MAX_TOOL_TEXT {
            return annotated;
        }
    }
    clip(&text, MAX_TOOL_TEXT)
}

#[test]
fn registration_notice_requires_a_saved_model_and_room_for_the_entire_review() {
    let review = json!({"modelId":"m","summary":{"warningCount":1}});
    assert_eq!(review_message(review.clone(), false), review.to_string());
    let shown: Value = serde_json::from_str(&review_message(review, true)).unwrap();
    assert_eq!(shown["jaineRegistration"], RECORDED);
    assert_eq!(shown["summary"]["warningCount"], 1);
    let large = json!({"findings":"a".repeat(MAX_TOOL_TEXT-32)});
    assert_eq!(review_message(large.clone(), true), large.to_string());
}

/// The write's result and its review in one answer, without the general advice both carry.
/// The placed symbols are long and needed least, so they come last.
fn written_and_reviewed(written: &Value, review: &Value) -> String {
    let mut data = written
        .get("data")
        .cloned()
        .unwrap_or_else(|| written.clone());
    let placed = data
        .as_object_mut()
        .and_then(|data| data.remove("placed"))
        .unwrap_or(Value::Null);
    let review = review_for_model(review);
    format!(
        "{{\"data\":{data},\n\"review\":{review},\n\"placed\":{placed}}}\nJAIne has run review_process_model on the result above; run it again only after you change the model."
    )
}

/// Passed, symbols on the model and declared proper names from a review's `translations`.
pub(crate) fn translations_of(result: &Value) -> Option<(bool, Vec<String>, Vec<String>)> {
    let parsed;
    let object = match result {
        Value::String(text) => {
            parsed = serde_json::from_str::<Value>(text).ok()?;
            &parsed
        }
        other => other,
    };
    let check = object.get("translations")?;
    let list = |key: &str| -> Vec<String> {
        check
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .take(10_000)
            .collect()
    };
    Some((
        check.get("passed")?.as_bool()?,
        list("symbolIds"),
        list("unchangedProperNames"),
    ))
}

fn review_errors_of(result: &Value) -> Option<(String, i64, i64)> {
    let parsed;
    let object = match result {
        Value::String(text) => {
            parsed = serde_json::from_str::<Value>(text).ok()?;
            &parsed
        }
        other => other,
    };
    let errors = object.pointer("/summary/errorCount")?.as_i64()?;
    let warnings = object.pointer("/summary/warningCount")?.as_i64()?;
    let model = object.get("modelId")?.as_str()?.to_owned();
    Some((model, errors, warnings))
}

/// The language the register's process names are written in: the decided default language
/// once there is one, else the one the register states. Both, when given, are the same.
fn register_language(register: &Value, decided: &[String]) -> Result<String, String> {
    let stated = register
        .get("language")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|l| !l.is_empty());
    match (decided.first(), stated) {
        (Some(first), Some(stated)) if !super::languages::same_language(first, stated) => Err(format!(
            "the register says its names are in {stated}, but the default language of the run is {first}. Write every process name in {first}, set \"language\": \"{first}\" and save the register again."
        )),
        (Some(first), _) => Ok(first.clone()),
        (None, Some(stated)) => Ok(stated.to_owned()),
        (None, None) => Err("register needs \"language\": the default language of the repository, the first one in the assignment (for example \"sv_SE\"). Every process name is written in it.".into()),
    }
}

/// The ids of the register entries whose names were refused.
fn entries_named(processes: &[Value], issues: &[Value]) -> String {
    let refused: std::collections::HashSet<&str> = issues
        .iter()
        .filter_map(|issue| issue["title"].as_str())
        .collect();
    processes
        .iter()
        .filter(|p| {
            let name = p.get("name").and_then(Value::as_str).unwrap_or_default();
            refused.contains(name.trim())
                || super::register::business_objects(p)
                    .iter()
                    .any(|object| refused.contains(object))
        })
        .filter_map(|p| {
            Some(format!(
                "{} = \"{}\"",
                p.get("id").and_then(Value::as_str)?,
                p.get("name").and_then(Value::as_str)?
            ))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The register's names that break modelM8's naming rules for processes, all in one message.
/// The main map (L0) is the management system's name and is checked only for its language.
async fn register_name_problems<B: Backend>(
    backend: &B,
    processes: &[Value],
    language: &str,
    timeout: Duration,
) -> Result<Option<String>, String> {
    const UNCHECKED: &str = "modelM8 could not check the process names (check_titles). Try again; the register is not recorded until its names are checked.";
    let titles: Vec<Value> = processes
        .iter()
        .filter_map(|p| {
            let name = p.get("name").and_then(Value::as_str)?.trim();
            let kind = if p.get("level").and_then(Value::as_str) == Some("L0") {
                "processMap"
            } else {
                "process"
            };
            Some(json!({"title": name, "objectType": kind}))
        })
        // What a core flow hands over becomes business objects on the main process map.
        .chain(
            processes
                .iter()
                .flat_map(super::register::business_objects)
                .map(|name| json!({"title": name, "objectType": "businessObject"})),
        )
        .collect();
    let issues = super::names::check(backend, titles, language, timeout)
        .await
        .map_err(|()| UNCHECKED)?;
    if issues.is_empty() {
        return Ok(None);
    }
    let lines = super::names::listed(&issues);
    Ok(Some(format!(
        "the register is not recorded: {} name(s) break modelM8's naming rules. A process is named with an infinitive verb and a noun, 2-4 words, in {language}, never the heading of a source as it stands and never two names joined with '/' or '&'. Rename only these, keeping the ids:\n{}\nThe entries with these names: {}",
        lines.len(),
        lines.join("\n"),
        entries_named(processes, &issues)
    )))
}

/// Why the pilot choice does not name a process of the register, with the id to use.
fn pilot_process_problem(scope: &Value, register: &[Value]) -> Option<String> {
    let ids: Vec<&str> = register.iter().filter_map(|p| p["id"].as_str()).collect();
    if scope["processId"]
        .as_str()
        .is_some_and(|id| ids.contains(&id))
    {
        return None;
    }
    let by_name =
        context::process_named(register, scope["pilotTitle"].as_str().unwrap_or_default());
    Some(match by_name {
        Some(id) => format!(
            "pilot_scope needs \"processId\": the register id of the pilot process. The pilot \"{}\" is the register's {id}; save the pilot_scope again with \"processId\": \"{id}\".",
            scope["pilotTitle"].as_str().unwrap_or_default()
        ),
        None => "pilot_scope needs \"processId\": the register id of the pilot process, one of the register's ids, and a pilotTitle that is that process's name. Save the pilot_scope again.".into(),
    })
}

/// The field a plan item's evidence must have for JAIne to use it later.
fn evidence_shape(item: &str) -> Option<(&'static str, &'static str)> {
    Some(match item {
        "pilot_scope" => ("pilotTitle", r#"{"pilotTitle":"…","processId":"…"}"#),
        "pilot_approval" => (
            "decisions",
            r#"{"pilotBuildArtifactId":"…","pilotReviewDecisionId":"…","feedbackDecisionIds":[],"feedbackMessageSeqs":[],"decisions":[]}"#,
        ),
        "build" => (
            "processes",
            r#"{"processes":[{"processId":"…","modelId":"…"}]}"#,
        ),
        "review" => (
            "models",
            r#"{"models":[{"modelId":"…","errors":0,"warnings":0}]}"#,
        ),
        _ => return None,
    })
}

/// Writes the changes into the register saved as this artifact, as a new version of it.
fn correct_register<P: LlmProvider, B: Backend>(
    d: &Drive<'_, P, B>,
    artifact_id: &str,
    changes: &[Value],
) -> Result<String, String> {
    let (store, run_id, epoch) = (d.store, d.job.run_id.as_str(), d.job.epoch);
    let err = |error: crate::ims_run::StoreError| error.to_string();
    if context::pilot_approved(store, run_id) {
        return Err(REGISTER_LOCKED.into());
    }
    let (found, content, refs) = store
        .artifact(run_id, artifact_id)
        .map_err(err)?
        .ok_or("no such artifact")?;
    let content = store
        .artifact_by_name(run_id, &found.name)
        .map_err(err)?
        .map_or(content, |(_, newest)| newest);
    let mut value: Value = serde_json::from_str(&content)
        .map_err(|_| "the register is not JSON yet: save it whole first")?;
    super::register::apply_changes(&mut value, changes)?;
    let saved = store
        .save_artifact(
            run_id,
            epoch,
            &found.name,
            &found.kind,
            &value.to_string(),
            &refs,
        )
        .map_err(err)?;
    Ok(saved.artifact_id)
}

/// Settles how the processes of the areas hang together and writes it
/// into the register as a new version of its artifact.
pub(super) async fn link_areas<P: LlmProvider, B: Backend>(
    d: &Drive<'_, P, B>,
    artifact_id: &str,
) -> Result<Option<String>, String> {
    let (store, run_id, epoch) = (d.store, d.job.run_id.as_str(), d.job.epoch);
    let err = |error: crate::ims_run::StoreError| error.to_string();
    let (found, content, refs) = store
        .artifact(run_id, artifact_id)
        .map_err(err)?
        .ok_or("no such artifact")?;
    let mut value: Value = serde_json::from_str(&content).map_err(|e| e.to_string())?;
    if !super::chains::has_open(&value) || !d.provider.answers_by_schema() {
        return Ok(None);
    }
    let inventory = store.inventory(run_id).map_err(err)?;
    let progress = |at: usize, of: usize| {
        let _ = store.activity(
            run_id,
            epoch,
            "step.progress",
            &format!("Tar reda på hur processerna hänger ihop (del {at} av {of})"),
            json!({}),
        );
    };
    let view = store.view(run_id).map_err(err)?.ok_or("missing run")?;
    let questions = super::structured::Questions {
        provider: d.provider,
        job: d.job,
        agent: &view.agent,
        role: context::reasoning_role(store, &view),
    };
    let (settled, left) = super::chains::link(&questions, &mut value, &inventory, &progress).await;
    if d.job.cancel.is_cancelled() {
        return Err("the run was stopped".into());
    }
    if left > 0 {
        let _ = store.activity(
            run_id,
            epoch,
            "context.warning",
            &format!(
                "Inget svar om hur processerna hänger ihop i {left} delar: de översikterna byggs som registret säger."
            ),
            json!({}),
        );
    }
    if settled == 0 {
        return Ok(None);
    }
    let saved = store
        .save_artifact(
            run_id,
            epoch,
            &found.name,
            &found.kind,
            &value.to_string(),
            &refs,
        )
        .map_err(err)?;
    Ok(Some(saved.artifact_id))
}

/// Everything a register must hold before it is recorded.
async fn check_register<P: LlmProvider, B: Backend>(
    d: &Drive<'_, P, B>,
    artifact_id: &str,
) -> Result<(), String> {
    let (store, run_id) = (d.store, d.job.run_id.as_str());
    let err = |error: crate::ims_run::StoreError| error.to_string();
    let (_, content, _) = store
        .artifact(run_id, artifact_id)
        .map_err(err)?
        .ok_or("no such artifact")?;
    let value: Value = serde_json::from_str(&content).map_err(|_| {
        let problem = json_problem(&content).unwrap_or_else(|| "not a JSON object".into());
        format!(
            "register must be JSON, but it is {problem}. Save it again as one JSON object (a large one in parts with append, which are joined as sent) with every process, whatever its level, in \"processes\" and no headings, lists or other text before or after the object."
        )
    })?;
    let processes = value
        .get("processes")
        .and_then(Value::as_array)
        .filter(|v| !v.is_empty())
        .ok_or("register needs a nonempty processes list")?;
    if let Some(problem) = super::register::new_register_error(processes) {
        return Err(problem);
    }
    // A process exists once; found twice, it is merged before it is built twice.
    if !context::pilot_approved(store, run_id) {
        let mut names = std::collections::HashSet::new();
        if let Some(twice) = processes
            .iter()
            .filter_map(|p| p["name"].as_str())
            .find(|name| !names.insert(name.trim().to_lowercase()))
        {
            return Err(format!(
                "two entries are named \"{twice}\": a process exists once. Merge them into one, under the area it belongs to, with the sourceIds of both"
            ));
        }
    }
    // The structure rests on the flows found in the sources. The user's approved
    // register is not judged again.
    if !context::pilot_approved(store, run_id) {
        let inventory = store.inventory(run_id).map_err(err)?;
        if let Some(problem) = super::inventory::register_error(&value, &inventory) {
            return Err(format!(
                "the register does not rest on the flow inventory: {problem}"
            ));
        }
    }
    let current = store.view(run_id).map_err(err)?.ok_or("run not found")?;
    // A newer version of the artifact makes the recorded one stale, not open to replacement.
    let recorded = current
        .plan_items
        .iter()
        .find(|i| i.id == "register")
        .and_then(|i| i.artifact_id.as_deref());
    if recorded.is_some_and(|id| id != artifact_id) && context::pilot_approved(store, run_id) {
        return Err(REGISTER_LOCKED.into());
    }
    let mut refs = Vec::new();
    let mut process_ids = std::collections::HashSet::new();
    for process in processes {
        let id = process
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or("each process needs an id")?;
        if !process_ids.insert(id)
            || process
                .get("name")
                .and_then(Value::as_str)
                .is_none_or(|name| name.trim().is_empty())
        {
            return Err("each process needs a unique id and a name".into());
        }
        let ids = process
            .get("sourceIds")
            .and_then(Value::as_array)
            .filter(|v| !v.is_empty())
            .ok_or("each process needs sourceIds")?;
        for id in ids {
            refs.push(
                id.as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or("invalid source id")?
                    .to_owned(),
            );
        }
    }
    let view = store.view(run_id).map_err(err)?.ok_or("run not found")?;
    d.sources
        .validate_refs(d.data, &view.project_id, &view.source_manifest_id, &refs)?;
    // The names go into every model, so they are checked here, before any is used.
    if !context::pilot_approved(store, run_id) {
        let decided = store.decided_languages(run_id).map_err(err)?;
        let language = register_language(&value, &decided)?;
        if let Some(problem) =
            register_name_problems(d.backend, processes, &language, d.call_timeout).await?
        {
            return Err(problem);
        }
    }
    Ok(())
}

/// JAIne always uses the latest draft, so the agent is not shown which version it is.
fn without_version(mut result: Value) -> Value {
    if let Some(result) = result.as_object_mut() {
        result.remove("revision");
        result.remove("fingerprint");
    }
    result
}

/// Whether a process has a draft with something in it. An empty one is as good as none.
fn drafted(store: &Store, run: &str, process: &str) -> Result<bool, String> {
    let saved = store
        .active_proposal(run, process)
        .map_err(|e| e.to_string())?;
    let Some(view) = store.view(run).map_err(|e| e.to_string())? else {
        return Ok(false);
    };
    let saved_input = store
        .ims_result(run, &format!("draft-input/{process}"))
        .map_err(|e| e.to_string())?;
    Ok(saved.is_some_and(|(state, draft)| {
        if state.payload["manifest"] != view.source_manifest_id {
            return false;
        }
        if let Some(entry) = context::register_entries(store, &view)
            .and_then(|v| v.into_iter().find(|e| e["id"] == process))
            && saved_input.as_ref().map_or_else(
                || draft["title"] != entry["name"],
                |v| v.payload["entry"] != entry,
            )
        {
            return false;
        }

        draft["activities"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
    }))
}

/// The detail flow that is to be drafted now. The pilot comes first, once it is chosen. The
/// others wait until the user has approved it, and are then drafted when their turn comes.
pub(super) fn draft_wanted(store: &Store, view: &RunView) -> Option<String> {
    if !store.detail_enabled(&view.run_id).unwrap_or(false) {
        return None;
    }
    let entries = context::register_entries(store, view)?;
    let id = if context::pilot_approved(store, &view.run_id) {
        let active = store.active_work_item(&view.run_id).ok().flatten()?;
        (active.form == "detail").then_some(active.id)?
    } else {
        context::pilot_process(&context::chosen_pilot(store, view)?, &entries)?
    };
    if let Ok(Some(active)) = store.active_work_item(&view.run_id)
        && active.id == id
        && active.parent.as_ref().is_some_and(|parent| {
            entries
                .iter()
                .any(|e| e["id"] == *parent && e["kind"] == "detail")
        })
    {
        return Some(id);
    }
    entries
        .iter()
        .any(|e| e["id"] == id.as_str() && e["kind"] == "detail")
        .then_some(id)
}

/// A run stopped during a draft goes on with it when it starts again.
pub(super) fn draft_missing(store: &Store, view: &RunView) -> bool {
    view.pending_decision.is_none()
        && draft_wanted(store, view).is_some_and(|id| {
            drafted(store, &view.run_id, &id).is_ok_and(|filled| {
                !filled || super::descriptions::incomplete(store, &view.run_id, &id)
            })
        })
}

/// Drafts the detail flow that is wanted now, unless it has a draft, and reviews it as it is
/// to be drawn. `None` when no flow is wanted yet.
async fn draft_next<P: LlmProvider, B: Backend>(
    d: &Drive<'_, P, B>,
) -> Result<Option<Value>, String> {
    let run = &d.job.run_id;
    let err = |e: super::StoreError| e.to_string();
    let view = d.store.view(run).map_err(err)?.ok_or("missing run")?;
    let Some(id) = draft_wanted(d.store, &view) else {
        return Ok(None);
    };
    let (backend, limit) = (d.backend, d.call_timeout);
    let progress = |line: &str| {
        let _ = d
            .store
            .activity(run, d.job.epoch, "step.progress", line, json!({}));
    };
    let mut result = json!({"processId":id});
    let name = context::register_entries(d.store, &view)
        .and_then(|all| all.into_iter().find(|e| e["id"] == id.as_str()))
        .and_then(|e| e["name"].as_str().map(str::to_owned))
        .unwrap_or_else(|| id.clone());
    if !drafted(d.store, run, &id)? {
        progress(&if context::pilot_approved(d.store, run) {
            format!("Tar fram detaljförslag: {name}")
        } else {
            format!("Tar fram detaljförslag för piloten: {name}")
        });
        let rules = |titles: Vec<Value>,
                     language: String|
         -> std::pin::Pin<Box<dyn Future<Output = _> + Send + '_>> {
            Box::pin(
                async move { super::detail::broken_names(backend, titles, &language, limit).await },
            )
        };
        let made = super::detail::generate(d.job, d.provider, &id, &[], &rules).await;
        if d.job.cancel.is_cancelled() {
            return Err("Körningen stoppades.".into());
        }
        if let Err(reason) = made {
            if super::detail::invalid_graph(&reason) {
                return Err(reason);
            }
            result["generationFailed"] = json!(reason);
            return Ok(Some(result));
        }
    }
    // Also for a draft made before: what is answered already is not asked again.
    progress(&format!("Granskar överlämningar för {name}"));
    if let Err(reason) = super::identity::resolve(d.job, d.provider).await {
        result["identityUnavailable"] = json!(reason);
    } else if let Err(reason) = super::handover_review::resolve(d.job, d.provider).await {
        result["handoversUnavailable"] = json!(reason);
    }
    if d.job.cancel.is_cancelled() {
        return Err("Körningen stoppades.".into());
    }
    super::descriptions::prepare_checked(d.job, d.provider, d.backend, d.call_timeout, &id).await?;
    progress(&format!("Granskar detaljförslag för {name}"));
    // Reviewed last: a handover may just have given it a new revision.
    match super::proposal_review::review(d.job, backend, limit, &id).await {
        Ok(report) => result["valid"] = report["ok"].clone(),
        Err(reason) => result["validationUnavailable"] = json!(reason),
    }
    Ok(Some(result))
}

#[allow(clippy::too_many_arguments)] // the loop state one tool call reads and updates
async fn run_tool<P: LlmProvider, B: Backend>(
    d: &Drive<'_, P, B>,
    mode: Mode,
    name: &str,
    args: &Map<String, Value>,
    trace: inference::ToolTrace,
    reads: &str,
    wrote_since_read: bool,
    models_with_open_errors: usize,
    settled: &mut bool,
    reconcile_reads: &mut usize,
    single_call: bool,
) -> Result<String, String> {
    let (store, run_id, epoch) = (d.store, d.job.run_id.as_str(), d.job.epoch);
    let text = |key: &str| {
        args.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|t| !t.is_empty())
    };
    let need = |key: &str| text(key).ok_or_else(|| format!("{key} is required"));
    let err = |e: super::StoreError| e.to_string();
    if matches!(
        name,
        "ims_save_artifact"
            | "ims_generate_detail"
            | "ims_review_detail"
            | "ims_draw_detail"
            | "ims_catalog"
            | "ims_handovers"
            | "ims_record_plan_item"
            | "ims_request_decision"
            | "ims_record_model"
            | "ims_work_item"
            | "ims_flow_inventory"
            | "ims_information_need"
            | "ims_save_checkpoint"
    ) && store.delivery_approved_current(run_id)
    {
        return Err(super::gate::FINISHED.into());
    }
    match name {
        "ims_report_step" => {
            store
                .report_step(run_id, epoch, need("step")?)
                .map_err(err)?;
            Ok(json!({"ok": true}).to_string())
        }
        "ims_review_detail"
            if mode != Mode::Reconcile && store.detail_enabled(run_id).map_err(err)? =>
        {
            let process = need("processId")?;
            let view = store.view(run_id).map_err(err)?.ok_or("run not found")?;
            if draft_wanted(store, &view).as_deref() != Some(process) {
                return Err("only the current detail may be reviewed".into());
            }
            if let Some(change) = args.get("correction") {
                super::proposal_review::correct(d.job, process, change)?;
            }
            super::descriptions::prepare_checked(
                d.job,
                d.provider,
                d.backend,
                d.call_timeout,
                process,
            )
            .await?;
            super::proposal_review::review(d.job, d.backend, d.call_timeout, process)
                .await
                .map(|v| without_version(v).to_string())
        }
        "ims_draw_detail"
            if mode != Mode::Reconcile && store.detail_enabled(run_id).map_err(err)? =>
        {
            let handle = RunHandle {
                store,
                backend: d.backend,
                run_id,
                epoch,
                call_timeout: d.call_timeout,
            };
            let view = store.view(run_id).map_err(err)?.ok_or("missing run")?;
            let active = store.active_work_item(run_id).map_err(err)?;
            let (id, bound) = if let Some(item) = active {
                if item.form != "detail" {
                    return Err("active item is not a detail".into());
                }
                (item.id, item.model_id)
            } else {
                (
                    draft_wanted(store, &view).ok_or("missing active detail")?,
                    store.pilot_binding(run_id).map_err(err)?,
                )
            };
            let process = id.as_str();
            let model = bound
                .as_deref()
                .ok_or("Create the missing empty process model first.")?;
            if args.get("processId").is_some_and(|v| v != process)
                || args.get("modelId").is_some_and(|v| v != model)
            {
                return Err("wrong detail target".into());
            }
            if super::descriptions::incomplete(store, run_id, process) {
                return Err("The detail is missing reviewed language fields. Call ims_review_detail before drawing.".into());
            }
            // A handover may have renamed something in the draft after its review.
            if !super::proposal_review::reviewed(store, run_id, process)? {
                super::proposal_review::review(d.job, d.backend, d.call_timeout, process).await?;
            }
            let (_, draft) = super::proposal_review::ready(store, run_id, process)?;
            let title = super::proposal::field(&draft, "title");
            let _ = store.activity(
                run_id,
                epoch,
                "step.progress",
                &format!("Ritar och läser tillbaka {title}"),
                json!({"processId":process}),
            );
            if d.job.cancel.is_cancelled() {
                return Err("Körningen stoppades.".into());
            }
            let outcome = super::proposal_review::draw(&handle, process, model).await?;
            if let Outcome::Unknown { reason, .. } = &outcome {
                let _ = store.block(
                    run_id,
                    epoch,
                    &format!("Oklart om en ändring blev gjord ({reason}). Inga fler ändringar före kontroll."),
                    json!({}),
                );
                *settled = true;
            }
            if let Outcome::Refused { reason } = outcome {
                return Err(reason);
            }
            Ok(outcome.for_model(name))
        }
        "ims_catalog"
            if mode != Mode::Reconcile && store.detail_enabled(run_id).map_err(err)? =>
        {
            super::identity::call(d.job, d.provider, args).await
        }
        "ims_handovers"
            if mode != Mode::Reconcile && store.detail_enabled(run_id).map_err(err)? =>
        {
            super::handover_review::call(d.job, d.provider, args).await
        }
        "ims_generate_detail" if mode != Mode::Reconcile => {
            let process = need("processId")?;
            let refs: Vec<String> = serde_json::from_value(
                args.get("additionalSourceIds")
                    .cloned()
                    .unwrap_or(json!([])),
            )
            .map_err(|_| "invalid source list")?;
            let view = store.view(run_id).map_err(err)?.ok_or("run not found")?;
            if draft_wanted(store, &view).as_deref() != Some(process) {
                return Err("only the current detail or selected pilot may be drafted".into());
            }
            if drafted(store, run_id, process)?
                && (refs.is_empty() || super::detail::same_extras(store, run_id, process, &refs))
            {
                return Ok(draft_next(d).await?.unwrap_or_default().to_string());
            }
            let (backend, limit) = (d.backend, d.call_timeout);
            let rules = |titles: Vec<Value>,
                         language: String|
             -> std::pin::Pin<Box<dyn Future<Output = _> + Send + '_>> {
                Box::pin(async move {
                    super::detail::broken_names(backend, titles, &language, limit).await
                })
            };
            let mut result = without_version(
                super::detail::generate(d.job, d.provider, process, &refs, &rules).await?,
            );
            // The draft is saved whether or not its identities can be judged now.
            let identity = match super::identity::resolve(d.job, d.provider).await {
                Ok(()) => super::identity::of_process(d.job, process),
                Err(reason) => Err(reason),
            };
            match identity {
                Ok(identity) => result["identity"] = identity,
                Err(reason) => result["identityUnavailable"] = json!(reason),
            }
            // Identities first: a handover joins two drafts through one catalog entry.
            match super::handover_review::resolve(d.job, d.provider).await {
                Ok(report) => {
                    result["handovers"] = super::handover_review::of_process(report, process)
                }
                Err(reason) => result["handoversUnavailable"] = json!(reason),
            }
            super::descriptions::prepare_checked(
                d.job,
                d.provider,
                d.backend,
                d.call_timeout,
                process,
            )
            .await?;
            // Last: a handover may just have renamed something in the draft.
            match super::proposal_review::review(d.job, d.backend, d.call_timeout, process).await {
                Ok(review) => result["validation"] = without_version(review),
                Err(reason) => result["validationUnavailable"] = json!(reason),
            }
            Ok(result.to_string())
        }
        "ims_save_artifact" => {
            let refs = args.get("sourceRefs").cloned().unwrap_or(json!([]));
            let refs_array = refs.as_array().ok_or("sourceRefs must be an array")?;
            let source_ids: Vec<String> = refs_array
                .iter()
                .map(|value| {
                    value
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .ok_or("invalid source reference")
                })
                .collect::<Result<_, _>>()?;
            let view = store.view(run_id).map_err(err)?.ok_or("run not found")?;
            let mut artifacts = Vec::new();
            let mut sources = Vec::new();
            for id in source_ids {
                if store.artifact(run_id, &id).map_err(err)?.is_some() {
                    artifacts.push(id)
                } else {
                    sources.push(id)
                }
            }
            if view.instruction_version == "ims-plan-v3" {
                d.sources.validate_refs(
                    d.data,
                    &view.project_id,
                    &view.source_manifest_id,
                    &sources,
                )?;
            }
            let refs = json!(sources);
            let mut content = args
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            if args.get("append").and_then(Value::as_bool) == Some(true)
                && let Some((_, earlier)) =
                    store.artifact_by_name(run_id, need("name")?).map_err(err)?
            {
                content.insert_str(0, &earlier);
            }
            if context::pilot_approved(store, run_id)
                && let Some(pilot) = view
                    .plan_items
                    .iter()
                    .find(|i| i.id == "pilot_build")
                    .and_then(|i| i.artifact_id.as_deref())
                && store
                    .artifact(run_id, pilot)
                    .map_err(err)?
                    .is_some_and(|(found, _, _)| found.name == need("name").unwrap_or_default())
            {
                return Err(PILOT_LOCKED.into());
            }
            if context::pilot_approved(store, run_id)
                && let Some(register) = view
                    .plan_items
                    .iter()
                    .find(|i| i.id == "register")
                    .and_then(|i| i.artifact_id.as_deref())
                && store
                    .artifact(run_id, register)
                    .map_err(err)?
                    .is_some_and(|(found, _, _)| found.name == need("name").unwrap_or_default())
            {
                return Err(REGISTER_LOCKED.into());
            }
            let saved = store
                .save_artifact(run_id, epoch, need("name")?, need("kind")?, &content, &refs)
                .map_err(err)?;
            let mut answer =
                json!({"ok": true, "artifactId": saved.artifact_id, "version": saved.version});
            if !artifacts.is_empty() {
                answer["leftOutOfSourceRefs"] = json!(artifacts);
                answer["note"] = json!("Those are artifacts, not source documents.");
            }
            // Saved all the same: a large artifact is written in parts with append.
            if let Some(problem) = json_problem(&content) {
                answer["warning"] = json!(format!(
                    "Saved, but the content is {problem}. If parts are still to come, add them with append. Otherwise save the whole artifact again as one JSON value with nothing before or after it."
                ));
            }
            Ok(answer.to_string())
        }
        "ims_read_artifact" => {
            let name = need("name")?;
            let version = match args.get("version") {
                Some(value) => value.as_i64().filter(|v| *v > 0).ok_or("invalid version")?,
                None => match store.artifact_by_name(run_id, name).map_err(err)? {
                    Some(found) => found.0.version,
                    None => {
                        let view = store.view(run_id).map_err(err)?.ok_or("run not found")?;
                        let names: std::collections::BTreeSet<&str> =
                            view.artifacts.iter().map(|a| a.name.as_str()).collect();
                        return Err(format!(
                            "no such artifact; saved: {}",
                            names.into_iter().collect::<Vec<_>>().join(", ")
                        ));
                    }
                },
            };
            let (meta, content, refs) = store
                .artifact_version(run_id, name, version)
                .map_err(err)?
                .ok_or("no such artifact version")?;
            let (content, next) = page(&content, args)?;
            Ok(json!({"artifactId": meta.artifact_id, "version": version, "sourceRefs": refs, "content": content, "nextOffset": next}).to_string())
        }
        "ims_read_decisions" => {
            let text = Value::Array(store.decision_history(run_id).map_err(err)?).to_string();
            let (content, next) = page(&text, args)?;
            Ok(json!({"decisions": content, "nextOffset": next}).to_string())
        }
        "ims_source_coverage" => {
            match need("action")? {
                "list" => {}
                "exclude" => store
                    .exclude_source(run_id, epoch, need("sourceId")?, Some(need("reason")?))
                    .map_err(err)?,
                "reopen" => store
                    .exclude_source(run_id, epoch, need("sourceId")?, None)
                    .map_err(err)?,
                _ => return Err("use list, exclude or reopen".into()),
            }
            let mut result = json!(store.coverage(run_id).map_err(err)?);
            if let Some(list) = result["exceptions"].as_array_mut() {
                list.truncate(10);
            }
            Ok(result.to_string())
        }
        "ims_flow_inventory" => {
            let source_id = need("sourceId")?;
            let name = store
                .sources_read(run_id)
                .map_err(err)?
                .into_iter()
                .find(|(id, _)| id == source_id)
                .map(|(_, name)| name);
            let progress = store.source_progress(run_id, source_id).map_err(err)?;
            let no_flows_given = args
                .get("flows")
                .and_then(Value::as_array)
                .is_none_or(Vec::is_empty);
            if !progress.complete
                && !(progress.failed
                    && no_flows_given
                    && store.coverage(run_id).map_err(err)?.is_none())
            {
                return Err(format!(
                    "read the whole source first: ims_source_read sourceId {source_id} offset {}",
                    progress.upto
                ));
            }
            let taken = store
                .inventory(run_id)
                .map_err(err)?
                .iter()
                .filter(|source| source.source_id != source_id)
                .flat_map(|source| source.flows.iter().map(|flow| flow.id.clone()))
                .collect();
            let (flows, no_flows) = super::inventory::parse(&Value::Object(args.clone()), &taken)?;
            let count = flows.len();
            let source = super::inventory::Inventoried {
                source_id: source_id.to_owned(),
                name: name.unwrap_or_else(|| source_id.to_owned()),
                flows,
                no_flows,
            };
            // Only a document not inventoried before gives a fresh context. When one is done
            // again, as after a message from the user, the other documents read for it would
            // be lost with the context, and the same one would be taken up over and over.
            let before = store
                .inventory(run_id)
                .map_err(err)?
                .into_iter()
                .find(|earlier| earlier.source_id == source_id);
            if before.as_ref() == Some(&source) {
                return Ok(json!({"ok": true, "flows": count, "unchanged": true,
                    "next": "This source is already saved exactly so. Go on with another one."})
                .to_string());
            }
            store.save_inventory(run_id, &source).map_err(err)?;
            let sources = store.inventory(run_id).map_err(err)?;
            let _ = store.activity(run_id, epoch, "inventory.saved", "Flöden i ett dokument noterade", json!({"sourceId": source_id, "flows": count, "sources": sources.len(), "flowsTotal": sources.iter().map(|s| s.flows.len()).sum::<usize>()}));
            Ok(json!({"ok": true, "flows": count, "contextRestart": before.is_none()}).to_string())
        }
        "ims_work_item" => {
            let view = store.view(run_id).map_err(err)?.ok_or("run not found")?;
            if view.instruction_version != "ims-plan-v3" || !context::pilot_approved(store, run_id)
            {
                return Err("the work list exists once the pilot is approved".into());
            }
            context::seed_work(store, &view);
            let shown = |item: &super::store::WorkItem| json!({"id": item.id, "name": item.name, "level": item.kind, "kind": item.form, "parent": item.parent, "band": item.band, "status": item.status, "modelId": item.model_id});
            use super::store::WorkAction;
            let action=match need("action")? {
                "list" => return Ok(json!({"workItems": store.work_items(run_id).map_err(err)?.iter().map(shown).collect::<Vec<_>>()}).to_string()),
                "next" => WorkAction::Next(text("itemId")),
                "finish" => WorkAction::Finish{model:need("modelId")?,explanation:text("warningsExplanation"),advance:single_call && mode != Mode::Reconcile},
                other => return Err(format!("\"{other}\" is not an action; use next, finish or list")),
            };
            if let WorkAction::Finish { model, .. } = &action
                && let Some(why) = handovers_missing(d, &view, model).await
            {
                return Err(why);
            }
            let mut change = store.change_work_item(run_id, epoch, action).map_err(err)?;
            // The main process map is JAIne's to build: the model decides nothing in it.
            let mut built = false;
            if change.active.as_ref().is_some_and(|item| item.kind == "L0") {
                match super::delivery::build_start_map(d, mode).await {
                    Ok(done) => built = done,
                    Err(why) => {
                        let _ = store.block(run_id, epoch, &why, json!({}));
                        return Err(why);
                    }
                }
                if built {
                    change.active = None;
                    change.remaining = store
                        .work_items(run_id)
                        .map_err(err)?
                        .iter()
                        .any(|item| item.status != "done");
                }
            }
            let mut result = json!({});
            if let Some(done) = &change.finished {
                result["finished"] = shown(done);
            }
            if let Some(active) = &change.active {
                result["active"] = shown(active);
                result["contextRestart"] = json!(change.restart);
                if mode != Mode::Reconcile {
                    match draft_next(d).await {
                        Ok(Some(draft)) => result["draft"] = draft,
                        Ok(None) => {}
                        Err(reason) if super::detail::invalid_graph(&reason) => return Err(reason),
                        Err(reason) => result["draft"] = json!({"generationFailed": reason}),
                    }
                }
            } else if change.remaining {
                result["note"] = json!("Call ims_work_item next for the following item.");
            } else {
                result["status"] = json!("all_items_done");
                result["note"] = json!(
                    "Every item on the work list is done. Continue with consolidation and the checks of the plan."
                );
                let _ = register_build_evidence(store, run_id, epoch);
            }
            if built {
                result["startMap"] = json!(format!(
                    "JAIne built {} itself from the register. Do not create or change it.",
                    super::delivery::START_MAP
                ));
                result["contextRestart"] = json!(true);
            }
            Ok(result.to_string())
        }
        "ims_information_need" => {
            let action = need("action")?;
            if action == "list" {
                return Ok(
                    json!({"informationNeeds": store.needs(run_id).map_err(err)?}).to_string(),
                );
            }
            let title = need("title")?;
            let strings = |key: &str| -> Vec<String> {
                args.get(key)
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            };
            let one_of = |key: &str, allowed: &[&str]| -> Result<Option<String>, String> {
                match text(key) {
                    None => Ok(None),
                    Some(value) if allowed.contains(&value) => Ok(Some(value.to_owned())),
                    Some(value) => Err(format!(
                        "\"{value}\" is not a {key}; use one of: {}",
                        allowed.join(", ")
                    )),
                }
            };
            let view = store.view(run_id).map_err(err)?.ok_or("run not found")?;
            let known = store.needs(run_id).map_err(err)?;
            let exists = known.iter().any(|n| {
                n["title"]
                    .as_str()
                    .is_some_and(|t| t.trim().to_lowercase() == title.to_lowercase())
            });
            if action != "register" && !exists {
                return Err("no such information need; register it first".into());
            }
            let status = one_of("status", &super::store::NEED_STATUSES)?;
            let reopen = action == "reopen";
            if reopen && text("reason").is_none() {
                return Err("reopen needs a reason: what has changed".into());
            }
            let change = super::store::NeedChange {
                title: title.to_owned(),
                kind: one_of("kind", &super::store::NEED_KINDS)?,
                status,
                criticality: one_of("criticality", &["blocking", "non_blocking"])?,
                scopes: strings("scopes"),
                evidence: strings("evidenceRefs"),
                reason: text("reason").map(str::to_owned),
                registry: view.source_manifest_id.clone(),
                reopen,
                searched: false,
            };
            let saved = store.put_need(run_id, &change).map_err(err)?;
            let open = store
                .needs(run_id)
                .map_err(err)?
                .iter()
                .filter(|n| {
                    !matches!(
                        n["status"].as_str(),
                        Some("resolved" | "not_found" | "accepted_gap")
                    )
                })
                .count();
            let _ = store.activity(run_id, epoch, "need.changed", "Informationsbehov", json!({
                "action": action, "needId": saved["id"], "kind": saved["kind"], "status": saved["status"], "criticality": saved["criticality"],
                "scopes": saved["scopes"], "searchAttempts": saved["searchAttempts"], "reopened": reopen, "needsTotal": known.len() + usize::from(!exists), "needsStillOpen": open}));
            Ok(json!({"ok": true, "informationNeed": saved}).to_string())
        }
        "ims_read_result" => {
            if need("id")? == context::READ_LIST_ID {
                let read = store.sources_read(run_id).map_err(err)?;
                let (content, next) = page(&context::full_read_list(&read), args)?;
                return Ok(
                    json!({"tool": "ims_source_read", "content": content, "nextOffset": next})
                        .to_string(),
                );
            }
            let (tool, content) = store.kept_result(run_id, need("id")?).map_err(err)?.ok_or("no such result: the id must be copied from a line saying \"[Left out to fit the context: … ims_read_result id=…]\". A saved artifact is read with ims_read_artifact by its name, a source with ims_source_read.")?;
            let (content, next) = page(&content, args)?;
            let times = count_read(run_id, need("id")?);
            let mut answer = json!({"tool": tool, "content": content, "nextOffset": next});
            if times >= 2 {
                answer["note"] = json!(format!(
                    "You have read this result {times} times. It is taken out of the context again when the history grows, so reading it once more does not help. Write down in work-notes now what you need from it (for example the titles that fail), then act on that and do not read it again."
                ));
            }
            Ok(answer.to_string())
        }
        "ims_record_plan_item" => {
            let item = need("itemId")?;
            let artifact_id = need("artifactId")?;
            if item == "pilot_build" && context::pilot_approved(store, run_id) {
                let current = store.view(run_id).map_err(err)?.ok_or("run not found")?;
                let recorded = current
                    .plan_items
                    .iter()
                    .find(|i| i.id == "pilot_build")
                    .and_then(|i| i.artifact_id.as_deref());
                if recorded == Some(artifact_id) {
                    return Ok(json!({"ok": true, "note": "pilot_build is recorded as approved already; nothing to do."}).to_string());
                }
                return Err(PILOT_LOCKED.into());
            }
            // After the approval the register is a draft the build corrects.
            if item == "register" && context::pilot_approved(store, run_id) {
                return match args.get("changes").and_then(Value::as_array) {
                    Some(changes) if !changes.is_empty() => {
                        adjust_register(d, changes).await?;
                        Ok(json!({"ok": true, "note": "The register is corrected and the work list follows. Go on."}).to_string())
                    }
                    _ => Err(REGISTER_LOCKED.into()),
                };
            }
            // Only what is wrong is sent: JAIne writes it into the register.
            let corrected = match args.get("changes").and_then(Value::as_array) {
                Some(changes) if item == "register" && !changes.is_empty() => {
                    Some(correct_register(d, artifact_id, changes)?)
                }
                _ => None,
            };
            let artifact_id = corrected.as_deref().unwrap_or(artifact_id);
            if item == "register"
                && store
                    .view(run_id)
                    .map_err(err)?
                    .ok_or("run not found")?
                    .instruction_version
                    == "ims-plan-v3"
                && let Err(problem) = check_register(d, artifact_id).await
            {
                if context::pilot_approved(store, run_id) {
                    return Err(problem);
                }
                return Err(format!(
                    "{problem}\nCorrect only what is wrong: call ims_record_plan_item with itemId \"register\", artifactId \"{artifact_id}\" and changes [{{\"id\": \"the entry\", the fields to replace}}]. {{\"id\": …, \"remove\": true}} takes an entry away, a new id with all its fields adds one, and a change without id sets excludedFlows. Do not save the whole register again."
                ));
            }
            let linked = if item == "register"
                && !context::pilot_approved(store, run_id)
                && store
                    .view(run_id)
                    .map_err(err)?
                    .ok_or("run not found")?
                    .instruction_version
                    == "ims-plan-v3"
            {
                link_areas(d, artifact_id).await?
            } else {
                None
            };
            let artifact_id = linked.as_deref().unwrap_or(artifact_id);
            let view = store.view(run_id).map_err(err)?.ok_or("run not found")?;
            if item == "pilot_scope" && view.instruction_version == "ims-plan-v3" {
                let (_, content, _) = store
                    .artifact(run_id, artifact_id)
                    .map_err(err)?
                    .ok_or("no such artifact")?;
                let scope: Value = serde_json::from_str(&content).map_err(
                    |_| "pilot_scope must be JSON like {\"pilotTitle\":\"…\",\"processId\":\"…\"}",
                )?;
                let register = context::register_entries(store, &view)
                    .ok_or("record the register before the pilot_scope")?;
                if let Some(problem) = pilot_process_problem(&scope, &register) {
                    return Err(problem);
                }
            }
            // The build and review evidence of a finished work list is JAIne's. A record the agent
            // writes by hand has replaced it before, with other field names, and every such
            // change made the coverage run out of date.
            if matches!(item, "build" | "review")
                && store
                    .view(run_id)
                    .map_err(err)?
                    .ok_or("run not found")?
                    .instruction_version
                    == "ims-plan-v3"
            {
                let items = store.work_items(run_id).map_err(err)?;
                if !items.is_empty() && items.iter().all(|i| i.status == "done") {
                    let exceptions = if item == "review" {
                        let (_, content, _) = store
                            .artifact(run_id, artifact_id)
                            .map_err(err)?
                            .ok_or("no such artifact")?;
                        agent_navigation_exceptions(&content)?
                    } else {
                        Vec::new()
                    };
                    // Only when JAIne could write it itself; otherwise the agent is told what is missing.
                    if let Err(reason) =
                        register_build_evidence_with(store, run_id, epoch, &exceptions)
                    {
                        return Err(format!(
                            "JAIne writes the {item} evidence itself from the work list and cannot yet: {reason}. Do not save {item} yourself."
                        ));
                    }
                    let clean = store
                        .model_review_counts(run_id)
                        .map_err(err)?
                        .is_some_and(|c| {
                            !c.is_empty() && c.iter().all(|(_, errors, _)| *errors == 0)
                        });
                    if item == "build" || clean {
                        let kept = if exceptions.is_empty() {
                            String::new()
                        } else {
                            format!(
                                " It holds the {} navigation exception(s) you gave.",
                                exceptions.len()
                            )
                        };
                        return Ok(json!({"ok": true, "note": format!("JAIne records the {item} evidence itself from the work list and the stored reviews, and has made it current.{kept} The rest of what you saved for it is not used; do not record it again.")}).to_string());
                    }
                }
            }
            if let Some((field, shape)) = evidence_shape(item)
                && store
                    .view(run_id)
                    .map_err(err)?
                    .ok_or("run not found")?
                    .instruction_version
                    == "ims-plan-v3"
            {
                let (_, content, _) = store
                    .artifact(run_id, artifact_id)
                    .map_err(err)?
                    .ok_or("no such artifact")?;
                if serde_json::from_str::<Value>(&content)
                    .ok()
                    .and_then(|v| v.get(field).cloned())
                    .is_none()
                {
                    return Err(format!("evidence for {item} must be JSON like {shape}"));
                }
            }
            store
                .record_plan_evidence(run_id, epoch, item, artifact_id)
                .map_err(err)?;
            let mut result = json!({"ok": true});
            if mode != Mode::Reconcile
                && view.mandate.is_none()
                && matches!(item, "register" | "pilot_scope")
                && store.detail_enabled(run_id).map_err(err)?
            {
                match draft_next(d).await? {
                    Some(draft) => result["draft"] = draft,
                    None => {
                        result["note"] = json!(
                            "No detail draft is made yet. JAIne drafts the pilot when pilot_scope is recorded, and each other flow when its turn comes after the pilot is approved."
                        )
                    }
                }
            }
            Ok(result.to_string())
        }
        "ims_read_messages" => {
            let after = args
                .get("after")
                .map(|v| {
                    v.as_i64()
                        .filter(|n| *n >= 0)
                        .ok_or("invalid message offset")
                })
                .transpose()?
                .unwrap_or(0);
            let messages = store.message_history(run_id, after, 21).map_err(err)?;
            let next_after = if messages.len() > 20 {
                Some(messages[19].0)
            } else {
                None
            };
            let entries: Vec<Value> = messages
                .into_iter()
                .take(20)
                .map(|(seq, text)| json!({"seq":seq,"text":text}))
                .collect();
            Ok(json!({"messages":entries,"nextAfter":next_after}).to_string())
        }
        "ims_request_decision" => {
            // The evidence JAIne writes itself is made current before it is judged.
            if text("purpose") == Some("delivery_review") {
                let _ = register_build_evidence(store, run_id, epoch);
            }
            let classes: Vec<ToolClass> = args
                .get("classes")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .filter_map(|c| match c {
                            "create" => Some(ToolClass::Create),
                            "modify" => Some(ToolClass::Modify),
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default();
            // A review asks for no permission; classes sent with one would only get it refused.
            let classes = if text("purpose").is_some_and(|p| p.ends_with("_review")) {
                Vec::new()
            } else {
                classes
            };
            let purpose_asked = text("purpose");
            // With a creation, only the preparation review can be asked at the same time: what
            // the user approves must be recorded as that. Anything else sent with it is dropped.
            let creates = args.get("newRepository").is_some_and(|v| !v.is_null());
            let classes = if creates { Vec::new() } else { classes };
            // Building the pilot always means both: its documents are linked by changing it.
            let classes = if purpose_asked == Some("pilot_write") && !creates {
                vec![ToolClass::Create, ToolClass::Modify]
            } else {
                classes
            };
            let purpose =
                purpose_asked.filter(|purpose| !creates || *purpose == "preparation_review");
            // Said back to the agent, so that it does not believe it was asked.
            let ignored: Vec<&str> = if creates {
                ["repositoryId", "classes", "area"]
                    .into_iter()
                    .filter(|key| {
                        args.get(*key).is_some_and(|v| {
                            !v.is_null() && v.as_array().is_none_or(|a| !a.is_empty())
                        })
                    })
                    .chain(
                        purpose_asked
                            .filter(|_| purpose.is_none())
                            .map(|_| "purpose"),
                    )
                    .collect()
            } else {
                Vec::new()
            };
            let mut request = DecisionRequest {
                title: need("title")?.to_owned(),
                summary: need("summary")?.to_owned(),
                evidence: args
                    .get("evidence")
                    .and_then(Value::as_array)
                    .map(|v| {
                        v.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default(),
                repository_id: text("repositoryId").filter(|_| !creates).map(str::to_owned),
                classes,
                area: text("area").filter(|_| !creates).map(str::to_owned),
                new_repository: None,
                languages: Vec::new(),
                options: args
                    .get("options")
                    .and_then(Value::as_array)
                    .map(|options| {
                        options
                            .iter()
                            .filter_map(|option| {
                                let label = option["label"].as_str()?.trim();
                                (!label.is_empty()).then(|| super::DecisionOption {
                                    label: label.to_owned(),
                                    consequence: option["consequence"]
                                        .as_str()
                                        .unwrap_or_default()
                                        .to_owned(),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            };
            // A plain question shows only yes and no unless it names its answers, and "which of
            // these" cannot be answered with either.
            if purpose.is_none() && request.options.is_empty() && asks_to_choose(&request.summary) {
                return Err("this asks the user to choose, which yes and no cannot answer: put each way in options (a button each) with a label saying what is chosen. Do not ask at all what you can settle yourself, such as a spelling: reuse the object that is already there".into());
            }
            // A comment on the pilot or the delivery is carried out, or the user is told why not.
            if let Some(asked) =
                purpose.filter(|p| matches!(*p, "pilot_review" | "delivery_review"))
                && let Some(comment) = store.unmet_comment(run_id, asked).map_err(err)?
            {
                if let Some(reason) = text("notDone") {
                    store
                        .activity(
                            run_id,
                            epoch,
                            "comment.unmet",
                            reason,
                            json!({"reason": reason}),
                        )
                        .map_err(err)?;
                } else if !comment.written && !comment.told {
                    store
                        .activity(
                            run_id,
                            epoch,
                            "comment.unmet",
                            "Kommentaren har inte lett till någon ändring än",
                            json!({"reason": ""}),
                        )
                        .map_err(err)?;
                    return Err(format!(
                        "the user asked for a change and nothing has been changed in 2c8 since: \"{}\". Carry it out now. If a tool refuses, use another one. Only if it cannot be done, ask again with notDone: one sentence for the user, in the language of the assignment, on what is not done and why.",
                        clip(comment.note.trim(), 600)
                    ));
                }
            }
            if request.options.len() == 1 {
                return Err("options needs at least two choices; leave it out for a question that is answered yes or no".into());
            }
            let mut stated: Vec<String> = Vec::new();
            for value in args
                .get("languages")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let code = provision::normalized_locale(value.as_str().unwrap_or_default());
                if !provision::valid_locale(&code) {
                    return Err(provision::locale_error(&code));
                }
                if !stated.contains(&code) {
                    stated.push(code);
                }
            }
            let decided = store.decided_languages(run_id).map_err(err)?;
            if !decided.is_empty()
                && !stated.is_empty()
                && !super::languages::same(&decided, &stated)
            {
                return Err(format!(
                    "the languages of this run are decided and cannot change: {}",
                    decided.join(", ")
                ));
            }
            let mut languages = if decided.is_empty() { stated } else { decided };
            if let Some(new) = args.get("newRepository").filter(|v| !v.is_null()) {
                let mut new = new.clone();
                // The decided languages are the repository's, whatever else is written here.
                if let (Some(first), Some(object)) = (languages.first(), new.as_object_mut()) {
                    object.insert("primaryLocale".into(), json!(first));
                    match languages.get(1) {
                        Some(second) => object.insert("secondaryLocale".into(), json!(second)),
                        None => object.remove("secondaryLocale"),
                    };
                }
                let new = provision::parse(&new)?;
                if languages.is_empty() {
                    languages = std::iter::once(new.primary_locale.clone())
                        .chain(new.secondary_locale.clone())
                        .collect();
                }
                request.new_repository = Some(new);
            }
            let view = store.view(run_id).map_err(err)?.ok_or("run not found")?;
            let needed =
                purpose == Some("preparation_review") || creates || request.repository_id.is_some();
            if view.instruction_version == "ims-plan-v3" && needed && languages.is_empty() {
                return Err("state every repository language in `languages`, the default first, for example [\"sv_SE\", \"en_US\"]".into());
            }
            // The register's names were checked in its language, which has to be the default one.
            if view.instruction_version == "ims-plan-v3"
                && purpose == Some("preparation_review")
                && let Some(first) = languages.first()
                && let Some(register) = context::register_value(store, &view)
            {
                let stated = register["language"].as_str().unwrap_or_default();
                if !super::languages::same_language(first, stated) {
                    return Err(format!(
                        "the register's process names are checked in {}, but the default language is {first}. Write every process name in {first}, set \"language\": \"{first}\" in the register, save and record it again, then ask for the decision.",
                        if stated.is_empty() {
                            "no language"
                        } else {
                            stated
                        }
                    ));
                }
            }
            // The chains JAIne settled are part of what the user approves.
            if purpose == Some("preparation_review")
                && let Some(chains) = context::register_value(store, &view)
                    .and_then(|register| super::chains::summary(&register))
            {
                request.summary = format!("{}\n\n{chains}", request.summary);
            }
            // The target named here, or the one the run already has, is checked before the user is asked.
            if !creates
                && let Some(target) = request
                    .repository_id
                    .as_deref()
                    .or(view.repository_id.as_deref())
            {
                super::languages::verify(d.backend, target, &languages, d.call_timeout).await?;
            }
            request.languages = languages;
            if let Some(new) = &request.new_repository {
                let existing = tokio::select! {
                    biased;
                    () = d.job.cancel.cancelled() => return Err("the run was stopped".into()),
                    result = provision::named(d.backend, &new.name, d.call_timeout) => result?,
                };
                if let Some(id) = existing.first() {
                    if view.new_repository_name.is_some() {
                        return Err(format!(
                            "A new empty repository is required. The name {} is taken. Do not reuse the existing repository. Report the name conflict.",
                            new.name
                        ));
                    }
                    return Err(format!(
                        "a repository named {} already exists (id {id}); propose that repositoryId, or another name",
                        new.name
                    ));
                }
            }
            if !request.classes.is_empty() && request.repository_id.is_none() {
                return Err(
                    "a decision that asks to write must propose a target repository".into(),
                );
            }
            let identity = match request.repository_id.as_deref() {
                Some(id) => Some(tokio::select! {
                    biased;
                    () = d.job.cancel.cancelled() => return Err("the run was stopped".into()),
                    result = repository_identity(d.backend, id, d.call_timeout) => result?,
                }),
                None => None,
            };
            if let Some(identity) = &identity {
                request.repository_id = Some(identity.id.clone());
            }
            if view.instruction_version == "ims-plan-v3"
                && let Some(purpose) = purpose
            {
                let requirements = store.readiness(run_id, purpose).map_err(err)?;
                let ids = |status: &str| {
                    requirements
                        .iter()
                        .filter(|r| r.status == status)
                        .map(|r| r.id.clone())
                        .collect::<Vec<_>>()
                };
                let _ = store.activity(run_id, epoch, "readiness.checked", "Beslutsunderlag kontrollerat", json!({
                    "purpose": purpose, "ready": requirements.iter().all(|r| r.status == "satisfied"),
                    "satisfied": ids("satisfied"), "missing": ids("missing"), "stale": ids("stale")}));
                let evidence = store.decision_evidence(run_id, purpose).map_err(|e| {
                    let mut why = e.to_string();
                    // Everything the delivery lacks is said at once, not one refusal at a time.
                    if purpose == "delivery_review" {
                        let checks = store.delivery_missing(run_id);
                        if !checks.is_empty() {
                            let list: Vec<String> = checks
                                .iter()
                                .enumerate()
                                .map(|(i, c)| format!("({}) {c}", i + 1))
                                .collect();
                            why.push_str(&format!(
                                ". Also missing before delivery, after the last write: {}",
                                list.join("; ")
                            ));
                        }
                    }
                    why
                })?;
                for artifact in evidence {
                    if !request.evidence.contains(&artifact) {
                        request.evidence.push(artifact);
                    }
                }
                if purpose == "pilot_review"
                    && store
                        .pilot_review_state(run_id)
                        .map_err(err)?
                        .is_some_and(|pilot| !pilot.current)
                {
                    review_pilot_again(d, mode).await?;
                }
            }
            let kind_change = args
                .get("kindChange")
                .filter(|v| !v.is_null())
                .map(|v| {
                    serde_json::from_value::<super::KindChange>(v.clone())
                        .map_err(|_| "kindChange needs itemId and kind")
                })
                .transpose()?;
            if let Some(why) =
                stops_over_the_register(store, run_id, &request, kind_change.as_ref())
                    .filter(|_| purpose.is_none())
            {
                return Err(why);
            }
            store
                .request_decision_traced(
                    run_id,
                    epoch,
                    &request,
                    identity.as_ref(),
                    purpose,
                    Some(trace),
                    kind_change.as_ref(),
                )
                .map_err(err)?;
            *settled = true;
            let mut note = "The run now waits for the user's decision.".to_owned();
            if !ignored.is_empty() {
                note.push_str(&format!(" Not part of this decision, because it creates a repository: {}. Ask for that separately once the repository exists.", ignored.join(", ")));
            }
            Ok(json!({"ok": true, "note": note}).to_string())
        }
        "ims_record_model" => {
            let id = need("modelId")?;
            let verified = !wrote_since_read && reads.contains(id);
            store
                .record_model(run_id, epoch, id, need("title")?, verified)
                .map_err(err)?;
            let note = if verified {
                "Recorded and verified. The delivery decision also needs a review_process_model run after your last write to the repository."
            } else {
                "Recorded but NOT verified. Read the model back (get_process_model or review_process_model) after your last write, then record it again. Recording again without a read changes nothing."
            };
            Ok(json!({"ok": true, "verified": verified, "note": note}).to_string())
        }
        "ims_save_checkpoint" => {
            // Verified only when a read followed the last write and nothing is unresolved.
            let read_back = !wrote_since_read && !reads.is_empty();
            let checkpoint = store
                .save_checkpoint_traced(run_id, epoch, need("label")?, read_back, Some(trace))
                .map_err(err)?;
            Ok(json!({"ok": true, "verified": checkpoint.verified}).to_string())
        }
        "ims_resolve_write" => {
            if mode != Mode::Reconcile {
                return Err("only available while reconciling".into());
            }
            if *reconcile_reads == 0 {
                return Err("read the repository first".into());
            }
            let applied = args
                .get("applied")
                .and_then(Value::as_bool)
                .ok_or("applied is required")?;
            let evidence = need("evidence")?;
            if applied {
                let model = need("modelId").map_err(|_| {
                    "applied=true needs the modelId you found by reading".to_owned()
                })?;
                if !reads.contains(model) {
                    return Err("that modelId was not returned by a read in this session".into());
                }
            }
            store
                .resolve_operation(
                    run_id,
                    epoch,
                    need("opId")?,
                    applied,
                    json!({"evidence": clip(evidence, 1000), "modelId": text("modelId")}),
                )
                .map_err(err)?;
            if store.unresolved(run_id).map_err(err)?.is_empty() {
                store.finish_reconcile(run_id, epoch).map_err(err)?;
                return Ok(json!({"ok": true, "note": "All writes are settled. The run is running again."}).to_string());
            }
            Ok(json!({"ok": true}).to_string())
        }
        "ims_complete" => {
            let findings: Vec<String> = args
                .get("openFindings")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|t| !t.is_empty())
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            if let Some(repository) = store
                .view(run_id)
                .map_err(err)?
                .ok_or("run not found")?
                .repository_id
            {
                let decided = store.decided_languages(run_id).map_err(err)?;
                super::languages::verify(d.backend, &repository, &decided, d.call_timeout).await?;
            }
            if models_with_open_errors > 0 && findings.is_empty() {
                return Err(format!(
                    "The latest review_process_model of {models_with_open_errors} model(s) still reports errors. Fix them and review again, or list each one in openFindings with the reason."
                ));
            }
            let mut summary = need("summary")?.to_owned();
            if !findings.is_empty() {
                summary.push_str("\nKvarstående fynd:\n- ");
                summary.push_str(&findings.join("\n- "));
            }
            store.complete(run_id, epoch, &summary).map_err(err)?;
            *settled = true;
            Ok(json!({"ok": true}).to_string())
        }
        "ims_block" => {
            if let Some(refusal) = store.block_refusal(run_id) {
                return Err(refusal);
            }
            store
                .block(run_id, epoch, need("reason")?, json!({}))
                .map_err(err)?;
            *settled = true;
            Ok(json!({"ok": true}).to_string())
        }
        _ => Err("unknown tool".into()),
    }
}

async fn repository_identity<B: Backend>(
    backend: &B,
    id: &str,
    timeout: Duration,
) -> Result<super::RepositoryIdentity, String> {
    let id = uuid::Uuid::parse_str(id).map_err(|_| "repository id not found; pick an existing one or request its creation with newRepository")?.to_string();
    async fn read<B: Backend>(
        backend: &B,
        name: &str,
        args: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        tokio::time::timeout(timeout, backend.call(name, args))
            .await
            .map_err(|_| "repository information could not be verified".to_owned())?
            .map_err(|_| "repository information could not be verified".to_owned())
    }
    let list = read(
        backend,
        "list_repositories",
        json!({"maxResults":"200","projection":"SIMPLE"}),
        timeout,
    )
    .await?;
    let repos = crate::simple_web::first_array(&list)
        .ok_or("repository information could not be verified")?;
    let row = repos.iter().find(|row| row.get("uuid").or_else(|| row.get("id")).and_then(Value::as_str)
        .and_then(|value| uuid::Uuid::parse_str(value).ok()).is_some_and(|value| value.to_string() == id))
        .ok_or("repository id not found; pick an existing one or request its creation with newRepository")?;
    let name = row
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .ok_or("repository name could not be verified")?
        .chars()
        .take(200)
        .collect();
    let languages = read(
        backend,
        "list_languages",
        json!({"repositoryId":id}),
        timeout,
    )
    .await?;
    let languages = crate::simple_web::first_array(&languages)
        .ok_or("repository languages could not be verified")?;
    let label = |row: &Value| {
        ["locale", "code", "name", "title"]
            .iter()
            .find_map(|key| row.get(*key).and_then(Value::as_str))
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let primary_index = languages
        .iter()
        .position(|row| row.get("defaultLanguage").and_then(Value::as_bool) == Some(true));
    let primary_locale = primary_index.and_then(|i| label(&languages[i]));
    let others: Vec<_> = languages
        .iter()
        .enumerate()
        .filter(|(i, _)| Some(*i) != primary_index)
        .filter_map(|(_, row)| label(row))
        .collect();
    let secondary_locale =
        (primary_index.is_some() && others.len() == 1).then(|| others[0].clone());
    let models = read(
        backend,
        "find_models",
        json!({"repositoryId":id,"maxResults":"1"}),
        timeout,
    )
    .await?;
    let rows = crate::simple_web::first_array(&models)
        .ok_or("repository contents could not be verified")?;
    let model_count = models
        .get("total")
        .or_else(|| models.get("data").and_then(|v| v.get("total")))
        .and_then(Value::as_u64)
        .or_else(|| rows.is_empty().then_some(0));
    if model_count == Some(0) && !rows.is_empty()
        || model_count.is_some_and(|count| count > 0) && rows.is_empty()
    {
        return Err("repository contents could not be verified".into());
    }
    Ok(super::RepositoryIdentity {
        id,
        name,
        primary_locale,
        secondary_locale,
        model_count,
        is_empty: rows.is_empty() && model_count == Some(0),
    })
}

pub(crate) type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// modelM8 for one run: reads may use the shared process, writes only the run's own
/// process, which is locked to one repository and has deleting switched off.
pub(crate) struct RunBackend {
    pub(crate) reader: Arc<crate::mcp::StdioManager>,
    pub(crate) writer: Option<Arc<crate::mcp::StdioManager>>,
    /// Only there while models of a step that is run again are still to be removed.
    pub(crate) deleter: Option<Arc<crate::mcp::StdioManager>>,
}

fn as_value(result: crate::mcp::McpTextResult) -> Value {
    result
        .structured
        .or_else(|| serde_json::from_str(&result.text).ok())
        .unwrap_or_else(|| json!({"text": clip(&result.text, MAX_TOOL_TEXT)}))
}

async fn write_scope(manager: &Arc<crate::mcp::StdioManager>) -> Result<Value, gate::BackendError> {
    let scope = crate::mcp::call_run_tool(manager, "get_write_scope", Map::new())
        .await
        .map(as_value)
        .map_err(|_| gate::BackendError::NotSent("the write scope could not be read".into()))?;
    Ok(scope.get("data").cloned().unwrap_or(scope))
}

impl Backend for RunBackend {
    fn write_ready(&self) -> bool {
        self.writer.is_some()
    }
    async fn call(&self, tool: &str, args: Value) -> Result<Value, gate::BackendError> {
        use crate::mcp::{RunCallError, call_run_tool};
        use gate::BackendError;
        // create_repository has no class, so the agent cannot reach it through the gate;
        // only an approved provision sends it, on a process that is not locked yet.
        let write = !matches!(gate::classify(tool), Some(ToolClass::Read));
        // Only JAIne removes models: the run's writer has deleting switched off.
        let manager = if tool == "delete_model" && self.deleter.is_some() {
            self.deleter
                .as_ref()
                .ok_or_else(|| BackendError::NotSent("the run cannot delete".into()))?
        } else if write {
            self.writer
                .as_ref()
                .ok_or_else(|| BackendError::NotSent("the run has no write connection".into()))?
        } else {
            self.writer.as_ref().unwrap_or(&self.reader)
        };
        let arguments = args
            .as_object()
            .cloned()
            .ok_or_else(|| BackendError::NotSent("invalid arguments".into()))?;
        if write && tool != "lock_write_repository" && tool != "create_repository" {
            // The lock lives in the process: re-check it before every write, since a
            // restarted process has none.
            let expected = arguments
                .get("repositoryId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let mut scope = write_scope(manager).await?;
            if scope["locked"] != true && !expected.is_empty() {
                let lock = Map::from_iter([("repositoryId".to_owned(), json!(expected))]);
                if call_run_tool(manager, "lock_write_repository", lock)
                    .await
                    .is_ok()
                {
                    scope = write_scope(manager).await?;
                }
            }
            let locked_here = scope["locked"] == true
                && scope["repositoryId"]
                    .as_str()
                    .is_some_and(|id| id.eq_ignore_ascii_case(&expected));
            if !locked_here {
                return Err(BackendError::NotSent(
                    "modelM8 could not be locked to the run's repository".into(),
                ));
            }
        }
        match call_run_tool(manager, tool, arguments).await {
            Ok(result) => Ok(as_value(result)),
            Err(RunCallError::NotSent(why)) => Err(BackendError::NotSent(why)),
            Err(RunCallError::Rejected(why)) => Err(BackendError::Rejected(why)),
            Err(RunCallError::Unknown(why)) => Err(BackendError::Unknown(why)),
        }
    }
}

/// The production agent: the run's provider and model, JAIne's server-side tool loop.
pub(crate) struct ProviderAgent {
    pub(crate) config: crate::config::Config,
    pub(crate) sources: Arc<dyn Sources>,
}

impl super::engine::AgentFactory for ProviderAgent {
    fn start(&self, job: Job) -> super::engine::BoxFuture {
        let config = self.config.clone();
        let sources = self.sources.clone();
        Box::pin(async move {
            let (store, run_id, epoch) = (job.store.clone(), job.run_id.clone(), job.epoch);
            let block = |why: &str| {
                let _ = store.block(&run_id, epoch, why, json!({}));
            };
            loop {
                if job.cancel.is_cancelled() {
                    return;
                }
                let Ok(Some(view)) = store.view(&run_id) else {
                    return;
                };
                let inference_policy = match Policy::configured(&view.agent) {
                    Ok(policy) => policy,
                    Err(why) => return block(&why),
                };
                let Some(registered) = crate::provider::registered_provider(&view.agent.provider)
                else {
                    return block("Leverantören finns inte.");
                };
                if !registered.enabled(&config) {
                    return block("Leverantören är inte aktiv.");
                }
                let client = match registered.model_client(&config, &view.agent.model, None, false)
                {
                    Ok(client) => client
                        .with_thinking(view.agent.reasoning_effort.as_deref())
                        .with_max_output(budget::REPLY_TOKENS),
                    Err(error) => {
                        return block(&format!("AI-modellen kunde inte anslutas: {error}"));
                    }
                };
                let (Some(shared), Some(command)) = (
                    config.modelm8_process.clone(),
                    config.modelm8_command.clone(),
                ) else {
                    return block("modelM8 är inte igång. Starta om JAIne.");
                };
                let writer = if view.mandate.is_some()
                    || matches!(store.pending_provision(&run_id), Ok(Some(_)))
                {
                    let started = tokio::select! {
                        biased;
                        () = job.cancel.cancelled() => return,
                        result = crate::mcp::start_run_process(&shared, &command, config.mcp_timeout_ms) => result,
                    };
                    match started {
                        Ok(manager) => Some(Arc::new(manager)),
                        Err(error) => {
                            return block(&format!("modelM8 kunde inte starta: {error}"));
                        }
                    }
                } else {
                    None
                };
                let undone = store
                    .pending_deletes(&run_id)
                    .is_ok_and(|models| !models.is_empty());
                let deleter = if undone {
                    match crate::mcp::start_delete_process(&shared, &command, config.mcp_timeout_ms)
                        .await
                    {
                        Ok(manager) => Some(Arc::new(manager)),
                        Err(error) => return block(&format!("modelM8 kunde inte starta: {error}")),
                    }
                } else {
                    None
                };
                let backend = RunBackend {
                    reader: shared.clone(),
                    writer: writer.clone(),
                    deleter: deleter.clone(),
                };
                let catalogue = match writer.as_ref().unwrap_or(&shared).marked_tools() {
                    Ok(tools) => tools,
                    Err(error) => {
                        if let Some(writer) = &writer {
                            let _ = writer.close().await;
                        }
                        return block(&format!("modelM8:s verktyg kunde inte läsas: {error}"));
                    }
                };
                let mut method = Method {
                    rules: writer.as_ref().unwrap_or(&shared).server_instructions(),
                    ..Method::default()
                };
                let read_method = |topic: String| {
                    let (backend, cancel) = (&backend, job.cancel.clone());
                    async move {
                        let read = tokio::time::timeout(
                            gate::CALL_TIMEOUT,
                            backend.call("get_methodology", json!({"topic": topic})),
                        );
                        tokio::select! {
                            biased;
                            () = cancel.cancelled() => None,
                            result = read => result.ok().and_then(Result::ok)
                                .filter(|value| value.get("id").and_then(Value::as_str) == Some(topic.as_str())),
                        }
                    }
                };
                method.index = read_method("activity-index".to_owned())
                    .await
                    .and_then(|value| serde_json::from_value::<Index>(value).ok())
                    .filter(|index| !index.instruction_blocks.is_empty());
                if view.instruction_version == "ims-plan-v3" {
                    let scoped_documents = catalogue.as_array().is_some_and(|tools| {
                        tools.iter().any(|tool| {
                            tool["function"]["name"] == "link_documents_to_exclusive_model_symbol"
                        })
                    });
                    let smoke_tool = catalogue.as_array().is_some_and(|tools| {
                        tools
                            .iter()
                            .any(|tool| tool["function"]["name"] == "run_ims_document_smoke")
                    });
                    // The register's names are checked by modelM8 while the register can change.
                    let names_checked = context::pilot_approved(&store, &view.run_id)
                        || catalogue.as_array().is_some_and(|tools| {
                            tools
                                .iter()
                                .any(|tool| tool["function"]["name"] == "check_titles")
                        });
                    // Without an index these are the topics an older modelM8 has.
                    let wanted = match &method.index {
                        Some(index) => index.methods.clone(),
                        None => [
                            ("document-to-model", "model"),
                            ("source-fidelity", "design"),
                            ("ims-pilot", "scoped"),
                        ]
                        .map(|(topic, activity)| Marked {
                            topic: topic.into(),
                            activities: vec![activity.into()],
                        })
                        .to_vec(),
                    };
                    let mut missing = Vec::new();
                    let mut analysis_method_missing = false;
                    for marked in wanted {
                        match read_method(marked.topic.clone()).await {
                            Some(value) => method.topics.push((marked.topic, value.to_string())),
                            None => {
                                analysis_method_missing |= marked
                                    .activities
                                    .iter()
                                    .any(|a| a == "design" || a == "model");
                                missing.push(marked.topic);
                            }
                        }
                    }
                    if !job.cancel.is_cancelled()
                        && (analysis_method_missing
                            || !names_checked
                            || (view.mandate.is_some()
                                && (!scoped_documents || !smoke_tool || !missing.is_empty())))
                    {
                        if let Some(writer) = &writer {
                            let _ = writer.close().await;
                        }
                        let mut lacking: Vec<&str> =
                            missing.iter().map(|part| part.as_ref()).collect();
                        if !scoped_documents {
                            lacking.push("dokumentlänkning");
                        }
                        if !smoke_tool {
                            lacking.push("dokumenttest");
                        }
                        if !names_checked {
                            lacking.push("namnkontroll");
                        }
                        return block(&format!(
                            "modelM8 saknar delar för IMS: {}. Uppdatera JAIne.",
                            lacking.join(", ")
                        ));
                    }
                    if !missing.is_empty() || !scoped_documents || !smoke_tool {
                        method.note =
                            Some("modelM8 saknar delar av IMS-metoden. Uppdatera JAIne.".into());
                    }
                }
                if job.cancel.is_cancelled() {
                    if let Some(writer) = writer {
                        let _ = writer.close().await;
                    }
                    return;
                }
                let end = drive(Drive {
                    provider: &client,
                    backend: &backend,
                    store: &store,
                    sources: &sources,
                    data: &job.data,
                    job: &job,
                    modelm8_tools: &catalogue,
                    method,
                    call_timeout: gate::CALL_TIMEOUT,
                    inference_policy,
                })
                .await;
                if let Some(writer) = writer {
                    let _ = writer.close().await;
                }
                if let Some(deleter) = deleter {
                    let _ = deleter.close().await;
                }
                match end {
                    End::RestartBuild => continue,
                    End::Failed(why) => return block(&why),
                    _ => return,
                }
            }
        })
    }
}

#[cfg(test)]
mod round_limit_tests {
    use super::*;

    #[test]
    fn the_limit_counts_rounds_without_progress() {
        let mut limit = RoundLimit { best: 2, since: 0 };
        assert!(!limit.reached(MAX_ROUNDS - 1, 2));
        assert!(limit.reached(MAX_ROUNDS, 2));
        assert!(!limit.reached(MAX_ROUNDS, 3), "one more item done");
        assert!(!limit.reached(2 * MAX_ROUNDS - 1, 3));
        assert!(limit.reached(2 * MAX_ROUNDS, 2), "redoing is no progress");
        assert!(limit.reached(2 * MAX_ROUNDS, 3));
    }
}

#[cfg(test)]
mod register_name_tests {
    use super::super::gate::BackendError;
    use super::*;

    /// modelM8's check_titles as it answers, or a reply without issues.
    struct Titles(Option<Value>, std::sync::Mutex<Vec<Value>>);

    impl Backend for Titles {
        async fn call(&self, tool: &str, args: Value) -> Result<Value, BackendError> {
            assert_eq!(tool, "check_titles");
            self.1.lock().unwrap().push(args);
            Ok(self.0.clone().unwrap_or_else(|| json!({"ok": true})))
        }
    }

    fn register() -> Vec<Value> {
        vec![
            json!({"id": "L0", "level": "L0", "name": "Ledningssystem"}),
            json!({"id": "S", "level": "L1", "name": "Sales"}),
            json!({"id": "LG", "level": "L2", "name": "Lead Generation"}),
        ]
    }

    #[test]
    fn the_names_are_in_the_default_language_stated_or_decided() {
        let decided = vec!["sv_SE".to_owned(), "en_GB".to_owned()];
        assert_eq!(register_language(&json!({}), &decided).unwrap(), "sv_SE");
        assert_eq!(
            register_language(&json!({"language": "Svenska"}), &decided).unwrap(),
            "sv_SE"
        );
        let other = register_language(&json!({"language": "en_GB"}), &decided).unwrap_err();
        assert!(other.contains("sv_SE"), "{other}");
        assert_eq!(
            register_language(&json!({"language": "sv_SE"}), &[]).unwrap(),
            "sv_SE"
        );
        assert!(
            register_language(&json!({}), &[])
                .unwrap_err()
                .contains("\"language\"")
        );
    }

    #[tokio::test]
    async fn every_broken_name_is_named_and_the_register_is_refused() {
        let backend = Titles(
            Some(json!({"ok": false, "checked": 3, "issues": [
                {"title": "Sales", "objectType": "process", "rule": "title-verb-form", "hint": "Börja med ett verb i infinitiv."},
                {"title": "Lead Generation", "objectType": "process", "rule": "title-language", "hint": "Skriv på svenska."},
                {"title": "Sales", "objectType": "process", "rule": "title-length", "hint": "Verb i infinitiv och substantiv."}
            ]})),
            Default::default(),
        );
        let problem =
            register_name_problems(&backend, &register(), "sv_SE", Duration::from_secs(1))
                .await
                .unwrap()
                .unwrap();
        assert!(problem.contains("2 name(s)"), "{problem}");
        assert!(
            problem.contains("S = \"Sales\", LG = \"Lead Generation\""),
            "{problem}"
        );
        assert!(
            problem.contains("- \"Sales\": title-verb-form: Börja med ett verb i infinitiv. title-length: Verb i infinitiv och substantiv."),
            "{problem}"
        );
        assert!(
            problem.contains("- \"Lead Generation\": title-language: Skriv på svenska."),
            "{problem}"
        );
        let sent = backend.1.lock().unwrap()[0].clone();
        assert_eq!(sent["language"], "sv_SE");
        assert_eq!(
            sent["titles"][0]["objectType"], "processMap",
            "the main map's name is no process name"
        );
        assert_eq!(
            sent["titles"][2],
            json!({"title": "Lead Generation", "objectType": "process"})
        );
    }

    #[tokio::test]
    async fn good_names_pass_and_an_unclear_answer_does_not() {
        let fine = Titles(
            Some(json!({"ok": true, "checked": 3, "issues": []})),
            Default::default(),
        );
        assert_eq!(
            register_name_problems(&fine, &register(), "sv_SE", Duration::from_secs(1)).await,
            Ok(None)
        );
        let unclear = Titles(None, Default::default());
        let error = register_name_problems(&unclear, &register(), "sv_SE", Duration::from_secs(1))
            .await
            .unwrap_err();
        assert!(error.contains("could not check"), "{error}");
    }

    #[test]
    fn the_pilot_choice_names_a_process_of_the_register() {
        let register = register();
        assert_eq!(
            pilot_process_problem(
                &json!({"pilotTitle": "Lead Generation", "processId": "LG"}),
                &register
            ),
            None
        );
        let named =
            pilot_process_problem(&json!({"pilotTitle": "lead generation "}), &register).unwrap();
        assert!(named.contains("\"processId\": \"LG\""), "{named}");
        let unknown =
            pilot_process_problem(&json!({"pilotTitle": "Annat", "processId": "X"}), &register)
                .unwrap();
        assert!(unknown.contains("one of the register's ids"), "{unknown}");
        // A pilot choice recorded before the id was required still finds its process.
        assert_eq!(
            context::pilot_process(&json!({"pilotTitle": "Lead Generation"}), &register).as_deref(),
            Some("LG")
        );
        assert_eq!(
            context::pilot_process(
                &json!({"pilotTitle": "Lead Generation", "processId": "X"}),
                &register
            )
            .as_deref(),
            Some("LG")
        );
        let twice = [
            register.clone(),
            vec![json!({"id": "LG2", "level": "L2", "name": "Lead generation"})],
        ]
        .concat();
        assert_eq!(
            context::pilot_process(&json!({"pilotTitle": "Lead Generation"}), &twice),
            None
        );
    }
}

#[cfg(test)]
mod handover_tests {
    use super::*;

    #[test]
    fn an_object_is_known_by_its_names_in_every_language() {
        let found = serde_json::json!({"symbols": [{"title": "Avtalat pris", "titles": {
            "sv": {"title": "Avtalat pris"}, "en": {"title": "Agreed price"}}}]});
        assert_eq!(
            super::object_names(&found),
            [("Avtalat pris".to_owned(), vec!["Agreed price".to_owned()])]
        );
    }

    #[test]
    fn what_one_activity_hands_to_the_next_is_given_out_too() {
        let mut scope = serde_json::json!({"inputs": [], "outputs": [{"title": "Budget"}]});
        let flow = serde_json::json!({"steps": [{"objectType": "BUSINESS_OBJECT", "title": "Roadmap",
            "inputs": [{"title": "Koordinera"}], "outputs": [{"title": "Följa upp"}]}]});
        assert!(super::missing_objects(&scope, &[], &["Roadmap"]).is_some());
        super::add_passed_on(&mut scope, &flow);
        assert!(super::missing_objects(&scope, &[], &["Roadmap"]).is_none());
    }

    #[test]
    fn a_name_a_letter_off_is_the_models_and_a_missing_one_is_left_out() {
        let scope = serde_json::json!({"inputs": [{"title": "Avtalat pris och startdatum"}],
            "outputs": [{"title": "Kontrakt"}]});
        let found = super::unmatched(
            &scope,
            &["Avtalad pris och startdatum"],
            &["Inskickad offert"],
        );
        assert_eq!(
            found.renamed,
            [(
                "Avtalad pris och startdatum".to_owned(),
                "Avtalat pris och startdatum".to_owned()
            )]
        );
        assert_eq!(found.missing, [(false, "Inskickad offert".to_owned())]);
        let register = serde_json::json!({"processes": [{"id": "area", "handovers": [
            {"from": "a", "to": "b", "object": "Inskickad offert"},
            {"from": "b", "to": "c", "object": "Kontrakt"}]}]});
        let changes =
            super::handover_changes(&register, "a", "Inskickad offert", Some(false), None);
        assert_eq!(
            changes,
            [
                serde_json::json!({"id": "area", "handovers": [{"from": "b", "to": "c", "object": "Kontrakt"}]})
            ]
        );
    }

    #[test]
    fn a_choice_is_told_from_a_yes_or_no() {
        use super::asks_to_choose;
        assert!(asks_to_choose(
            "**Omfattning**\n- Alternativ A: x\n- Alternativ B: y\n\nVilket ska jag göra?"
        ));
        assert!(asks_to_choose("Which of the two shall I keep?"));
        assert!(!asks_to_choose(
            "Får jag lägga till tre rutor, vilket knyter ihop kartan?"
        ));
    }

    #[test]
    fn a_misspelled_letter_is_the_same_object() {
        use super::one_letter_apart;
        assert!(one_letter_apart(
            "avtalat pris och startdatum",
            "avtalad pris och startdatum"
        ));
        assert!(one_letter_apart("kvalificerad post", "kvalificerade post"));
        assert!(!one_letter_apart("signerat avtal", "signerad avtalet"));
        assert!(!one_letter_apart("order 1", "order 2"));
    }

    #[test]
    fn a_handover_counts_in_any_language_of_the_object() {
        let scope = json!({
            "inputs": [{"title": "Leads"}],
            "outputs": [{"title": "Qualified Opportunity Record",
                "titles": ["Qualified Opportunity Record", "Kvalificerad möjlighetspost"]}],
        });
        let given = ["Kvalificerad möjlighetspost"];
        assert_eq!(missing_objects(&scope, &["leads"], &given), None);
        let why = missing_objects(&scope, &["Offert"], &given).unwrap();
        assert!(why.contains("\"Offert\"") && !why.contains("möjlighetspost"));
    }
}
