//! Agent-driven IMS runs: durable run state, commands, events and the single write gate.
//!
//! This module replaces the phase-by-phase IMS pipeline for new runs. The run lives on
//! the server (a closed tab stops nothing), every state change is one SQLite
//! transaction together with its event, and every 2c8 mutation passes `gate`.
//! Contract and fixtures: `tests/fixtures/ims_run/`.

#![allow(dead_code)]

pub(crate) mod agent;
mod budget;
mod chains;
mod compact;
pub(crate) mod context;
mod delivery;
mod descriptions;
mod detail;
mod detail_steps;
mod documents;
pub(crate) mod engine;
mod filing;
pub(crate) mod gate;
mod handover_review;
mod identity;
mod inference;
#[cfg(test)]
mod int_tests;
mod inventory;
mod languages;
mod names;
mod proposal;
mod proposal_review;
mod provision;
mod register;
pub(crate) mod routes;
pub(crate) mod sources_adapter;
mod statistics;
pub(crate) mod store;
mod structured;
#[cfg(test)]
pub(crate) mod tests;
mod toolset;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Longest text kept in one event message or data object. Events never carry source
/// documents or raw tool responses.
pub(crate) const MAX_EVENT_MESSAGE: usize = 2 * 1024;
pub(crate) const MAX_EVENT_DATA: usize = 8 * 1024;
pub(crate) const MAX_ARTIFACT_BYTES: usize = 1024 * 1024;
pub(crate) const MAX_KEY_LEN: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum RunState {
    Queued,
    Running,
    WaitingForDecision,
    Stopping,
    Stopped,
    Reconciling,
    Blocked,
    Completed,
}

impl RunState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::WaitingForDecision => "waitingForDecision",
            Self::Stopping => "stopping",
            Self::Stopped => "stopped",
            Self::Reconciling => "reconciling",
            Self::Blocked => "blocked",
            Self::Completed => "completed",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "queued" => Self::Queued,
            "running" => Self::Running,
            "waitingForDecision" => Self::WaitingForDecision,
            "stopping" => Self::Stopping,
            "stopped" => Self::Stopped,
            "reconciling" => Self::Reconciling,
            "blocked" => Self::Blocked,
            "completed" => Self::Completed,
            _ => return None,
        })
    }
}

/// What a write may do. Deleting, configuration changes and scripts are not a class:
/// they are never part of a mandate in the first delivery.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ToolClass {
    /// Reads only; needs no mandate.
    Read,
    /// Creates models, symbols or links that did not exist.
    Create,
    /// Changes something that exists, without removing it.
    Modify,
    /// Locks or unlocks the write scope of a repository.
    Lock,
}

/// The bounded authority a user's approval gives. Only `approve` creates or replaces
/// one; nothing the agent reports can widen it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Mandate {
    pub(crate) decision_id: String,
    pub(crate) repository_id: String,
    pub(crate) classes: Vec<ToolClass>,
    /// Area the mandate is limited to (agent-reported label shown to the user), if any.
    pub(crate) area: Option<String>,
    /// A directed change: only revision of what exists, nothing new.
    pub(crate) revision_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DecisionRequest {
    pub(crate) title: String,
    /// What the user is asked to decide, in the user's words.
    pub(crate) summary: String,
    /// Artifact/model references the decision rests on.
    #[serde(default)]
    pub(crate) evidence: Vec<String>,
    /// Repository the mandate would apply to, or `null` for a reserved new repository.
    #[serde(default)]
    pub(crate) repository_id: Option<String>,
    /// Classes the agent asks for; validated against policy, shown before approval.
    #[serde(default)]
    pub(crate) classes: Vec<ToolClass>,
    #[serde(default)]
    pub(crate) area: Option<String>,
    /// A repository JAIne is asked to create. Approval creates it; it grants no writes.
    #[serde(default)]
    pub(crate) new_repository: Option<NewRepository>,
    /// The repository languages as locale codes, the default first.
    #[serde(default)]
    pub(crate) languages: Vec<String>,
    /// What the user can choose between when the question is a choice. The first one is what
    /// the permissions asked for are for; any other is answered as a decision to do that
    /// instead.
    #[serde(default)]
    pub(crate) options: Vec<DecisionOption>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DecisionOption {
    pub(crate) label: String,
    /// What happens if the user chooses it, in one sentence.
    #[serde(default)]
    pub(crate) consequence: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NewRepository {
    pub(crate) name: String,
    pub(crate) primary_locale: String,
    #[serde(default)]
    pub(crate) secondary_locale: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KindChange {
    pub(crate) item_id: String,
    pub(crate) kind: String,
    /// Set when a detail flow turns out to be several: it becomes an overview of this kind
    /// and these are the detail flows under it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) processes: Vec<SplitProcess>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SplitProcess {
    pub(crate) id: String,
    pub(crate) name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PendingDecision {
    /// Set when the decision asks to change an overview's kind on the work list; JAIne makes
    /// the change itself when the user approves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) kind_change: Option<KindChange>,
    pub(crate) decision_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) purpose: Option<String>,
    /// Binding for the run once approved.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) languages: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) pilot_title: Option<String>,
    /// Set on a pilot review whose yes also lets the rest be built, as its question says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) grants_build: Option<bool>,
    pub(crate) title: String,
    pub(crate) summary: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) options: Vec<DecisionOption>,
    pub(crate) evidence: Vec<String>,
    pub(crate) evidence_revision: i64,
    pub(crate) repository_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) repository_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) primary_locale: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) secondary_locale: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) model_count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) is_empty: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) models_empty: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) previous_repository_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) previous_repository_name: Option<String>,
    pub(crate) classes: Vec<ToolClass>,
    pub(crate) area: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) new_repository: Option<NewRepository>,
    pub(crate) requested_at: i64,
}

#[derive(Clone, Debug)]
pub(crate) struct RepositoryIdentity {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) primary_locale: Option<String>,
    pub(crate) secondary_locale: Option<String>,
    pub(crate) model_count: Option<u64>,
    pub(crate) is_empty: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CheckpointRef {
    pub(crate) checkpoint_id: String,
    pub(crate) label: String,
    pub(crate) event_seq: i64,
    pub(crate) at: i64,
    /// True only when the models it refers to were read back after the last write.
    pub(crate) verified: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StopInfo {
    pub(crate) requested_at: i64,
    pub(crate) confirmed_at: Option<i64>,
    /// Writes sent but without a known outcome when the stop was confirmed.
    pub(crate) unknown_writes: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ForkedFrom {
    pub(crate) run_id: String,
    pub(crate) checkpoint_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OperationView {
    pub(crate) op_id: String,
    pub(crate) seq: i64,
    pub(crate) tool: String,
    pub(crate) class: ToolClass,
    pub(crate) repository_id: String,
    pub(crate) state: String,
    pub(crate) summary: String,
    pub(crate) evidence: Option<Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ArtifactRef {
    pub(crate) artifact_id: String,
    pub(crate) name: String,
    pub(crate) kind: String,
    pub(crate) version: i64,
    pub(crate) at: i64,
}

pub(crate) const PLAN_ITEMS: &[(&str, &str)] = &[
    ("sources", "Inventera och bedöma källor"),
    (
        "register",
        "Ta fram processregister och verksamhetsunderlag",
    ),
    ("preparation", "Stämma av underlag och förutsättningar"),
    ("design", "Utforma helhet och överlämningar"),
    ("pilot_scope", "Välja och förankra pilot och målrepo"),
    ("repository_setup", "Verifiera och förbereda målrepo"),
    ("pilot_build", "Bygga och verifiera pilotprocess"),
    ("pilot_approval", "Förankra pilot och gemensamma beslut"),
    ("build", "Bygga processer och översikter"),
    ("review", "Konsolidera och granska ledningssystemet"),
    ("delivery", "Sammanställa och bekräfta leverans"),
];

/// One phase: preparation, pilot_review, build or delivery.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PhaseView {
    pub(crate) id: String,
    /// done, current or waiting.
    pub(crate) status: String,
    /// When the phase was approved; for the build in progress, when it was allowed to start.
    pub(crate) at: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkEntry {
    pub(crate) id: String,
    /// L0 for the main process map, L1 and L2 for what is below it.
    pub(crate) kind: String,
    pub(crate) name: String,
    /// todo, active, done or update.
    pub(crate) status: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PlanItem {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) status: String,
    pub(crate) artifact_id: Option<String>,
    pub(crate) artifact_version: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ModelRef {
    pub(crate) model_id: String,
    pub(crate) title: String,
    pub(crate) verified: bool,
}

/// The model the run's agent uses. Not a secret; credentials never enter a run.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AgentChoice {
    pub(crate) provider: String,
    pub(crate) model: String,
    #[serde(default)]
    pub(crate) reasoning_effort: Option<String>,
    /// A level for one kind of work (see `REASONING_ROLES`); it takes the place of
    /// `reasoning_effort` while the run does that work.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(crate) reasoning_by_phase: std::collections::BTreeMap<String, String>,
}

/// The kinds of work a run can have its own reasoning level for.
pub(crate) const REASONING_ROLES: [&str; 4] = ["design", "pilot", "build", "wrapup"];

impl AgentChoice {
    /// The level for a kind of work: its own, else the run's general one.
    pub(crate) fn effort_for(&self, role: &str) -> Option<&str> {
        self.reasoning_by_phase
            .get(role)
            .or(self.reasoning_effort.as_ref())
            .map(String::as_str)
    }
}

/// The server-projected state of a run: the only thing a client renders from.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RunView {
    pub(crate) run_id: String,
    pub(crate) project_id: String,
    pub(crate) revision: i64,
    pub(crate) event_seq: i64,
    pub(crate) state: RunState,
    pub(crate) step: Option<String>,
    pub(crate) instruction_version: String,
    pub(crate) source_manifest_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) new_repository_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) approved_repository_name: Option<String>,
    pub(crate) agent: AgentChoice,
    pub(crate) repository_id: Option<String>,
    pub(crate) pending_decision: Option<PendingDecision>,
    pub(crate) mandate: Option<Mandate>,
    pub(crate) last_checkpoint: Option<CheckpointRef>,
    pub(crate) stop_info: Option<StopInfo>,
    pub(crate) unresolved_operations: Vec<OperationView>,
    pub(crate) artifacts: Vec<ArtifactRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) plan_items: Vec<PlanItem>,
    /// The run's four phases in order, for showing where it is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) phases: Vec<PhaseView>,
    /// The build's work list, one entry per process of the register.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) work: Vec<WorkEntry>,
    pub(crate) models: Vec<ModelRef>,
    pub(crate) forked_from: Option<ForkedFrom>,
    pub(crate) created_at: i64,
    pub(crate) updated_at: i64,
    #[serde(default)]
    pub(crate) active_inference: Option<Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Level {
    Info,
    Success,
    Error,
}

impl Level {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Success => "success",
            Self::Error => "error",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Event {
    pub(crate) seq: i64,
    pub(crate) run_id: String,
    /// Unix epoch milliseconds.
    pub(crate) at: i64,
    pub(crate) kind: String,
    pub(crate) level: Level,
    pub(crate) message: String,
    pub(crate) data: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EventPage {
    pub(crate) events: Vec<Event>,
    pub(crate) next_after: i64,
    pub(crate) snapshot_revision: i64,
    /// The client's cursor is ahead of the server: read the snapshot again.
    pub(crate) gap: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum CommandKind {
    Stop,
    Resume,
    Approve,
    RequestChanges,
    ForkFromCheckpoint,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Command {
    pub(crate) idempotency_key: String,
    pub(crate) expected_revision: i64,
    pub(crate) command: CommandKind,
    #[serde(default)]
    pub(crate) decision_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) repository_id: Option<String>,
    #[serde(default)]
    pub(crate) checkpoint_id: Option<String>,
    #[serde(default)]
    pub(crate) note: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CommandOutcome {
    pub(crate) run: RunView,
    /// For `forkFromCheckpoint`: the new run.
    pub(crate) forked: Option<RunView>,
    /// The exact retry of an earlier command; nothing was applied again.
    pub(crate) deduplicated: bool,
}

#[derive(Debug, PartialEq)]
pub(crate) enum StoreError {
    NotFound,
    /// The client's view is out of date; the current view is fetched by the caller.
    Stale,
    /// The idempotency key was used with a different payload.
    KeyReused,
    /// The command is not valid in the current state.
    Invalid(String),
    /// Another run holds the repository.
    Reserved(String),
    Storage(String),
}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Storage(error.to_string())
    }
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => f.write_str("run not found"),
            Self::Stale => f.write_str("the run changed; reload it"),
            Self::KeyReused => f.write_str("idempotency key reused with a different request"),
            Self::Invalid(why) => f.write_str(why),
            Self::Reserved(by) => write!(f, "the repository is reserved by run {by}"),
            Self::Storage(why) => write!(f, "run storage failed: {why}"),
        }
    }
}

static SOURCES: std::sync::OnceLock<std::sync::Arc<dyn agent::Sources>> =
    std::sync::OnceLock::new();

/// Connects the source library (B's adapter). Called once at start-up.
pub(crate) fn install_sources(sources: std::sync::Arc<dyn agent::Sources>) {
    let _ = SOURCES.set(sources);
}

/// Called when the router is built: the engine of this data directory gets the
/// production agent, and runs that were active at the last stop wait for `resume`.
pub(crate) fn install(config: &crate::config::Config, data: Option<&std::path::Path>) {
    let Some(data) = data else { return };
    if !data.exists() {
        return;
    }
    match engine::for_data(data) {
        Ok(engine) => {
            let sources = SOURCES
                .get()
                .cloned()
                .unwrap_or_else(|| std::sync::Arc::new(sources_adapter::Adapter));
            engine.set_default_factory(std::sync::Arc::new(agent::ProviderAgent {
                config: config.clone(),
                sources,
            }));
        }
        Err(error) => tracing::warn!(%error, "IMS run storage could not be opened"),
    }
}

/// Every other JAIne path that could change 2c8 asks this first: a repository reserved by
/// an IMS run is written only through that run's gate. An unreadable journal blocks too.
pub(crate) fn write_blocked(data: &std::path::Path, repository_id: &str) -> Option<String> {
    let repository = uuid::Uuid::parse_str(repository_id).ok()?.to_string();
    match store::for_data(data).and_then(|store| store.reserved_by(&repository)) {
        Ok(None) => None,
        Ok(Some(run)) => Some(format!(
            "The repository is reserved by IMS run {run}. Changes to it go through that run only; nothing was changed."
        )),
        Err(error) => Some(format!(
            "The IMS run journal cannot be read ({error}), so a change to the repository is not allowed; nothing was changed."
        )),
    }
}

/// How long a run that waits for a decision still counts as using its local model.
const WAITING_HOLDS_MODEL_MS: i64 = 60 * 60 * 1000;

/// The run that a request to this Ollama model would disturb, if any. A run's
/// provider keeps its work on the run's prompt only until something else is read.
pub(crate) fn run_holding_model(data: &std::path::Path, model: &str) -> Option<String> {
    if !data.join("ims-runs").exists() {
        return None;
    }
    store::for_data(data)
        .ok()?
        .run_holding_model(model, WAITING_HOLDS_MODEL_MS)
        .ok()?
}

/// Tells the run's history that something else used its model.
pub(crate) fn notice_model_use(data: &std::path::Path, model: &str) {
    if let Some(run) = run_holding_model(data, model)
        && let Ok(store) = store::for_data(data)
    {
        let _ = store.add_notice(
            &run,
            "En fråga i vanliga chatten använder samma modell. Körningen kan få vänta och läsa om sitt underlag.",
        );
    }
}
