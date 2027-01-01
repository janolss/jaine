//! Transactional run storage (SQLite). One mutation is one `BEGIN IMMEDIATE`
//! transaction: run status, revision and the event that explains them become
//! visible together. No transaction is ever held across a network call.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::*;

mod approval;
pub(crate) mod catalog;
mod coverage;
mod decision_text;
pub(crate) mod handovers;
pub(crate) mod proposals;
mod reads;
mod redo;
pub(crate) use redo::UNRESOLVED;
mod reviews;
mod schema;
use reads::{load, view};
use schema::{SCHEMA, migrate};
mod work;
pub(crate) use work::{WorkAction, WorkItem};

pub(crate) const DB_NAME: &str = "ims-runs.sqlite3";

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub(crate) fn digest(text: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(64);
    for byte in Sha256::digest(text.as_bytes()) {
        write!(&mut out, "{byte:02x}").expect("writing to a string cannot fail");
    }
    out
}

fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

fn json_text<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".into())
}

fn from_json<T: serde::de::DeserializeOwned>(text: Option<String>) -> Option<T> {
    text.and_then(|text| serde_json::from_str(&text).ok())
}

/// Why a write was not allowed to leave the server.
#[derive(Debug, PartialEq)]
pub(crate) enum Refusal {
    NotRunning(RunState),
    /// The worker was replaced (resume, restart) and may no longer write.
    StaleWorker,
    NoMandate,
    ClassNotAllowed(ToolClass),
    WrongRepository,
    UnresolvedWrites,
    Policy(String),
    Storage(String),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotRunning(state) => write!(f, "the run is {}, not running", state.as_str()),
            Self::StaleWorker => f.write_str("this worker no longer owns the run"),
            Self::NoMandate => f.write_str("no approved mandate allows writing yet"),
            Self::ClassNotAllowed(class) => {
                write!(f, "the mandate does not allow {class:?} changes")
            }
            Self::WrongRepository => f.write_str("the call does not target the run's repository"),
            Self::UnresolvedWrites => {
                f.write_str("an earlier write has an unknown outcome; no new write was sent")
            }
            Self::Policy(why) => f.write_str(why),
            Self::Storage(why) => write!(f, "write intent could not be stored: {why}"),
        }
    }
}

pub(crate) struct OpIntent {
    pub(crate) tool: String,
    pub(crate) class: ToolClass,
    pub(crate) repository_id: String,
    pub(crate) target: Option<String>,
    pub(crate) args_digest: String,
    pub(crate) summary: String,
    pub(crate) args: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OpResult {
    Succeeded,
    /// 2c8 answered with an error: known not applied.
    Failed,
    /// Failed before anything was sent.
    NotSent,
    /// Possibly sent, outcome not known.
    Unknown,
}

impl OpResult {
    fn state(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::NotSent => "notSent",
            Self::Unknown => "unknown",
        }
    }
}

struct Row {
    run_id: String,
    project_id: String,
    state: RunState,
    revision: i64,
    event_seq: i64,
    step: Option<String>,
    instruction_version: String,
    source_manifest_id: String,
    agent: AgentChoice,
    repository_id: Option<String>,
    pending_decision: Option<PendingDecision>,
    mandate: Option<Mandate>,
    last_checkpoint: Option<CheckpointRef>,
    stop_info: Option<StopInfo>,
    forked_from: Option<ForkedFrom>,
    worker_epoch: i64,
    created_at: i64,
    updated_at: i64,
}

struct NewEvent {
    kind: &'static str,
    level: Level,
    message: String,
    data: Value,
}

fn ev(kind: &'static str, level: Level, message: impl Into<String>, data: Value) -> NewEvent {
    NewEvent {
        kind,
        level,
        message: message.into(),
        data,
    }
}

pub(crate) struct Store {
    conn: Mutex<Connection>,
}

type Registry = Mutex<Vec<(PathBuf, Arc<Store>)>>;

fn registry() -> &'static Registry {
    static STORES: OnceLock<Registry> = OnceLock::new();
    STORES.get_or_init(Default::default)
}

/// The store of a user data directory, opened once per process.
pub(crate) fn for_data(data: &Path) -> Result<Arc<Store>, StoreError> {
    let mut stores = registry()
        .lock()
        .map_err(|_| StoreError::Storage("poisoned".into()))?;
    if let Some((_, store)) = stores.iter().find(|(path, _)| path == data) {
        return Ok(store.clone());
    }
    let dir = data.join("ims-runs");
    crate::platform::private_fs::create_parents(&dir).map_err(StoreError::Storage)?;
    crate::platform::private_fs::private_dir(&dir).map_err(StoreError::Storage)?;
    let store = Arc::new(Store::open(&dir.join(DB_NAME))?);
    stores.push((data.to_path_buf(), store.clone()));
    Ok(store)
}

impl Store {
    pub(crate) fn open(path: &Path) -> Result<Self, StoreError> {
        // Create the file privately first; SQLite then keeps its sidecar files alike.
        drop(crate::platform::private_fs::open_private(path, true).map_err(StoreError::Storage)?);
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch(SCHEMA)?;
        migrate(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    #[cfg(test)]
    pub(crate) fn open_memory() -> Self {
        let conn = Connection::open_in_memory().expect("memory db");
        conn.execute_batch(SCHEMA).expect("schema");
        Self {
            conn: Mutex::new(conn),
        }
    }

    pub(super) fn tx<T>(
        &self,
        f: impl FnOnce(&Transaction) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| StoreError::Storage("store lock poisoned".into()))?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let value = f(&tx)?;
        tx.commit()?;
        Ok(value)
    }

    /// Loads a run, lets `f` change it, bumps the revision, writes the events `f`
    /// produced and returns the new view, all in one transaction.
    fn mutate<T>(
        &self,
        run_id: &str,
        f: impl FnOnce(&Transaction, &mut Row) -> Result<(T, Vec<NewEvent>), StoreError>,
    ) -> Result<(T, RunView), StoreError> {
        self.tx(|tx| {
            let mut row = load(tx, run_id)?.ok_or(StoreError::NotFound)?;
            let (value, events) = f(tx, &mut row)?;
            commit_row(tx, &mut row, events)?;
            Ok((value, view(tx, &row)?))
        })
    }

    // ---- reads ---------------------------------------------------------------------

    pub(crate) fn view(&self, run_id: &str) -> Result<Option<RunView>, StoreError> {
        self.tx(|tx| match load(tx, run_id)? {
            Some(row) => Ok(Some(view(tx, &row)?)),
            None => Ok(None),
        })
    }

    pub(crate) fn events_after(
        &self,
        run_id: &str,
        after: i64,
        limit: i64,
    ) -> Result<EventPage, StoreError> {
        self.tx(|tx| {
            let row = load(tx, run_id)?.ok_or(StoreError::NotFound)?;
            let limit = limit.clamp(1, 500);
            let events: Vec<Event> = tx
                .prepare(
                    "SELECT seq, run_id, at, kind, level, message, data FROM events
                     WHERE run_id = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3",
                )?
                .query_map(params![run_id, after.max(0), limit], |r| {
                    let level: String = r.get(4)?;
                    let data: String = r.get(6)?;
                    Ok(Event {
                        seq: r.get(0)?,
                        run_id: r.get(1)?,
                        at: r.get(2)?,
                        kind: r.get(3)?,
                        level: match level.as_str() {
                            "success" => Level::Success,
                            "error" => Level::Error,
                            _ => Level::Info,
                        },
                        message: r.get(5)?,
                        data: serde_json::from_str(&data).unwrap_or(Value::Null),
                    })
                })?
                .collect::<Result<_, _>>()?;
            let next_after = events.last().map_or(after.max(0), |e| e.seq);
            Ok(EventPage {
                events,
                next_after,
                snapshot_revision: row.revision,
                gap: after > row.event_seq,
            })
        })
    }

    pub(crate) fn artifact(
        &self,
        run_id: &str,
        artifact_id: &str,
    ) -> Result<Option<(ArtifactRef, String, Value)>, StoreError> {
        self.tx(|tx| {
            Ok(tx
                .query_row(
                    "SELECT artifact_id, name, kind, version, at, content, source_refs
                     FROM artifacts WHERE run_id = ?1 AND artifact_id = ?2",
                    params![run_id, artifact_id],
                    |r| {
                        let refs: String = r.get(6)?;
                        Ok((
                            ArtifactRef {
                                artifact_id: r.get(0)?,
                                name: r.get(1)?,
                                kind: r.get(2)?,
                                version: r.get(3)?,
                                at: r.get(4)?,
                            },
                            r.get(5)?,
                            serde_json::from_str(&refs).unwrap_or(Value::Null),
                        ))
                    },
                )
                .optional()?)
        })
    }

    /// Free chat with a run: a comment or question for the agent. It is only text; it
    /// grants no permission and changes no mandate. Returns the event sequence.
    pub(crate) fn post_message(
        &self,
        run_id: &str,
        key: &str,
        text: &str,
    ) -> Result<(i64, bool), StoreError> {
        valid_key(key)?;
        let text = text.trim();
        if text.is_empty() || text.len() > 8000 {
            return Err(StoreError::Invalid("a message must be 1–8000 bytes".into()));
        }
        self.tx(|tx| {
            let mut row = load(tx, run_id)?.ok_or(StoreError::NotFound)?;
            if row.state == RunState::Completed {
                return Err(StoreError::Invalid("the run is completed".into()));
            }
            let existing: Option<(i64, String)> = tx
                .query_row(
                    "SELECT seq, text FROM run_messages WHERE run_id = ?1 AND idem_key = ?2",
                    params![run_id, key],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if let Some((seq, stored)) = existing {
                if stored != text { return Err(StoreError::KeyReused); }
                let event_seq = tx.query_row(
                    "SELECT seq FROM events WHERE run_id=?1 AND kind='user.message' AND json_extract(data, '$.messageSeq')=?2",
                    params![run_id, seq], |r| r.get(0)
                )?;
                return Ok((event_seq, false));
            }
            let seq: i64 = tx.query_row(
                "SELECT COALESCE(MAX(seq),0)+1 FROM run_messages WHERE run_id = ?1",
                [run_id],
                |r| r.get(0),
            )?;
            tx.execute(
                "INSERT INTO run_messages (run_id, seq, idem_key, text, at) VALUES (?1,?2,?3,?4,?5)",
                params![run_id, seq, key, text, now_ms()],
            )?;
            row.event_seq += 1;
            tx.execute(
                "INSERT INTO events (run_id, seq, at, kind, level, message, data) VALUES (?1,?2,?3,'user.message','info',?4,?5)",
                params![run_id, row.event_seq, now_ms(), clip(text, MAX_EVENT_MESSAGE), json!({"messageSeq": seq}).to_string()],
            )?;
            tx.execute("UPDATE runs SET event_seq = ?2 WHERE run_id = ?1", params![run_id, row.event_seq])?;
            Ok((row.event_seq, true))
        })
    }

    /// Changes the reasoning levels of a run that is not completed. They take effect from
    /// the agent's next request.
    pub(crate) fn set_reasoning(
        &self,
        run_id: &str,
        effort: Option<String>,
        by_phase: std::collections::BTreeMap<String, String>,
        model: Option<String>,
    ) -> Result<(), StoreError> {
        self.tx(|tx| {
            let mut row = load(tx, run_id)?.ok_or(StoreError::NotFound)?;
            if row.state == RunState::Completed {
                return Err(StoreError::Invalid("the run is completed".into()));
            }
            row.agent.reasoning_effort = effort;
            row.agent.reasoning_by_phase = by_phase;
            if let Some(model) = model.filter(|model| *model != row.agent.model) {
                if model.trim().is_empty() || model.len() > 200 || model.chars().any(char::is_control) {
                    return Err(StoreError::Invalid("the model name is not valid".into()));
                }
                if row.agent.provider != "ollama" {
                    return Err(StoreError::Invalid("only a local Ollama model can be changed during a run".into()));
                }
                row.event_seq += 1;
                tx.execute(
                    "INSERT INTO events (run_id, seq, at, kind, level, message, data) VALUES (?1,?2,?3,'model.changed','info',?4,?5)",
                    params![run_id, row.event_seq, now_ms(), "AI-modellen byttes", json!({"from": row.agent.model, "to": model, "by": "user"}).to_string()],
                )?;
                row.agent.model = model;
            }
            row.event_seq += 1;
            let data = json!({"reasoningEffort": row.agent.reasoning_effort, "reasoningByPhase": row.agent.reasoning_by_phase, "by": "user"});
            tx.execute(
                "INSERT INTO events (run_id, seq, at, kind, level, message, data) VALUES (?1,?2,?3,'reasoning.changed','info',?4,?5)",
                params![run_id, row.event_seq, now_ms(), "Resonemangsnivåerna ändrades", data.to_string()],
            )?;
            tx.execute(
                "UPDATE runs SET agent = ?2, event_seq = ?3 WHERE run_id = ?1",
                params![run_id, json_text(&row.agent), row.event_seq],
            )?;
            Ok(())
        })
    }

    /// What a delivery review would be refused for right now, without asking for one: every
    /// final check that is missing after the last write, and what the delivery gate itself
    /// says. Nothing is changed. Meant for looking at a run that stopped, and for tests.
    pub(crate) fn delivery_check(&self, run_id: &str) -> Result<Value, StoreError> {
        self.tx(|tx| {
            let row = load(tx, run_id)?.ok_or(StoreError::NotFound)?;
            let missing = missing_delivery_checks(tx, &row)?;
            let refusal = match validate_delivery_coverage(tx, &row) {
                Ok(()) => None,
                Err(error) => Some(error.to_string()),
            };
            let items = plan_items(tx, &row)?;
            let requirements: Vec<Value> = required_items("delivery_review").unwrap_or_default().iter()
                .map(|id| json!({"id": id, "status": items.iter().find(|item| item.id == *id).map_or("missing", |item| if item.status == "done" { "satisfied" } else { "stale" })}))
                .collect();
            Ok(json!({"ready": missing.is_empty() && refusal.is_none(), "missing": missing, "gate": refusal, "evidence": requirements}))
        })
    }

    /// Why the run may not be blocked: the delivery checks list something the model can still do itself.
    pub(crate) fn block_refusal(&self, run_id: &str) -> Option<String> {
        self.tx(|tx| {
            let row = load(tx, run_id)?.ok_or(StoreError::NotFound)?;
            if row.instruction_version != "ims-plan-v3" {
                return Ok(None);
            }
            let missing = missing_delivery_checks(tx, &row)?;
            Ok((!missing.is_empty()).then(|| format!("Do not block the run: this is still yours to do. {}. Do it, then ask for the delivery decision with ims_request_decision. Block only for an obstacle you cannot remove, such as a backend that does not answer.", missing.join("; "))))
        })
        .unwrap_or(None)
    }

    pub(crate) fn delivery_missing(&self, run_id: &str) -> Vec<String> {
        self.tx(|tx| {
            let row = load(tx, run_id)?.ok_or(StoreError::NotFound)?;
            missing_delivery_checks(tx, &row)
        })
        .unwrap()
    }

    /// The titles the latest review of a model found declared as proper names, and those the
    /// draft it is drawn from holds in the same words in every language.
    pub(crate) fn proper_names(&self, run_id: &str, model_id: &str) -> Vec<String> {
        let process: Option<String> = self
            .tx(|tx| {
                Ok(tx
                    .query_row(
                        "SELECT substr(node,7) FROM ims_results WHERE run_id=?1 AND node LIKE 'model/%'
 AND json_extract(payload,'$.modelId')=?2 ORDER BY current DESC, version DESC LIMIT 1",
                        params![run_id, model_id],
                        |r| r.get(0),
                    )
                    .optional()?)
            })
            .unwrap_or_default();
        let drawn = process
            .and_then(|id| self.active_proposal(run_id, &id).ok().flatten())
            .map(|(_, p)| super::descriptions::unchanged(&p))
            .unwrap_or_default();
        let declared: Vec<String> = self
            .tx(|tx| {
                let stored: Option<String> = tx
                    .query_row(
                        "SELECT unchanged FROM translation_reviews WHERE run_id=?1 AND model_id=?2",
                        params![run_id, model_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                Ok(stored
                    .and_then(|names| serde_json::from_str(&names).ok())
                    .unwrap_or_default())
            })
            .unwrap_or_default();
        let mut names = declared;
        names.extend(drawn);
        let mut seen = std::collections::HashSet::new();
        names.retain(|name| seen.insert(name.to_lowercase()));
        names
    }

    /// Whether a model has been reviewed since the last write that can have changed it.
    pub(crate) fn model_review_current(&self, run_id: &str, model_id: &str) -> bool {
        self.tx(|tx| current_model_review(tx, run_id, model_id))
            .unwrap_or(false)
    }

    /// The run's models whose review is older than the last write that can have changed them.
    pub(crate) fn stale_models(&self, run_id: &str) -> Vec<String> {
        self.tx(|tx| {
            let models = tx
                .prepare("SELECT model_id FROM models WHERE run_id=?1 ORDER BY model_id")?
                .query_map([run_id], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            let mut stale = Vec::new();
            for model in models {
                if !current_model_review(tx, run_id, &model)? {
                    stale.push(model);
                }
            }
            Ok(stale)
        })
        .unwrap_or_default()
    }

    /// Whether the latest review of a model found titles missing or identical across languages.
    pub(crate) fn translations_open(&self, run_id: &str, model_id: &str) -> bool {
        self.tx(|tx| Ok(tx.query_row("SELECT EXISTS(SELECT 1 FROM translation_reviews WHERE run_id=?1 AND model_id=?2 AND passed=0)", params![run_id, model_id], |r| r.get(0))?)).unwrap_or(false)
    }

    /// Messages the agent has not seen yet; marks them delivered.
    pub(crate) fn take_messages(&self, run_id: &str) -> Result<Vec<(i64, String)>, StoreError> {
        self.tx(|tx| {
            let texts: Vec<(i64, String)> = tx
                .prepare("SELECT seq, text FROM run_messages WHERE run_id = ?1 AND delivered = 0 ORDER BY seq")?
                .query_map([run_id], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            if !texts.is_empty() {
                tx.execute("UPDATE run_messages SET delivered = 1 WHERE run_id = ?1", [run_id])?;
            }
            Ok(texts)
        })
    }

    pub(crate) fn undelivered_messages(
        &self,
        run_id: &str,
    ) -> Result<Vec<(i64, String)>, StoreError> {
        self.tx(|tx| Ok(tx.prepare("SELECT seq,text FROM run_messages WHERE run_id=?1 AND delivered=0 ORDER BY seq")?
            .query_map([run_id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?))
    }

    pub(crate) fn acknowledge_messages(
        &self,
        run_id: &str,
        epoch: i64,
        through: i64,
    ) -> Result<(), StoreError> {
        self.tx(|tx| {
            let row = load(tx, run_id)?.ok_or(StoreError::NotFound)?;
            if row.worker_epoch != epoch
                || !matches!(row.state, RunState::Running | RunState::Reconciling)
            {
                return Err(StoreError::Invalid(
                    "this worker no longer owns the run".into(),
                ));
            }
            tx.execute(
                "UPDATE run_messages SET delivered=1 WHERE run_id=?1 AND seq<=?2",
                params![run_id, through],
            )?;
            Ok(())
        })
    }

    pub(crate) fn recent_messages(
        &self,
        run_id: &str,
        limit: i64,
    ) -> Result<Vec<(i64, String)>, StoreError> {
        self.tx(|tx| Ok(tx.prepare(
            "SELECT seq,text FROM (SELECT seq,text FROM run_messages WHERE run_id=?1 ORDER BY seq DESC LIMIT ?2) ORDER BY seq")?
            .query_map(params![run_id, limit], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?))
    }

    pub(crate) fn message_history(
        &self,
        run_id: &str,
        after: i64,
        limit: i64,
    ) -> Result<Vec<(i64, String)>, StoreError> {
        self.tx(|tx| Ok(tx.prepare("SELECT seq, text FROM run_messages WHERE run_id=?1 AND seq>?2 ORDER BY seq LIMIT ?3")?
            .query_map(params![run_id, after, limit], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?))
    }

    /// The latest version of an artifact, by name.
    pub(crate) fn artifact_by_name(
        &self,
        run_id: &str,
        name: &str,
    ) -> Result<Option<(ArtifactRef, String)>, StoreError> {
        self.tx(|tx| {
            Ok(tx
                .query_row(
                    "SELECT artifact_id, name, kind, version, at, content FROM artifacts
                     WHERE run_id = ?1 AND name = ?2 ORDER BY version DESC LIMIT 1",
                    params![run_id, name],
                    |r| {
                        Ok((
                            ArtifactRef {
                                artifact_id: r.get(0)?,
                                name: r.get(1)?,
                                kind: r.get(2)?,
                                version: r.get(3)?,
                                at: r.get(4)?,
                            },
                            r.get(5)?,
                        ))
                    },
                )
                .optional()?)
        })
    }

    pub(crate) fn artifact_version(
        &self,
        run_id: &str,
        name: &str,
        version: i64,
    ) -> Result<Option<(ArtifactRef, String, Value)>, StoreError> {
        self.tx(|tx| {
            let id: Option<String> = tx.query_row(
                "SELECT artifact_id FROM artifacts WHERE run_id = ?1 AND name = ?2 AND version = ?3",
                params![run_id, name, version], |row| row.get(0)
            ).optional()?;
            Ok(id)
        }).and_then(|id| match id {
            Some(id) => self.artifact(run_id, &id),
            None => Ok(None),
        })
    }

    /// The run that holds a repository, if any. Other JAIne write paths must refuse.
    pub(crate) fn reserved_by(&self, repository_id: &str) -> Result<Option<String>, StoreError> {
        self.tx(|tx| reserved_by(tx, repository_id))
    }

    /// Runs that were active when the server last stopped, for the start-up check.
    /// The projects that have runs.
    pub(crate) fn project_ids_with_runs(&self) -> Result<Vec<String>, StoreError> {
        self.tx(|tx| {
            Ok(tx
                .prepare("SELECT DISTINCT project_id FROM runs")?
                .query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()?)
        })
    }

    /// Removes every run of a project with all that belongs to it. A run that is still working
    /// (a worker may be using it) blocks the deletion and nothing is removed.
    pub(crate) fn delete_project_runs(&self, project_id: &str) -> Result<usize, StoreError> {
        self.tx(|tx| {
            let working: i64 = tx.query_row(
                "SELECT COUNT(*) FROM runs WHERE project_id = ?1 AND state IN ('queued','running','stopping','reconciling')",
                [project_id], |r| r.get(0))?;
            if working > 0 {
                return Err(StoreError::Invalid("a run of the project is still working".into()));
            }
            let tables: Vec<String> = tx.prepare(
                "SELECT m.name FROM sqlite_master m JOIN pragma_table_info(m.name) c
                 WHERE m.type = 'table' AND c.name = 'run_id' AND m.name != 'runs'",
            )?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
            for table in tables {
                tx.execute(&format!("DELETE FROM \"{table}\" WHERE run_id IN (SELECT run_id FROM runs WHERE project_id = ?1)"), [project_id])?;
            }
            Ok(tx.execute("DELETE FROM runs WHERE project_id = ?1", [project_id])?)
        })
    }

    pub(crate) fn active_run_ids(&self) -> Result<Vec<String>, StoreError> {
        self.tx(|tx| {
            Ok(tx
                .prepare(
                    "SELECT run_id FROM runs WHERE state IN
                     ('queued','running','waitingForDecision','stopping','reconciling')",
                )?
                .query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()?)
        })
    }

    /// The run whose model work another request to this local model would disturb: one
    /// that is working, or has waited for a decision for less than `waiting_ms`.
    pub(crate) fn run_holding_model(
        &self,
        model: &str,
        waiting_ms: i64,
    ) -> Result<Option<String>, StoreError> {
        for id in self.active_run_ids()? {
            if let Some(view) = self.view(&id)?
                && view.agent.provider == "ollama"
                && view.agent.model == model
                && (view.state != RunState::WaitingForDecision
                    || now_ms() - view.updated_at < waiting_ms)
            {
                return Ok(Some(id));
            }
        }
        Ok(None)
    }

    /// Adds a line to a run's history from outside its worker. Nothing else changes.
    pub(crate) fn add_notice(&self, run_id: &str, message: &str) -> Result<(), StoreError> {
        self.tx(|tx| {
            let mut row = load(tx, run_id)?.ok_or(StoreError::NotFound)?;
            row.event_seq += 1;
            tx.execute(
                "INSERT INTO events (run_id, seq, at, kind, level, message, data) VALUES (?1,?2,?3,'context.warning','info',?4,'{}')",
                params![row.run_id, row.event_seq, now_ms(), clip(message, MAX_EVENT_MESSAGE)],
            )?;
            tx.execute("UPDATE runs SET event_seq = ?2 WHERE run_id = ?1", params![row.run_id, row.event_seq])?;
            Ok(())
        })
    }

    // ---- create, commands ----------------------------------------------------------

    #[cfg(test)]
    pub(crate) fn create_run(
        &self,
        project_id: &str,
        key: &str,
        source_manifest_id: &str,
        instruction_version: &str,
        agent: &AgentChoice,
    ) -> Result<(RunView, bool), StoreError> {
        self.create_run_with_target(
            project_id,
            key,
            source_manifest_id,
            instruction_version,
            agent,
            None,
        )
    }

    pub(crate) fn create_run_with_target(
        &self,
        project_id: &str,
        key: &str,
        source_manifest_id: &str,
        instruction_version: &str,
        agent: &AgentChoice,
        new_name: Option<&str>,
    ) -> Result<(RunView, bool), StoreError> {
        self.create_configured(
            project_id,
            key,
            source_manifest_id,
            instruction_version,
            agent,
            new_name,
            false,
        )
    }

    pub(crate) fn detail_enabled(&self, run: &str) -> Result<bool, StoreError> {
        self.tx(|tx| {
            Ok(tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM ims_detail_runs WHERE run_id=?1 AND version=1)",
                [run],
                |r| r.get(0),
            )?)
        })
    }

    pub(crate) fn require_inventory(&self, run: &str) -> Result<(), StoreError> {
        self.tx(|tx| {
            if coverage::report(tx, run)?.is_none() {
                return Err(StoreError::Invalid("missing inventory".into()));
            }
            coverage::check(tx, run)
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn create_configured(
        &self,
        project_id: &str,
        key: &str,
        source_manifest_id: &str,
        instruction_version: &str,
        agent: &AgentChoice,
        new_name: Option<&str>,
        structured: bool,
    ) -> Result<(RunView, bool), StoreError> {
        let new_name = new_name.map(str::trim);
        if new_name.is_some_and(|s| {
            s.is_empty()
                || s.chars().count() > super::provision::MAX_NAME
                || s.chars().any(char::is_control)
        }) {
            return Err(StoreError::Invalid("Invalid new repository name".into()));
        }
        valid_key(key)?;
        if source_manifest_id.trim().is_empty() || instruction_version.trim().is_empty() {
            return Err(StoreError::Invalid(
                "sourceManifestId and instructionVersion are required".into(),
            ));
        }
        if agent.provider.trim().is_empty() || agent.model.trim().is_empty() {
            return Err(StoreError::Invalid(
                "provider and model are required".into(),
            ));
        }
        let hash = digest(&format!(
            "{project_id}\n{source_manifest_id}\n{instruction_version}\n{}",
            json_text(agent)
        ));
        let hash = if structured {
            digest(&format!("{hash}:ims-detail-v1"))
        } else {
            hash
        };
        // Preserve the original idempotency hash for clients without a target.
        let hash = match new_name {
            Some(name) => digest(&format!("{hash}:new:{name}")),
            None => hash,
        };
        self.tx(|tx| {
            let existing: Option<(String, String)> = tx
                .query_row(
                    "SELECT run_id, create_hash FROM runs WHERE project_id = ?1 AND create_key = ?2",
                    params![project_id, key],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if let Some((run_id, stored)) = existing {
                if stored != hash {
                    return Err(StoreError::KeyReused);
                }
                let row = load(tx, &run_id)?.ok_or(StoreError::NotFound)?;
                return Ok((view(tx, &row)?, false));
            }
            let now = now_ms();
            let mut row = Row {
                run_id: Uuid::new_v4().to_string(),
                project_id: project_id.to_owned(),
                state: RunState::Queued,
                revision: 0,
                event_seq: 0,
                step: None,
                instruction_version: instruction_version.to_owned(),
                source_manifest_id: source_manifest_id.to_owned(),
                agent: agent.clone(),
                repository_id: None,
                pending_decision: None,
                mandate: None,
                last_checkpoint: None,
                stop_info: None,
                forked_from: None,
                worker_epoch: 0,
                created_at: now,
                updated_at: now,
            };
            tx.execute(
                "INSERT INTO runs (run_id, project_id, state, revision, event_seq, instruction_version,
                   source_manifest_id, agent, worker_epoch, create_key, create_hash, created_at, updated_at)
                 VALUES (?1,?2,'queued',0,0,?3,?4,?8,0,?5,?6,?7,?7)",
                params![row.run_id, project_id, instruction_version, source_manifest_id, key, hash, now, json_text(agent)],
            )?;
            if structured {
                tx.execute("INSERT INTO ims_detail_runs(run_id,version) VALUES(?1,1)",[&row.run_id])?;
            }
            if let Some(name) = new_name {
                tx.execute("INSERT INTO new_repository_targets(run_id,name) VALUES(?1,?2)",params![row.run_id,name])?;
            }
            commit_row(
                tx,
                &mut row,
                vec![ev("run.created", Level::Info, "Körningen startades", json!({}))],
            )?;
            Ok((view(tx, &row)?, true))
        })
    }

    pub(crate) fn command(
        &self,
        run_id: &str,
        command: &Command,
    ) -> Result<CommandOutcome, StoreError> {
        valid_key(&command.idempotency_key)?;
        let hash = digest(&json_text(command));
        // Exact retries are answered before the revision check.
        let stored = self.tx(|tx| {
            Ok(tx
                .query_row(
                    "SELECT hash, result FROM commands WHERE run_id = ?1 AND idem_key = ?2",
                    params![run_id, command.idempotency_key],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                )
                .optional()?)
        })?;
        if let Some((stored_hash, result)) = stored {
            // The retry carries the same revision as the first attempt, not the current one.
            if stored_hash != digest(&json_text(command)) {
                return Err(StoreError::KeyReused);
            }
            let run = self.view(run_id)?.ok_or(StoreError::NotFound)?;
            let forked = serde_json::from_str::<Value>(&result)
                .ok()
                .and_then(|v| v["forkedRunId"].as_str().map(str::to_owned))
                .map(|id| self.view(&id))
                .transpose()?
                .flatten();
            return Ok(CommandOutcome {
                run,
                forked,
                deduplicated: true,
            });
        }
        self.tx(|tx| {
            let mut row = load(tx, run_id)?.ok_or(StoreError::NotFound)?;
            // Stopping is safe from any view; every other command needs the current one.
            if row.revision != command.expected_revision && command.command != CommandKind::Stop {
                return Err(StoreError::Stale);
            }
            let note = command.note.as_deref().map(|n| clip(n, 2000));
            let mut forked_id = None;
            let events = match command.command {
                CommandKind::Stop => stop(tx, &mut row)?,
                CommandKind::Resume => resume(tx, &mut row)?,
                CommandKind::Approve => {
                    if command.repository_id.as_ref().is_some_and(|id| {
                        row.pending_decision
                            .as_ref()
                            .and_then(|d| d.repository_id.as_ref())
                            != Some(id)
                    }) {
                        return Err(StoreError::Stale);
                    }
                    approve(
                        tx,
                        &mut row,
                        command.decision_id.as_deref(),
                        note.as_deref(),
                    )?
                }
                CommandKind::RequestChanges => request_changes(
                    tx,
                    &mut row,
                    command.decision_id.as_deref(),
                    note.as_deref(),
                )?,
                CommandKind::ForkFromCheckpoint => {
                    let id = fork(tx, &mut row, command.checkpoint_id.as_deref())?;
                    forked_id = Some(id.clone());
                    vec![ev(
                        "fork.created",
                        Level::Info,
                        "Omgjord från tidigare punkt",
                        json!({"forkedRunId": id, "checkpointId": command.checkpoint_id}),
                    )]
                }
            };
            commit_row(tx, &mut row, events)?;
            tx.execute(
                "INSERT INTO commands (run_id, idem_key, hash, result, at) VALUES (?1,?2,?3,?4,?5)",
                params![
                    run_id,
                    command.idempotency_key,
                    hash,
                    json!({"forkedRunId": forked_id}).to_string(),
                    now_ms()
                ],
            )?;
            let run = view(tx, &row)?;
            let forked = match forked_id {
                Some(id) => {
                    let forked_row = load(tx, &id)?.ok_or(StoreError::NotFound)?;
                    Some(view(tx, &forked_row)?)
                }
                None => None,
            };
            Ok(CommandOutcome {
                run,
                forked,
                deduplicated: false,
            })
        })
    }

    // ---- worker side ---------------------------------------------------------------

    /// Claims a queued run for a worker. Returns the epoch the worker must present.
    pub(crate) fn claim(&self, run_id: &str) -> Result<i64, StoreError> {
        let (epoch, _) = self.mutate(run_id, |_, row| {
            if row.state != RunState::Queued {
                return Err(StoreError::Invalid(format!(
                    "run is {}, not queued",
                    row.state.as_str()
                )));
            }
            row.worker_epoch += 1;
            row.state = RunState::Running;
            Ok((
                row.worker_epoch,
                vec![ev(
                    "run.started",
                    Level::Info,
                    "Agenten startade",
                    json!({}),
                )],
            ))
        })?;
        Ok(epoch)
    }

    pub(crate) fn worker_state(&self, run_id: &str) -> Result<(RunState, i64), StoreError> {
        self.tx(|tx| {
            let row = load(tx, run_id)?.ok_or(StoreError::NotFound)?;
            Ok((row.state, row.worker_epoch))
        })
    }

    pub(crate) fn last_inference_context(&self, run_id: &str) -> Result<Option<Value>, StoreError> {
        self.tx(|tx| {
            let context: Option<String> = tx.query_row(
                "SELECT json_extract(data, '$.context') FROM events WHERE run_id=?1
                 AND kind IN ('provider.waiting','provider.activity','provider.finished')
                 AND kind='provider.waiting' AND json_type(data, '$.context')='object' ORDER BY seq DESC LIMIT 1",
                [run_id], |row| row.get(0),
            ).optional()?;
            Ok(from_json(context))
        })
    }

    /// The approved repository creation, and whether it may already have been sent.
    pub(crate) fn pending_provision(
        &self,
        run_id: &str,
    ) -> Result<Option<(super::NewRepository, bool)>, StoreError> {
        self.tx(|tx| {
            let row: Option<(String, bool)> = tx
                .query_row(
                    "SELECT request, sent FROM provisions WHERE run_id=?1",
                    [run_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            row.map(|(request, sent)| {
                serde_json::from_str(&request)
                    .map(|request| (request, sent))
                    .map_err(|_| StoreError::Storage("invalid repository request".into()))
            })
            .transpose()
        })
    }

    pub(crate) fn mark_provision_sent(
        &self,
        run_id: &str,
        epoch: i64,
        sent: bool,
    ) -> Result<(), StoreError> {
        self.owned(
            run_id,
            epoch,
            &[RunState::Running, RunState::Reconciling],
            |tx, row| {
                tx.execute(
                    "UPDATE provisions SET sent=?2 WHERE run_id=?1",
                    params![row.run_id, sent],
                )?;
                Ok(((), Vec::new()))
            },
        )?;
        Ok(())
    }

    /// The creation did not happen and will not be retried.
    pub(crate) fn drop_provision(&self, run_id: &str, epoch: i64) -> Result<(), StoreError> {
        self.owned(
            run_id,
            epoch,
            &[RunState::Running, RunState::Reconciling],
            |tx, row| {
                tx.execute("DELETE FROM provisions WHERE run_id=?1", [&row.run_id])?;
                Ok(((), Vec::new()))
            },
        )?;
        Ok(())
    }

    /// Binds and reserves the created repository for this run.
    pub(crate) fn finish_provision(
        &self,
        run_id: &str,
        epoch: i64,
        repository_id: &str,
    ) -> Result<Option<String>, StoreError> {
        let (pilot, _) = self.owned(
            run_id,
            epoch,
            &[RunState::Running, RunState::Reconciling],
            |tx, row| {
                reserve(tx, row, repository_id)?;
                tx.execute(
                    "DELETE FROM reservations WHERE run_id=?1 AND repository_id<>?2",
                    params![row.run_id, repository_id],
                )?;
                row.repository_id = Some(repository_id.to_owned());
                tx.execute("DELETE FROM provisions WHERE run_id=?1", [&row.run_id])?;
                let mut events = vec![ev(
                    "repository.created",
                    Level::Success,
                    "Repot skapades",
                    json!({"repositoryId": repository_id}),
                )];
                let preparation =
                    if row.instruction_version == "ims-plan-v3" && row.mandate.is_none() {
                        pilot_from_preparation(tx, row)?
                    } else {
                        None
                    };
                let pilot = preparation.as_ref().and_then(|p| p.pilot_title.clone());
                if let Some(preparation) = &preparation {
                    grant_pilot(tx, row, preparation, repository_id, &mut events)?;
                }
                Ok((pilot, events))
            },
        )?;
        Ok(pilot)
    }

    /// Tools loaded beyond a phase's own, in the order they were loaded.
    pub(crate) fn active_tools(
        &self,
        run_id: &str,
        phase: &str,
    ) -> Result<Vec<String>, StoreError> {
        self.tx(|tx| {
            let mut query = tx.prepare(
                "SELECT name FROM phase_tools WHERE run_id=?1 AND phase=?2 ORDER BY rowid",
            )?;
            let rows = query.query_map([run_id, phase], |r| r.get(0))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    pub(crate) fn add_tool(&self, run_id: &str, phase: &str, name: &str) -> Result<(), StoreError> {
        self.tx(|tx| {
            tx.execute(
                "INSERT OR IGNORE INTO phase_tools (run_id, phase, name) VALUES (?1,?2,?3)",
                params![run_id, phase, name],
            )?;
            Ok(())
        })
    }

    /// The languages an approved decision settled for the run; empty before that.
    pub(crate) fn decided_languages(&self, run_id: &str) -> Result<Vec<String>, StoreError> {
        self.tx(|tx| decided_languages(tx, run_id))
    }

    pub(crate) fn note_source_read(
        &self,
        run_id: &str,
        source_id: &str,
        name: &str,
    ) -> Result<(), StoreError> {
        self.tx(|tx| {
            tx.execute(
                "INSERT OR IGNORE INTO source_reads (run_id, source_id, name) VALUES (?1,?2,?3)",
                params![run_id, source_id, name],
            )?;
            Ok(())
        })
    }

    /// One query per brief, independent of the number of sources.
    pub(crate) fn inventory_progress(
        &self,
        run_id: &str,
    ) -> Result<std::collections::BTreeMap<String, super::inventory::Progress>, StoreError> {
        self.tx(|tx| {
            let mut query = tx.prepare(
                "SELECT source_id, upto, complete, failed FROM source_progress WHERE run_id=?1",
            )?;
            Ok(query
                .query_map([run_id], |r| {
                    Ok((
                        r.get(0)?,
                        super::inventory::Progress {
                            upto: r.get::<_, i64>(1)?.max(0) as u64,
                            complete: r.get(2)?,
                            failed: r.get(3)?,
                        },
                    ))
                })?
                .collect::<Result<_, _>>()?)
        })
    }

    pub(crate) fn source_progress(
        &self,
        run_id: &str,
        source_id: &str,
    ) -> Result<super::inventory::Progress, StoreError> {
        self.tx(|tx| {
            Ok(tx
                .query_row(
                    "SELECT upto, complete, failed FROM source_progress WHERE run_id=?1 AND source_id=?2",
                    params![run_id, source_id],
                    |r| {
                        Ok(super::inventory::Progress {
                            upto: r.get::<_, i64>(0)?.max(0) as u64,
                            complete: r.get(1)?,
                            failed: r.get(2)?,
                        })
                    },
                )
                .optional()?
                .unwrap_or_default())
        })
    }

    pub(crate) fn set_source_progress(
        &self,
        run_id: &str,
        source_id: &str,
        progress: super::inventory::Progress,
    ) -> Result<(), StoreError> {
        self.tx(|tx| {
            if (progress.complete || progress.upto > 0) && !coverage::preparation_approved(tx, run_id)? {
                tx.execute(
                    "UPDATE inventory_manifest SET excluded_reason=NULL
                     WHERE run_id=?1 AND source_id=?2 AND excluded_reason IS NOT NULL",
                    params![run_id,source_id],
                )?;
            }
            tx.execute(
                "INSERT INTO source_progress (run_id, source_id, upto, complete, failed) VALUES (?1,?2,?3,?4,?5) ON CONFLICT(run_id, source_id) DO UPDATE SET upto=excluded.upto, complete=excluded.complete, failed=excluded.failed",
                params![run_id, source_id, progress.upto as i64, progress.complete, progress.failed],
            )?;
            Ok(())
        })
    }

    /// Keeps what a source holds; a new inventory of the same source replaces the old one.
    pub(crate) fn save_inventory(
        &self,
        run_id: &str,
        source: &super::inventory::Inventoried,
    ) -> Result<(), StoreError> {
        self.tx(|tx| {
            if coverage::preparation_approved(tx,run_id)? && tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM inventory_manifest
                 WHERE run_id=?1 AND source_id=?2 AND excluded_reason IS NOT NULL)",
                params![run_id,source.source_id], |r|r.get::<_,bool>(0),
            )? {
                return Err(StoreError::Invalid("this source was excluded from the approved preparation".into()));
            }
            tx.execute(
                "INSERT INTO flow_inventory (run_id, source_id, name, flows, no_flows) VALUES (?1,?2,?3,?4,?5) ON CONFLICT(run_id, source_id) DO UPDATE SET name=excluded.name, flows=excluded.flows, no_flows=excluded.no_flows",
                params![run_id, source.source_id, source.name, json_text(&source.flows), source.no_flows],
            )?;
            Ok(())
        })
    }

    pub(crate) fn inventory(
        &self,
        run_id: &str,
    ) -> Result<Vec<super::inventory::Inventoried>, StoreError> {
        self.tx(|tx| {
            let mut query = tx.prepare(
                "SELECT source_id, name, flows, no_flows FROM flow_inventory WHERE run_id=?1 ORDER BY rowid",
            )?;
            let rows: Vec<(String, String, String, String)> = query
                .query_map([run_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<Result<_, _>>()?;
            rows.into_iter()
                .map(|(source_id, name, flows, no_flows)| {
                    let mut flows: Vec<super::inventory::Flow> = serde_json::from_str(&flows)
                        .map_err(|_| StoreError::Storage("invalid stored inventory".into()))?;
                    // Also for what was saved before the name of a document decided its kind.
                    for document in flows.iter_mut().flat_map(|flow| &mut flow.documents) {
                        document.kind =
                            super::documents::kind_for(&document.name, &document.kind).to_owned();
                    }
                    Ok(super::inventory::Inventoried {
                        source_id,
                        name,
                        flows,
                        no_flows,
                    })
                })
                .collect()
        })
    }

    /// (source id, name) of every source the run has read, in the order first read.
    pub(crate) fn sources_read(&self, run_id: &str) -> Result<Vec<(String, String)>, StoreError> {
        self.tx(|tx| {
            let mut query = tx.prepare(
                "SELECT source_id, name FROM source_reads WHERE run_id=?1 ORDER BY rowid",
            )?;
            let rows = query.query_map([run_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    /// Notes a source search. Returns the earlier number of matches when the same
    /// search was made against the same source registry before.
    pub(crate) fn note_search(
        &self,
        run_id: &str,
        query: &str,
        registry: &str,
        matches: i64,
    ) -> Result<Option<i64>, StoreError> {
        let query = query
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        self.tx(|tx| {
            let earlier: Option<i64> = tx
                .query_row("SELECT matches FROM source_searches WHERE run_id=?1 AND query=?2 AND registry=?3", params![run_id, query, registry], |r| r.get(0))
                .optional()?;
            if earlier.is_some() {
                tx.execute("UPDATE source_searches SET repeats=repeats+1 WHERE run_id=?1 AND query=?2 AND registry=?3", params![run_id, query, registry])?;
            } else {
                tx.execute("INSERT INTO source_searches (run_id, query, registry, matches) VALUES (?1,?2,?3,?4)", params![run_id, query, registry, matches])?;
            }
            Ok(earlier)
        })
    }

    /// The matches an earlier identical search had, without counting a repeat.
    pub(crate) fn earlier_search(
        &self,
        run_id: &str,
        query: &str,
        registry: &str,
    ) -> Result<Option<i64>, StoreError> {
        let query = query
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        self.tx(|tx| {
            Ok(tx
                .query_row("SELECT matches FROM source_searches WHERE run_id=?1 AND query=?2 AND registry=?3", params![run_id, query, registry], |r| r.get(0))
                .optional()?)
        })
    }

    /// Registers or updates an information need, keyed by its title. A need that is
    /// resolved or accepted as a gap stays so until it is reopened.
    pub(crate) fn put_need(&self, run_id: &str, change: &NeedChange) -> Result<Value, StoreError> {
        let key = change
            .title
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        let mut id = digest(&key);
        id.truncate(10);
        let id = format!("need-{id}");
        self.tx(|tx| {
            let old: Option<(String, String, String, String, String, i64)> = tx
                .query_row(
                    "SELECT kind, status, criticality, scopes, evidence, searches FROM information_needs WHERE run_id=?1 AND need_id=?2",
                    params![run_id, id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
                )
                .optional()?;
            let list = |text: &str| serde_json::from_str::<Vec<String>>(text).unwrap_or_default();
            let (kind, status, criticality, scopes, evidence, searches) = match &old {
                Some((kind, status, criticality, scopes, evidence, searches)) => (kind.clone(), status.clone(), criticality.clone(), list(scopes), list(evidence), *searches),
                None => ("other".into(), "identified".into(), "non_blocking".into(), Vec::new(), Vec::new(), 0),
            };
            let mut scopes = scopes;
            for scope in &change.scopes {
                if !scopes.contains(scope) {
                    scopes.push(scope.clone());
                }
            }
            let mut evidence = evidence;
            for item in &change.evidence {
                if !evidence.contains(item) {
                    evidence.push(item.clone());
                }
            }
            let status = if change.reopen { "investigating".to_owned() } else { change.status.clone().unwrap_or(status) };
            let kind = change.kind.clone().unwrap_or(kind);
            let criticality = change.criticality.clone().unwrap_or(criticality);
            let reason = change.reason.clone().unwrap_or_default();
            tx.execute(
                "INSERT INTO information_needs (run_id, need_id, title, kind, status, criticality, scopes, reason, evidence, registry, searches)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
                 ON CONFLICT (run_id, need_id) DO UPDATE SET kind=?4, status=?5, criticality=?6, scopes=?7,
                   reason=CASE WHEN ?8='' THEN reason ELSE ?8 END, evidence=?9, registry=?10, searches=?11",
                params![run_id, id, change.title.trim(), kind, status, criticality, json!(scopes).to_string(), reason, json!(evidence).to_string(), change.registry, searches + i64::from(change.searched)],
            )?;
            Ok(need_row(tx, run_id, &id)?.unwrap_or(Value::Null))
        })
    }

    pub(crate) fn needs(&self, run_id: &str) -> Result<Vec<Value>, StoreError> {
        self.tx(|tx| {
            let mut query =
                tx.prepare("SELECT need_id FROM information_needs WHERE run_id=?1 ORDER BY rowid")?;
            let ids: Vec<String> = query
                .query_map([run_id], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            ids.iter()
                .filter_map(|id| need_row(tx, run_id, id).transpose())
                .collect()
        })
    }

    /// Keeps a tool result that was taken out of the history.
    pub(crate) fn keep_result(
        &self,
        run_id: &str,
        id: &str,
        tool: &str,
        content: &str,
    ) -> Result<(), StoreError> {
        self.tx(|tx| {
            tx.execute(
                "INSERT INTO tool_results (run_id, result_id, tool, content) VALUES (?1,?2,?3,?4)",
                params![run_id, id, tool, content],
            )?;
            Ok(())
        })
    }

    pub(crate) fn kept_result(
        &self,
        run_id: &str,
        id: &str,
    ) -> Result<Option<(String, String)>, StoreError> {
        self.tx(|tx| {
            Ok(tx
                .query_row(
                    "SELECT tool, content FROM tool_results WHERE run_id=?1 AND result_id=?2",
                    params![run_id, id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?)
        })
    }

    /// The conversation of the run's latest worker, with what its start was made of.
    pub(crate) fn save_transcript(
        &self,
        run_id: &str,
        epoch: i64,
        prefix: &str,
        messages: &str,
    ) -> Result<(), StoreError> {
        self.tx(|tx| {
            let row = load(tx, run_id)?.ok_or(StoreError::NotFound)?;
            if row.worker_epoch == epoch {
                tx.execute(
                    "INSERT INTO transcripts (run_id, prefix, messages) VALUES (?1,?2,?3)
                     ON CONFLICT(run_id) DO UPDATE SET prefix=excluded.prefix, messages=excluded.messages",
                    params![run_id, prefix, messages],
                )?;
            }
            Ok(())
        })
    }

    pub(crate) fn transcript(
        &self,
        run_id: &str,
        prefix: &str,
    ) -> Result<Option<String>, StoreError> {
        self.tx(|tx| {
            Ok(tx
                .query_row(
                    "SELECT messages FROM transcripts WHERE run_id=?1 AND prefix=?2",
                    params![run_id, prefix],
                    |r| r.get(0),
                )
                .optional()?)
        })
    }

    /// What the provider counted for requests of known size, newest first.
    pub(crate) fn token_samples(
        &self,
        provider: &str,
        model: &str,
    ) -> Result<Vec<(u64, u64)>, StoreError> {
        self.tx(|tx| {
            let mut query = tx.prepare(
                "SELECT bytes, tokens FROM token_samples WHERE provider=?1 AND model=?2 ORDER BY rowid DESC LIMIT 20",
            )?;
            let rows = query.query_map(params![provider, model], |r| {
                Ok((r.get::<_, i64>(0)?.max(0) as u64, r.get::<_, i64>(1)?.max(0) as u64))
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    pub(crate) fn add_token_sample(
        &self,
        provider: &str,
        model: &str,
        bytes: u64,
        tokens: u64,
    ) -> Result<(), StoreError> {
        self.tx(|tx| {
            tx.execute(
                "INSERT INTO token_samples (provider, model, bytes, tokens) VALUES (?1,?2,?3,?4)",
                params![provider, model, bytes as i64, tokens as i64],
            )?;
            Ok(())
        })
    }

    /// Keeps this request's fingerprints and returns those of the one before.
    /// A worker that no longer owns the run changes nothing.
    pub(crate) fn swap_prompt_fingerprint(
        &self,
        run_id: &str,
        epoch: i64,
        data: &Value,
    ) -> Result<Option<Value>, StoreError> {
        self.tx(|tx| {
            let row = load(tx, run_id)?.ok_or(StoreError::NotFound)?;
            if row.worker_epoch != epoch {
                return Err(StoreError::Invalid(
                    "this worker no longer owns the run".into(),
                ));
            }
            let previous: Option<String> = tx
                .query_row(
                    "SELECT data FROM prompt_fingerprints WHERE run_id=?1",
                    [run_id],
                    |r| r.get(0),
                )
                .optional()?;
            tx.execute(
                "INSERT INTO prompt_fingerprints (run_id, data) VALUES (?1,?2)
                 ON CONFLICT(run_id) DO UPDATE SET data=excluded.data",
                params![run_id, data.to_string()],
            )?;
            Ok(from_json(previous))
        })
    }

    /// The epoch of a run that a command just handed to a new worker
    /// (`running` after approve, `reconciling` after resume).
    pub(crate) fn current_epoch(&self, run_id: &str) -> Result<i64, StoreError> {
        self.tx(|tx| Ok(load(tx, run_id)?.ok_or(StoreError::NotFound)?.worker_epoch))
    }

    fn owned<T>(
        &self,
        run_id: &str,
        epoch: i64,
        allowed: &[RunState],
        f: impl FnOnce(&Transaction, &mut Row) -> Result<(T, Vec<NewEvent>), StoreError>,
    ) -> Result<(T, RunView), StoreError> {
        let allowed = allowed.to_vec();
        self.mutate(run_id, move |tx, row| {
            if row.worker_epoch != epoch {
                return Err(StoreError::Invalid(
                    "this worker no longer owns the run".into(),
                ));
            }
            if !allowed.contains(&row.state) {
                return Err(StoreError::Invalid(format!(
                    "not allowed while the run is {}",
                    row.state.as_str()
                )));
            }
            f(tx, row)
        })
    }

    pub(crate) fn report_step(
        &self,
        run_id: &str,
        epoch: i64,
        step: &str,
    ) -> Result<RunView, StoreError> {
        let step = clip(step.trim(), 200);
        self.owned(
            run_id,
            epoch,
            &[RunState::Running, RunState::Reconciling],
            |_, row| {
                row.step = Some(step.clone());
                Ok((
                    (),
                    vec![ev(
                        "step.changed",
                        Level::Info,
                        step.clone(),
                        json!({"step": step}),
                    )],
                ))
            },
        )
        .map(|(_, view)| view)
    }

    /// Progress, model waits and tool calls: they appear in the event log but do not change
    /// what a client's decision rests on, so they leave the revision alone (a command sent
    /// from a view a few seconds old must not conflict with every tool call).
    /// How often a work item was refused for a handover its model lacks.
    pub(crate) fn handover_refusals(&self, run_id: &str, item: &str) -> i64 {
        self.tx(|tx| {
            Ok(tx.query_row(
                "SELECT COUNT(*) FROM events WHERE run_id=?1 AND kind='handovers.refused'
                 AND json_extract(data, '$.item')=?2",
                [run_id, item],
                |row| row.get::<_, i64>(0),
            )?)
        })
        .unwrap_or_default()
    }

    /// What the build has changed in the register, oldest first.
    pub(crate) fn register_adjustments(&self, run_id: &str) -> Vec<Value> {
        self.tx(|tx| adjustments_of(tx, run_id)).unwrap_or_default()
    }

    /// How often a work item's names were refused, and whether the rules were released for it.
    pub(crate) fn name_refusals(&self, run_id: &str, item: &str) -> (i64, bool) {
        self.tx(|tx| {
            Ok(tx.query_row(
                "SELECT COALESCE(SUM(kind='names.refused'),0), COALESCE(SUM(kind='names.released'),0)
                 FROM events WHERE run_id=?1 AND kind IN ('names.refused','names.released')
                 AND json_extract(data, '$.item')=?2",
                [run_id, item],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)? > 0)),
            )?)
        })
        .unwrap_or_default()
    }

    pub(crate) fn activity(
        &self,
        run_id: &str,
        epoch: i64,
        kind: &str,
        message: &str,
        data: Value,
    ) -> Result<(), StoreError> {
        let kind: &'static str = match kind {
            "progress" => "progress",
            "provider.waiting" => "provider.waiting",
            "provider.activity" => "provider.activity",
            "provider.finished" => "provider.finished",
            "structured.finished" => "structured.finished",
            "tool.started" => "tool.started",
            "tool.completed" => "tool.completed",
            "context.warning" => "context.warning",
            "need.changed" => "need.changed",
            "item.changed" => "item.changed",
            "search.reused" => "search.reused",
            "evidence.auto" => "evidence.auto",
            "readiness.checked" => "readiness.checked",
            "tools.redirect" => "tools.redirect",
            "tools.recovery" => "tools.recovery",
            "inventory.saved" => "inventory.saved",
            "reasoning.changed" => "reasoning.changed",
            "documents.registering" => "documents.registering",
            "documents.registered" => "documents.registered",
            "documents.failed" => "documents.failed",
            "documents.linked" => "documents.linked",
            "step.progress" => "step.progress",
            "comment.unmet" => "comment.unmet",
            "translation.kept" => "translation.kept",
            "names.refused" => "names.refused",
            "names.accepted" => "names.accepted",
            "names.released" => "names.released",
            "handovers.refused" => "handovers.refused",
            "handovers.released" => "handovers.released",
            "register.adjusted" => "register.adjusted",
            _ => return Err(StoreError::Invalid("unknown activity kind".into())),
        };
        let message = clip(message, MAX_EVENT_MESSAGE);
        self.tx(|tx| {
            let mut row = load(tx, run_id)?.ok_or(StoreError::NotFound)?;
            let running = matches!(row.state, RunState::Running | RunState::Reconciling);
            let final_tool = kind == "tool.completed" && matches!(row.state, RunState::WaitingForDecision | RunState::Completed | RunState::Blocked);
            if row.worker_epoch != epoch || !(running || final_tool) {
                return Err(StoreError::Invalid("this worker no longer owns the run".into()));
            }
            let level = if kind == "provider.finished" && matches!(data["outcome"].as_str(), Some("providerError" | "timedOut")) {
                Level::Error
            } else {
                Level::Info
            };
            row.event_seq += 1;
            tx.execute(
                "INSERT INTO events (run_id, seq, at, kind, level, message, data) VALUES (?1,?2,?3,?4,?5,?6,?7)",
                params![row.run_id, row.event_seq, now_ms(), kind, level.as_str(), message, bounded(data).to_string()],
            )?;
            tx.execute("UPDATE runs SET event_seq = ?2 WHERE run_id = ?1", params![row.run_id, row.event_seq])?;
            // JAIne's own progress is also what the run shows as its current step.
            if matches!(kind, "step.progress" | "documents.registering") {
                tx.execute("UPDATE runs SET step = ?2 WHERE run_id = ?1", params![row.run_id, message])?;
            }
            Ok(())
        })
    }

    pub(crate) fn report_progress(
        &self,
        run_id: &str,
        epoch: i64,
        message: &str,
    ) -> Result<(), StoreError> {
        self.activity(run_id, epoch, "progress", message, json!({}))
    }

    /// Stands in for a pilot review, whose own conditions other tests cover.
    #[cfg(test)]
    pub(crate) fn call_it_a_pilot_review(&self, decision_id: &str) {
        self.tx(|tx| Ok(tx.execute("UPDATE decisions SET request=json_set(request,'$.purpose','pilot_review') WHERE decision_id=?1", [decision_id])?)).unwrap();
    }

    #[cfg(test)]
    pub(crate) fn call_it_a_build_write(&self, decision_id: &str) {
        self.tx(|tx| Ok(tx.execute("UPDATE decisions SET request=json_set(request,'$.purpose','build_write') WHERE decision_id=?1", [decision_id])?)).unwrap();
    }

    #[cfg(test)]
    pub(crate) fn request_decision(
        &self,
        run_id: &str,
        epoch: i64,
        request: &DecisionRequest,
    ) -> Result<PendingDecision, StoreError> {
        self.request_decision_with_identity(run_id, epoch, request, None, None)
    }

    pub(crate) fn request_decision_with_identity(
        &self,
        run_id: &str,
        epoch: i64,
        request: &DecisionRequest,
        identity: Option<&super::RepositoryIdentity>,
        purpose: Option<&str>,
    ) -> Result<PendingDecision, StoreError> {
        self.request_decision_traced(run_id, epoch, request, identity, purpose, None, None)
    }

    #[allow(clippy::too_many_arguments)] // the separate parts of one decision
    pub(crate) fn request_decision_traced(
        &self,
        run_id: &str,
        epoch: i64,
        request: &DecisionRequest,
        identity: Option<&super::RepositoryIdentity>,
        purpose: Option<&str>,
        trace: Option<inference::ToolTrace>,
        kind_change: Option<&super::KindChange>,
    ) -> Result<PendingDecision, StoreError> {
        if request.title.trim().is_empty() || request.summary.trim().is_empty() {
            return Err(StoreError::Invalid(
                "a decision needs a title and a summary".into(),
            ));
        }
        // What the user reads presents the answers the buttons have, and no others.
        let mut request = request.clone();
        let yes_no = request.options.len() < 2;
        let clean = |text: &str| decision_text::without_other_answers(text, yes_no);
        if yes_no
            && purpose.is_none()
            && [&request.title, &request.summary]
                .iter()
                .any(|text| decision_text::names_an_answer(text, true))
        {
            return Err(StoreError::Invalid(
                "the text names ways to go on that no button has: put each in options (a button each) and write them nowhere else".into(),
            ));
        }
        request.title = clean(&request.title);
        request.summary = clean(&request.summary);
        for option in &mut request.options {
            option.consequence = clean(&option.consequence);
        }
        if request.title.is_empty() {
            request.title = "Beslut".into();
        }
        let request = &request;
        if !request.classes.is_empty() && request.repository_id.is_none() {
            return Err(StoreError::Invalid(
                "a decision that asks to write must name its target repository".into(),
            ));
        }
        if request.classes.contains(&ToolClass::Read) {
            return Err(StoreError::Invalid("reads need no mandate".into()));
        }
        if request.new_repository.is_some()
            && (request.repository_id.is_some()
                || !request.classes.is_empty()
                || purpose.is_some_and(|p| p != "preparation_review"))
        {
            return Err(StoreError::Invalid(
                "a decision that creates a repository asks for nothing else".into(),
            ));
        }
        if identity
            .is_some_and(|identity| request.repository_id.as_deref() != Some(identity.id.as_str()))
        {
            return Err(StoreError::Invalid(
                "repository identity does not match the decision".into(),
            ));
        }
        let (decision, _) = self.owned(run_id, epoch, &[RunState::Running], |tx, row| {
            if row.instruction_version == "ims-plan-v3" {
                validate_plan_decision(tx, row, request, purpose)?;
                approval::check_transition(tx,row,request,purpose)?;
                validate_forked_pilot(tx, row, purpose)?;
            }
            check_target(tx, row, request.repository_id.as_deref(), identity.map(|i| i.name.as_str()), request.new_repository.as_ref(), purpose)?;
            if let Some(repo) = &request.repository_id
                && let Some(other) = reserved_by(tx, repo)?
                    && other != row.run_id {
                        return Err(StoreError::Reserved(other));
                    }
            if request.new_repository.is_some() {
                let pilot: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM pilot_scope WHERE run_id=?1 AND model_id IS NOT NULL)", [&row.run_id], |r| r.get(0))?;
                if pilot || unresolved_count(tx, &row.run_id)? > 0 {
                    return Err(StoreError::Invalid("this run already works in a repository; start a new run for another target".into()));
                }
            }
            let decided = decided_languages(tx, &row.run_id)?;
            if !decided.is_empty() && !request.languages.is_empty() && !super::languages::same(&decided, &request.languages) {
                return Err(StoreError::Invalid(format!("the languages of this run are decided and cannot change: {}", decided.join(", "))));
            }
            // Only a decision that names another target, or asks for a new one, changes the
            // repository; one that names none stays in the run's own.
            let previous_repository_id = row.repository_id.clone().filter(|old| {
                request.new_repository.is_some() || request.repository_id.as_ref().is_some_and(|new| new != old)
            });
            let previous_repository_name = if previous_repository_id.is_some() {
                row.mandate.as_ref().and_then(|mandate| {
                    tx.query_row("SELECT request FROM decisions WHERE decision_id=?1", [&mandate.decision_id], |r| r.get::<_, String>(0))
                        .ok().and_then(|value| serde_json::from_str::<PendingDecision>(&value).ok())
                        .and_then(|decision| decision.repository_name)
                })
            } else { None };
            // Some models write the two characters \n instead of a line break.
            let mut summary = clip(request.summary.replace("\\n", "\n").trim(), 3000);
            // The question and what yes and no do are JAIne's for the plan's own decisions:
            // the agent writes the sections under them.
            let standard = match purpose {
                Some(p) if row.instruction_version == "ims-plan-v3" && request.options.is_empty() => {
                    let pilot = if matches!(p, "pilot_write" | "pilot_review") || (p == "preparation_review" && grants_pilot(row, request)) { pilot_title(tx, row).ok() } else { None };
                    decision_text::standard(p, pilot.as_deref(), request.new_repository.as_ref().map(|new| new.name.as_str()))
                }
                _ => None,
            };
            if standard.is_some() {
                summary = decision_text::sections(&summary);
            }
            if purpose==Some("preparation_review") && let Some(c)=coverage::report(tx,run_id)? {
                summary=format!("{}\n\n{}",c.details(),summary);
            }
            if let Some(standard) = &standard {
                summary = if summary.trim().is_empty() { standard.lead.clone() } else { format!("{}\n\n{}", standard.lead, summary.trim()) };
            }
            if let Some(p) = purpose.filter(|p| matches!(*p, "pilot_review" | "delivery_review"))
                && let Some(comment) = unmet_comment(tx, &row.run_id, p)?
                && let Some(line) = comment.line()
            {
                summary = format!("{line}\n\n{summary}");
            }
            if purpose == Some("delivery_review") {
                let notes: Vec<String> = adjustments_of(tx, &row.run_id)?
                    .iter()
                    .filter_map(|change| change["note"].as_str().map(|note| format!("- {note}")))
                    .collect();
                if !notes.is_empty() {
                    summary.push_str(&format!("\n\n**Ändrat i registret under bygget**\n{}", clip(&notes.join("\n"), 2000)));
                }
            }
            if matches!(purpose, Some("pilot_review" | "delivery_review")) {
                let accepted = accepted_names(tx, &row.run_id)?;
                if !accepted.is_empty() {
                    summary.push_str(&format!("\n\nSläpptes igenom trots namnreglerna (namn, kontrollera): {}", clip(&accepted.join(", "), 900)));
                }
                let unchanged = unchanged_titles(tx, row)?;
                summary=with_unchanged_titles(&summary,&unchanged);
            }
            if kind_change.is_none() && purpose.is_none() && request.classes.is_empty() && request.new_repository.is_none()
                && let Some(refusal) = work::unsent_kind_change(tx, &row.run_id, request)?
            {
                return Err(StoreError::Invalid(refusal));
            }
            if let Some(change) = kind_change {
                if purpose.is_some() || !request.classes.is_empty() || request.repository_id.is_some() || request.new_repository.is_some() {
                    return Err(StoreError::Invalid("a kind change is a decision of its own: no purpose, repositoryId, classes or newRepository".into()));
                }
                let (name, from) = work::overview_to_change(tx, &row.run_id, change)?;
                summary.push_str(&format!("\n\n**Ändras när du godkänner**\n- {name}: {from} blir {}", work::form_name(&change.kind)));
                if !change.processes.is_empty() {
                    let names: Vec<&str> = change.processes.iter().map(|p| p.name.as_str()).collect();
                    summary.push_str(&format!(" med detaljflödena {}", clip(&names.join(", "), 900)));
                }
            }
            let decision = PendingDecision {
                kind_change: kind_change.cloned(),
                decision_id: Uuid::new_v4().to_string(),
                purpose: purpose.map(str::to_owned),
                languages: if decided.is_empty() { request.languages.clone() } else { decided },
                pilot_title: if purpose == Some("pilot_write") || (purpose == Some("preparation_review") && row.instruction_version == "ims-plan-v3" && grants_pilot(row, request)) { Some(pilot_title(tx, row)?) } else { None },
                grants_build: (purpose == Some("pilot_review") && row.instruction_version == "ims-plan-v3" && row.repository_id.is_some()).then_some(true),
                title: standard.as_ref().map_or_else(|| clip(request.title.trim(), 200), |standard| standard.title.to_owned()),
                summary,
                options: request.options.iter().take(4).map(|option| super::DecisionOption { label: clip(option.label.trim(), 120), consequence: clip(option.consequence.trim(), 300) }).collect(),
                evidence: request.evidence.iter().take(50).map(|e| clip(e, 200)).collect(),
                evidence_revision: row.revision + 1,
                repository_id: request.repository_id.clone(),
                repository_name: identity.map(|i| i.name.clone()),
                primary_locale: identity.and_then(|i| i.primary_locale.clone()),
                secondary_locale: identity.and_then(|i| i.secondary_locale.clone()),
                model_count: identity.and_then(|i| i.model_count),
                // A model search cannot prove that the repository has no documents.
                is_empty: identity.and_then(|i| (!i.is_empty).then_some(false)),
                models_empty: identity.map(|i| i.is_empty),
                previous_repository_id,
                previous_repository_name,
                classes: dedup_classes(&request.classes),
                area: request.area.as_deref().map(|a| clip(a, 200)),
                new_repository: request.new_repository.clone(),
                requested_at: now_ms(),
            };
            // The user asked for changes: the same question again cannot be the answer.
            if let Some((previous, note)) = changes_requested_last(tx, &row.run_id)?
                && previous.same_question(&decision)
            {
                return Err(StoreError::Invalid(format!(
                    "the user asked for changes to this decision, and this asks the same again unchanged. The user's answer: {}. Do what it says instead of asking the same question.",
                    clip(note.trim(), 600)
                )));
            }
            tx.execute(
                "INSERT INTO decisions (decision_id, run_id, request, evidence_revision, status, requested_at)
                 VALUES (?1,?2,?3,?4,'pending',?5)",
                params![
                    decision.decision_id,
                    row.run_id,
                    json_text(&decision),
                    decision.evidence_revision,
                    decision.requested_at
                ],
            )?;
            row.pending_decision = Some(decision.clone());
            row.state = RunState::WaitingForDecision;
            if decision.purpose.as_deref() == Some("delivery_review") {
                row.step = Some("Leveransen väntar på ditt godkännande".to_owned());
            }
            let mut data = json!({"decisionId": decision.decision_id, "repositoryId": decision.repository_id, "classes": decision.classes});
            if let Some(trace) = trace { trace.attach(&mut data); }
            Ok((
                decision.clone(),
                vec![ev(
                    "decision.requested",
                    Level::Info,
                    decision.title.clone(),
                    data,
                )],
            ))
        })?;
        Ok(decision)
    }

    pub(crate) fn save_artifact(
        &self,
        run_id: &str,
        epoch: i64,
        name: &str,
        kind: &str,
        content: &str,
        source_refs: &Value,
    ) -> Result<ArtifactRef, StoreError> {
        if name.starts_with("ims-v1/")
            || name.trim().is_empty()
            || name.len() > 200
            || kind.trim().is_empty()
            || kind.len() > 64
        {
            return Err(StoreError::Invalid("invalid artifact name or kind".into()));
        }
        if content.len() > MAX_ARTIFACT_BYTES {
            return Err(StoreError::Invalid("artifact is too large".into()));
        }
        let (artifact, _) = self.owned(
            run_id,
            epoch,
            &[RunState::Running, RunState::Reconciling],
            |tx, row| {
                let version: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(version), 0) + 1 FROM artifacts WHERE run_id = ?1 AND name = ?2",
                    params![row.run_id, name],
                    |r| r.get(0),
                )?;
                let artifact = ArtifactRef {
                    artifact_id: Uuid::new_v4().to_string(),
                    name: name.to_owned(),
                    kind: kind.to_owned(),
                    version,
                    at: now_ms(),
                };
                tx.execute(
                    "INSERT INTO artifacts (artifact_id, run_id, name, kind, version, content, source_refs, at)
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
                    params![
                        artifact.artifact_id,
                        row.run_id,
                        name,
                        kind,
                        version,
                        content,
                        json_text(source_refs),
                        artifact.at
                    ],
                )?;
                Ok((
                    artifact.clone(),
                    vec![ev(
                        "artifact.saved",
                        Level::Info,
                        format!("{name} (version {version}) sparades"),
                        json!({"artifactId": artifact.artifact_id, "name": name, "version": version}),
                    )],
                ))
            },
        )?;
        Ok(artifact)
    }

    pub(crate) fn record_model(
        &self,
        run_id: &str,
        epoch: i64,
        model_id: &str,
        title: &str,
        verified: bool,
    ) -> Result<(), StoreError> {
        self.owned(
            run_id,
            epoch,
            &[RunState::Running, RunState::Reconciling],
            |tx, row| {
                tx.execute(
                    "INSERT INTO models (run_id, model_id, title, verified) VALUES (?1,?2,?3,?4)
                 ON CONFLICT(run_id, model_id) DO UPDATE SET title = ?3, verified = ?4",
                    params![row.run_id, model_id, clip(title, 200), verified],
                )?;
                Ok((
                    (),
                    vec![ev(
                        "model.recorded",
                        Level::Info,
                        clip(title, 200),
                        json!({"modelId": model_id, "verified": verified}),
                    )],
                ))
            },
        )
        .map(|_| ())
    }

    /// What a decision of this purpose requires, and whether each requirement is met now.
    /// `decision_evidence` and the check when a decision is requested use this one rule.
    pub(crate) fn readiness(
        &self,
        run_id: &str,
        purpose: &str,
    ) -> Result<Vec<Requirement>, StoreError> {
        self.tx(|tx| {
            let row = load(tx, run_id)?.ok_or(StoreError::NotFound)?;
            let items = plan_items(tx, &row)?;
            Ok(required_items(purpose)
                .unwrap_or_default()
                .iter()
                .map(|id| match items.iter().find(|item| item.id == *id) {
                    Some(PlanItem {
                        status,
                        artifact_id: Some(artifact),
                        ..
                    }) if status == "done" => Requirement {
                        id: (*id).into(),
                        status: "satisfied",
                        artifact: Some(artifact.clone()),
                    },
                    Some(item) if item.status == "stale" => Requirement {
                        id: (*id).into(),
                        status: "stale",
                        artifact: None,
                    },
                    _ => Requirement {
                        id: (*id).into(),
                        status: "missing",
                        artifact: None,
                    },
                })
                .collect())
        })
    }

    /// The current evidence a decision of this purpose rests on. Everything that is missing is
    /// said at once.
    pub(crate) fn decision_evidence(
        &self,
        run_id: &str,
        purpose: &str,
    ) -> Result<Vec<String>, StoreError> {
        let requirements = self.readiness(run_id, purpose)?;
        let missing: Vec<String> = requirements
            .iter()
            .filter_map(|r| match r.status {
                "stale" => Some(format!("{} (its artifact has a newer version)", r.id)),
                "missing" => Some(format!("{} (not recorded)", r.id)),
                _ => None,
            })
            .collect();
        if missing.is_empty() {
            return Ok(requirements
                .into_iter()
                .filter_map(|r| r.artifact)
                .collect());
        }
        // The build and review evidence of a work list are JAIne's: asking the agent to save them
        // sent it the wrong way.
        let worklist = self.work_items(run_id).is_ok_and(|items| !items.is_empty());
        let (own, agent): (Vec<&Requirement>, Vec<&Requirement>) = requirements
            .iter()
            .filter(|r| r.status != "satisfied")
            .partition(|r| worklist && matches!(r.id.as_str(), "build" | "review"));
        let describe = |r: &Requirement| {
            if r.status == "stale" {
                format!("{} (its artifact has a newer version)", r.id)
            } else {
                format!("{} (not recorded)", r.id)
            }
        };
        let mut parts = Vec::new();
        if !agent.is_empty() {
            parts.push(format!(
                "current evidence is required for {}: save an artifact for each and record it with ims_record_plan_item",
                agent.iter().map(|r| describe(r)).collect::<Vec<_>>().join(", ")
            ));
        }
        if !own.is_empty() {
            parts.push(format!(
                "JAIne writes the {} evidence itself from the work list and the stored reviews once every work item is done and no model has review errors; do not save it yourself. Finish the work list and fix the review errors (a model with errors that stay: save review yourself and explain each)",
                own.iter().map(|r| r.id.as_str()).collect::<Vec<_>>().join(" and ")
            ));
        }
        Err(StoreError::Invalid(parts.join(". ")))
    }

    /// Records evidence JAIne has verified itself, under the plan item it belongs to. The same
    /// content again changes nothing. Returns whether anything was registered.
    pub(crate) fn register_verified_evidence(
        &self,
        run_id: &str,
        epoch: i64,
        item_id: &str,
        name: &str,
        content: &str,
    ) -> Result<bool, StoreError> {
        let view = self.view(run_id)?.ok_or(StoreError::NotFound)?;
        if let Some(item) = view
            .plan_items
            .iter()
            .find(|i| i.id == item_id && i.status == "done")
            && let Some((meta, current)) = self.artifact_by_name(run_id, name)?
            && current == content
            && item.artifact_id.as_deref() == Some(meta.artifact_id.as_str())
        {
            return Ok(false);
        }
        let saved = self.save_artifact(run_id, epoch, name, "evidence", content, &json!([]))?;
        self.record_plan_evidence(run_id, epoch, item_id, &saved.artifact_id)?;
        Ok(true)
    }

    /// The user's comment on a review, when it is the last answer given to that review.
    pub(crate) fn unmet_comment(
        &self,
        run_id: &str,
        purpose: &str,
    ) -> Result<Option<UserComment>, StoreError> {
        self.tx(|tx| unmet_comment(tx, run_id, purpose))
    }

    /// The pilot model and what its last review showed.
    pub(crate) fn pilot_review_state(
        &self,
        run_id: &str,
    ) -> Result<Option<PilotReview>, StoreError> {
        self.tx(|tx| {
            let row = load(tx, run_id)?.ok_or(StoreError::NotFound)?;
            let model: Option<String> = tx.query_row("SELECT model_id FROM pilot_scope WHERE run_id=?1", [run_id], |r| r.get(0)).optional()?.flatten();
            let Some(model) = model else { return Ok(None) };
            let stored: Option<(String, String)> = tx.query_row("SELECT unchanged, symbol_ids FROM translation_reviews WHERE run_id=?1 AND model_id=?2", params![run_id, model], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
            let (unchanged, symbols) = stored.map(|(u, s)| (serde_json::from_str(&u).unwrap_or_default(), serde_json::from_str(&s).unwrap_or_default())).unwrap_or_default();
            let current = current_model_review(tx, &row.run_id, &model)?;
            Ok(Some(PilotReview { model, unchanged, current, symbols }))
        })
    }

    /// Whether this run's own journal says it created the model.
    pub(crate) fn created_model(&self, run_id: &str, model_id: &str) -> Result<bool, StoreError> {
        self.tx(|tx| created_by_run(tx, run_id, model_id))
    }

    /// Binds the run to the repository its mandate names and reserves it.
    pub(crate) fn bind_repository(
        &self,
        run_id: &str,
        epoch: i64,
        repository_id: &str,
    ) -> Result<(), StoreError> {
        self.owned(
            run_id,
            epoch,
            &[RunState::Running, RunState::Reconciling],
            |tx, row| {
                if row.repository_id.is_none() && required_new_name(tx, row)?.is_some() {
                    return Err(StoreError::Invalid(
                        "This run requires creation of a new repository".into(),
                    ));
                }
                if row
                    .repository_id
                    .as_deref()
                    .is_some_and(|bound| bound != repository_id)
                {
                    return Err(StoreError::Invalid(
                        "the run is already bound to another repository".into(),
                    ));
                }
                reserve(tx, row, repository_id)?;
                row.repository_id = Some(repository_id.to_owned());
                Ok((
                    (),
                    vec![ev(
                        "repository.bound",
                        Level::Info,
                        "Repot valt",
                        json!({"repositoryId": repository_id}),
                    )],
                ))
            },
        )
        .map(|_| ())
    }

    pub(crate) fn save_checkpoint(
        &self,
        run_id: &str,
        epoch: i64,
        label: &str,
        read_back: bool,
    ) -> Result<CheckpointRef, StoreError> {
        self.save_checkpoint_traced(run_id, epoch, label, read_back, None)
    }

    pub(crate) fn save_checkpoint_traced(
        &self,
        run_id: &str,
        epoch: i64,
        label: &str,
        read_back: bool,
        trace: Option<inference::ToolTrace>,
    ) -> Result<CheckpointRef, StoreError> {
        let (checkpoint, _) = self.owned(
            run_id,
            epoch,
            &[RunState::Running, RunState::Reconciling],
            |tx, row| {
                let unresolved = unresolved_count(tx, &row.run_id)?;
                let last_op: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(seq),0) FROM operations WHERE run_id = ?1",
                    [&row.run_id],
                    |r| r.get(0),
                )?;
                let artifacts: Vec<Value> = tx
                    .prepare(
                        "SELECT artifact_id, name, version FROM artifacts a WHERE run_id = ?1
                         AND version = (SELECT MAX(version) FROM artifacts WHERE run_id = a.run_id AND name = a.name)
                         ORDER BY name",
                    )?
                    .query_map([&row.run_id], |r| {
                        Ok(json!({"artifactId": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?, "version": r.get::<_, i64>(2)?}))
                    })?
                    .collect::<Result<_, _>>()?;
                let models: Vec<Value> = tx
                    .prepare("SELECT model_id, title, verified FROM models WHERE run_id = ?1 ORDER BY title")?
                    .query_map([&row.run_id], |r| {
                        Ok(json!({"modelId": r.get::<_, String>(0)?, "title": r.get::<_, String>(1)?, "verified": r.get::<_, bool>(2)?}))
                    })?
                    .collect::<Result<_, _>>()?;
                let decisions: Vec<Value> = tx
                    .prepare("SELECT decision_id, status FROM decisions WHERE run_id = ?1 AND status NOT IN ('pending','superseded') ORDER BY requested_at")?
                    .query_map([&row.run_id], |r| {
                        Ok(json!({"decisionId": r.get::<_, String>(0)?, "status": r.get::<_, String>(1)?}))
                    })?
                    .collect::<Result<_, _>>()?;
                let pilot: Option<Value> = tx.query_row(
                    "SELECT title, create_op, model_id FROM pilot_scope WHERE run_id=?1", [&row.run_id],
                    |r| Ok(json!({"title":r.get::<_, String>(0)?, "createOp":r.get::<_, Option<String>>(1)?, "modelId":r.get::<_, Option<String>>(2)?}))
                ).optional()?;
                let last_message: i64 = tx.query_row("SELECT COALESCE(MAX(seq),0) FROM run_messages WHERE run_id=?1", [&row.run_id], |r| r.get(0))?;
                let checkpoint = CheckpointRef {
                    checkpoint_id: Uuid::new_v4().to_string(),
                    label: clip(label.trim(), 200),
                    event_seq: row.event_seq + 1,
                    at: now_ms(),
                    verified: read_back && unresolved == 0,
                };
                let snapshot = json!({
                    "artifacts": artifacts, "models": models, "decisions": decisions,
                    "repositoryId": row.repository_id, "mandate": row.mandate,
                    "planItems": plan_items(tx, row)?, "pilotScope": pilot, "lastMessageSeq": last_message,
                });
                tx.execute(
                    "INSERT INTO checkpoints (checkpoint_id, run_id, label, event_seq, last_op_seq, manifest_id,
                       instruction_version, snapshot, verified, at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                    params![
                        checkpoint.checkpoint_id,
                        row.run_id,
                        checkpoint.label,
                        checkpoint.event_seq,
                        last_op,
                        row.source_manifest_id,
                        row.instruction_version,
                        snapshot.to_string(),
                        checkpoint.verified,
                        checkpoint.at
                    ],
                )?;
                row.last_checkpoint = Some(checkpoint.clone());
                let mut data = json!({"checkpointId": checkpoint.checkpoint_id, "verified": checkpoint.verified});
                if let Some(trace) = trace { trace.attach(&mut data); }
                Ok((
                    checkpoint.clone(),
                    vec![ev(
                        "checkpoint.saved",
                        Level::Info,
                        checkpoint.label.clone(),
                        data,
                    )],
                ))
            },
        )?;
        Ok(checkpoint)
    }

    /// True once the pilot and the delivery are approved on the current evidence and nothing
    /// was written since: the run may only finish.
    pub(crate) fn delivery_approved_current(&self, run_id: &str) -> bool {
        self.tx(|tx| {
            let row = load(tx, run_id)?.ok_or(StoreError::NotFound)?;
            Ok(row.instruction_version == "ims-plan-v3"
                && approved_evidence(tx, &row, "pilot_review", "pilot_build")?
                && approved_evidence(tx, &row, "delivery_review", "delivery")?
                && delivery_approval_current(tx, &row)?)
        })
        .unwrap_or(false)
    }

    pub(crate) fn complete(
        &self,
        run_id: &str,
        epoch: i64,
        summary: &str,
    ) -> Result<RunView, StoreError> {
        let summary = clip(summary, MAX_EVENT_MESSAGE);
        self.owned(run_id, epoch, &[RunState::Running], |tx, row| {
            if matches!(row.instruction_version.as_str(), "ims-plan-v2" | "ims-plan-v3") {
                let outstanding: Vec<String> = plan_items(tx, row)?.into_iter()
                    .filter(|item| item.status != "done")
                    .map(|item| item.id).collect();
                if !outstanding.is_empty() {
                    let mut reason = format!("IMS plan items need current evidence: {}", outstanding.join(", "));
                    if row.instruction_version == "ims-plan-v3" {
                        let missing = missing_delivery_checks(tx, row)?;
                        if !missing.is_empty() {
                            reason.push_str(&format!(". Still missing: {}", missing.join("; ")));
                        }
                    }
                    return Err(StoreError::Invalid(reason));
                }
                if row.instruction_version == "ims-plan-v3" {
                    let stale: Vec<&str> = [("delivery_review", "delivery", "delivery")].into_iter()
                        .filter_map(|(purpose, item, name)| (!approved_evidence(tx, row, purpose, item).unwrap_or(false)).then_some(name)).collect();
                    if !stale.is_empty() {
                        return Err(StoreError::Invalid(format!(
                            "the approval of the {} does not cover the current evidence: an artifact it rests on was saved again after the approval. Do not save or register anything else. Ask for that decision again with ims_request_decision, listing the current artifacts, and finish when it is approved.",
                            stale.join(" and the ")
                        )));
                    }
                }
                if row.instruction_version == "ims-plan-v3" {
                    validate_pilot_decisions(tx, row)?;
                    validate_delivery_coverage(tx, row)?;
                    let current_approval = delivery_approval_current(tx, row)?;
                    if !current_approval { return Err(StoreError::Invalid("the current delivery needs approval after the last write".into())); }
                    let models: Vec<(String, bool)> = tx.prepare("SELECT model_id, verified FROM models WHERE run_id=?1")?
                        .query_map([&row.run_id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
                    if models.is_empty() { return Err(StoreError::Invalid("no models have been registered".into())); }
                    for (model, verified) in models {
                        if !verified || !current_model_review(tx, &row.run_id, &model)? {
                            return Err(StoreError::Invalid(format!("model {model} needs a current readback and review")));
                        }
                    }
                }
            }
            if unresolved_count(tx, &row.run_id)? > 0 {
                return Err(StoreError::Invalid(
                    "the run cannot complete while a write has an unknown outcome".into(),
                ));
            }
            let summary=match coverage::report(tx,run_id)? {
                Some(c)=>clip(&format!("{}\n\n{}",c.summary,summary),MAX_EVENT_MESSAGE),
                None=>summary.clone(),
            };
            row.state = RunState::Completed;
            row.step = Some("Leveransen är klar".to_owned());
            row.pending_decision = None;
            release(tx, &row.run_id)?;
            Ok(((), vec![ev("run.completed", Level::Success, summary.clone(), json!({}))]))
        })
        .map(|(_, view)| view)
    }

    pub(crate) fn record_plan_evidence(
        &self,
        run_id: &str,
        epoch: i64,
        item_id: &str,
        artifact_id: &str,
    ) -> Result<RunView, StoreError> {
        if !PLAN_ITEMS.iter().any(|(id, _)| *id == item_id) {
            return Err(StoreError::Invalid("unknown IMS plan item".into()));
        }
        self.owned(run_id, epoch, &[RunState::Running], |tx, row| {
            if !matches!(row.instruction_version.as_str(), "ims-plan-v2" | "ims-plan-v3") {
                return Err(StoreError::Invalid("plan tracking is not available for this instruction version".into()));
            }
            let artifact: Option<(String, i64, String)> = tx.query_row(
                "SELECT name, version, content FROM artifacts WHERE run_id = ?1 AND artifact_id = ?2",
                params![row.run_id, artifact_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            ).optional()?;
            let Some((name, version, content)) = artifact else { return Err(StoreError::Invalid("unknown artifact".into())); };
            let latest: i64 = tx.query_row("SELECT MAX(version) FROM artifacts WHERE run_id = ?1 AND name = ?2", params![row.run_id, name], |r| r.get(0))?;
            if content.trim().is_empty() || super::budget::repeats_placeholder(&Value::String(content)) || version != latest {
                return Err(StoreError::Invalid("evidence must be nonempty and the current artifact version".into()));
            }
            let used: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM plan_evidence WHERE run_id = ?1 AND artifact_id = ?2 AND item_id != ?3)",
                params![row.run_id, artifact_id, item_id], |r| r.get(0)
            )?;
            if used {
                let other: String = tx.query_row("SELECT item_id FROM plan_evidence WHERE run_id = ?1 AND artifact_id = ?2 AND item_id != ?3 LIMIT 1", params![row.run_id, artifact_id, item_id], |r| r.get(0))?;
                return Err(StoreError::Invalid(format!("each plan item needs its own evidence artifact: '{name}' is already the evidence for {other}. Save another artifact for {item_id}")));
            }
            tx.execute("INSERT INTO plan_evidence(run_id, item_id, artifact_id) VALUES (?1, ?2, ?3) ON CONFLICT(run_id, item_id) DO UPDATE SET artifact_id = excluded.artifact_id", params![row.run_id, item_id, artifact_id])?;
            let mut events = vec![ev("plan.evidence", Level::Info, format!("Underlag sparat: {}", plan_item_label(item_id)), json!({"itemId":item_id,"artifactId":artifact_id,"version":version}))];
            // The documented pilot decisions are what the approved pilot still waited for.
            if item_id == "pilot_approval" {
                grant_build(tx, row, &mut events)?;
            }
            Ok(((), events))
        }).map(|(_, view)| view)
    }

    /// The agent or the engine cannot go on: the run is blocked with a readable reason.
    pub(crate) fn block(
        &self,
        run_id: &str,
        epoch: i64,
        reason: &str,
        evidence: Value,
    ) -> Result<RunView, StoreError> {
        let reason = clip(reason, MAX_EVENT_MESSAGE);
        self.owned(
            run_id,
            epoch,
            &[RunState::Running, RunState::Reconciling],
            |tx, row| {
                let mut events =
                    close_inference(tx, row, "unknown", "Oklart hur AI-anropet slutade.")?;
                row.state = RunState::Blocked;
                events.push(ev(
                    "run.failed",
                    Level::Error,
                    reason.clone(),
                    bounded(json!({"evidence": evidence})),
                ));
                Ok(((), events))
            },
        )
        .map(|(_, view)| view)
    }

    /// Reconciliation finished: nothing is unresolved, so the worker may write again.
    pub(crate) fn finish_reconcile(&self, run_id: &str, epoch: i64) -> Result<RunView, StoreError> {
        self.owned(run_id, epoch, &[RunState::Reconciling], |tx, row| {
            if unresolved_count(tx, &row.run_id)? > 0 {
                return Err(StoreError::Invalid("unresolved writes remain".into()));
            }
            row.state = if row.pending_decision.is_some() {
                RunState::WaitingForDecision
            } else {
                RunState::Running
            };
            Ok((
                (),
                vec![ev(
                    "reconcile.done",
                    Level::Info,
                    "Ändringar kontrollerade",
                    json!({}),
                )],
            ))
        })
        .map(|(_, view)| view)
    }

    // ---- the write gate's persistence ---------------------------------------------

    /// Checks run state, worker epoch, mandate and unresolved writes, and stores the
    /// intent, in one transaction. Only after this returns may the call be sent.
    pub(crate) fn begin_operation(
        &self,
        run_id: &str,
        epoch: i64,
        intent: &OpIntent,
    ) -> Result<String, Refusal> {
        self.begin_operation_traced(run_id, epoch, intent, None)
    }

    pub(crate) fn begin_operation_traced(
        &self,
        run_id: &str,
        epoch: i64,
        intent: &OpIntent,
        trace: Option<inference::ToolTrace>,
    ) -> Result<String, Refusal> {
        let result = self.tx(|tx| {
            let mut row = load(tx, run_id)?.ok_or(StoreError::NotFound)?;
            if row.worker_epoch != epoch {
                return Ok(Err(Refusal::StaleWorker));
            }
            if row.state != RunState::Running {
                return Ok(Err(Refusal::NotRunning(row.state)));
            }
            let Some(mandate) = row.mandate.clone() else {
                return Ok(Err(Refusal::NoMandate));
            };
            if !mandate.classes.contains(&intent.class) {
                return Ok(Err(Refusal::ClassNotAllowed(intent.class)));
            }
            if mandate.revision_only && intent.class == ToolClass::Create {
                return Ok(Err(Refusal::ClassNotAllowed(intent.class)));
            }
            if mandate.repository_id != intent.repository_id
                || row.repository_id.as_deref() != Some(intent.repository_id.as_str())
                || reserved_by(tx, &intent.repository_id)?.as_deref() != Some(row.run_id.as_str())
            {
                return Ok(Err(Refusal::WrongRepository));
            }
            if unresolved_count(tx, run_id)? > 0 {
                return Ok(Err(Refusal::UnresolvedWrites));
            }
            let op_id = trace.map_or_else(Uuid::new_v4, |trace| trace.call_id).to_string();
            if trace.is_some() && tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM operations WHERE op_id=?1)", [&op_id], |r| r.get::<_, bool>(0),
            )? {
                return Ok(Err(Refusal::Policy("this tool call already has a recorded write intent".into())));
            }
            if matches!(intent.tool.as_str(), "delete_canvas_edge" | "delete_canvas_vertex")
                && !intent.args.get("modelId").and_then(Value::as_str).map_or(Ok(false), |model| created_by_run(tx, run_id, model))?
            {
                return Ok(Err(Refusal::Policy("only a model this run created can have things removed from it".into())));
            }
            if row.instruction_version == "ims-plan-v3"
                && let Err(reason) = validate_write_scope(tx, &row, &mandate, intent)
            {
                return Ok(Err(Refusal::Policy(reason)));
            }
            if intent.tool == "draw_ims_proposal"
                && let Some(process) = intent.args.get("proposal").and_then(|v|v["processId"].as_str())
            {
                // Invalidate before transmission. An interrupted or partial write must not
                // leave an older successful readback current.
                proposals::invalidate(tx,run_id,&format!("model/{process}"))?;
            }
            let seq: i64 = tx.query_row(
                "SELECT COALESCE(MAX(seq),0)+1 FROM operations WHERE run_id = ?1",
                [run_id],
                |r| r.get(0),
            )?;
            if row.instruction_version == "ims-plan-v3" && intent.tool == "create_process_model" {
                let purpose: String = tx.query_row("SELECT request FROM decisions WHERE decision_id=?1", [&mandate.decision_id], |r| r.get(0))?;
                let purpose: PendingDecision = serde_json::from_str(&purpose).map_err(|_| StoreError::Storage("invalid stored decision".into()))?;
                if purpose.purpose.as_deref() == Some("pilot_write") {
                    tx.execute("UPDATE pilot_scope SET create_op=?2 WHERE run_id=?1", params![run_id, op_id])?;
                }
            }
            // A new model has no earlier review, and creating it changes no other model.
            let touched = if intent.tool == "create_process_model" {
                Some(json!(Vec::<String>::new()).to_string())
            } else {
                touched_models(tx, run_id, &intent.args)?.map(|models| json!(models).to_string())
            };
            tx.execute(
                "INSERT INTO operations (op_id, run_id, seq, epoch, tool, class, repository_id, target,
                   args_digest, summary, state, intent_at, touches) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,'intent',?11,?12)",
                params![
                    op_id,
                    run_id,
                    seq,
                    epoch,
                    intent.tool,
                    class_name(intent.class),
                    intent.repository_id,
                    intent.target,
                    intent.args_digest,
                    clip(&intent.summary, 300),
                    now_ms(),
                    touched,
                ],
            )?;
            let mut data = json!({"opId": op_id, "tool": intent.tool, "seq": seq});
            if let Some(trace) = trace { trace.attach(&mut data); }
            commit_row(
                tx,
                &mut row,
                vec![ev(
                    "write.intent",
                    Level::Info,
                    clip(&intent.summary, 300),
                    data,
                )],
            )?;
            Ok(Ok(op_id))
        });
        match result {
            Ok(inner) => inner,
            Err(error) => Err(Refusal::Storage(error.to_string())),
        }
    }

    pub(crate) fn pilot_model_exists(&self, run_id: &str) -> Result<bool, StoreError> {
        self.tx(|tx| {
            Ok(tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM pilot_scope WHERE run_id=?1 AND model_id IS NOT NULL)",
                [run_id],
                |r| r.get(0),
            )?)
        })
    }

    pub(crate) fn latest_smoke_source(
        &self,
        run_id: &str,
    ) -> Result<Option<(String, String, String)>, StoreError> {
        self.tx(|tx| Ok(tx.query_row(
            "SELECT json_extract(evidence,'$.smokeSourceId'), json_extract(evidence,'$.smokeRelativePath'), json_extract(evidence,'$.smokeSourceSha256') FROM operations WHERE run_id=?1 AND tool='run_ims_document_smoke' AND state='succeeded' AND json_extract(evidence,'$.smokePassed')=1 ORDER BY seq DESC LIMIT 1",
            [run_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        ).optional()?))
    }

    /// The pilot's title, when the decision grants the pilot and its model is not made yet.
    pub(crate) fn pilot_to_set_up(
        &self,
        run_id: &str,
        decision_id: &str,
    ) -> Result<Option<String>, StoreError> {
        self.tx(|tx| {
            let request: Option<String> = tx.query_row("SELECT request FROM decisions WHERE run_id=?1 AND decision_id=?2 AND status='approved'", params![run_id, decision_id], |r| r.get(0)).optional()?;
            let pilot = request.and_then(|raw| serde_json::from_str::<PendingDecision>(&raw).ok())
                .is_some_and(|decision| decision.purpose.as_deref() == Some("pilot_write"));
            if !pilot { return Ok(None); }
            Ok(tx.query_row("SELECT title FROM pilot_scope WHERE run_id=?1 AND create_op IS NULL AND model_id IS NULL", [run_id], |r| r.get(0)).optional()?)
        })
    }

    pub(crate) fn is_pilot_creation(&self, run_id: &str, op_id: &str) -> Result<bool, StoreError> {
        self.tx(|tx| {
            Ok(tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM pilot_scope WHERE run_id=?1 AND create_op=?2)",
                params![run_id, op_id],
                |r| r.get(0),
            )?)
        })
    }

    /// Records what happened to a call. Accepted also while the run is stopping and for
    /// a call a stop already marked unknown (late, real evidence).
    pub(crate) fn finish_operation(
        &self,
        run_id: &str,
        op_id: &str,
        result: OpResult,
        evidence: Value,
    ) -> Result<RunView, StoreError> {
        self.mutate(run_id, |tx, _row| {
            let (state, tool): (String, String) = tx
                .query_row(
                    "SELECT state, tool FROM operations WHERE op_id = ?1 AND run_id = ?2",
                    params![op_id, run_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?
                .ok_or(StoreError::NotFound)?;
            if state != "intent" && state != "unknown" {
                return Err(StoreError::Invalid("the operation is already settled".into()));
            }
            let pilot: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM pilot_scope WHERE run_id=?1 AND create_op=?2)", params![run_id, op_id], |r| r.get(0))?;
            if pilot {
                match result {
                    OpResult::Succeeded => {
                        let model = evidence.get("pilotModelId").and_then(Value::as_str)
                            .and_then(|id| Uuid::parse_str(id).ok()).map(|id| id.to_string())
                            .ok_or_else(|| StoreError::Invalid("pilot creation requires the returned model ID".into()))?;
                        tx.execute("UPDATE pilot_scope SET model_id=?2 WHERE run_id=?1", params![run_id, model])?;
                    }
                    OpResult::Failed | OpResult::NotSent => {
                        tx.execute("UPDATE pilot_scope SET create_op=NULL WHERE run_id=?1", [run_id])?;
                    }
                    OpResult::Unknown => {}
                }
            }
            if matches!(result, OpResult::Succeeded) && tool == "create_process_model"
                && let Some(model) = evidence.get("createdModelId").or_else(|| evidence.get("pilotModelId"))
                    .and_then(Value::as_str).and_then(|id| Uuid::parse_str(id).ok()) {
                    tx.execute("INSERT INTO models(run_id,model_id,title,verified) VALUES (?1,?2,'',0) ON CONFLICT(run_id,model_id) DO NOTHING", params![run_id, model.to_string()])?;
                    // The model created while an item is active is that item's model.
                    tx.execute("UPDATE work_items SET model_id=?2 WHERE run_id=?1 AND status='active' AND model_id IS NULL", params![run_id, model.to_string()])?;
                }
            let evidence = bounded(evidence);
            tx.execute(
                "UPDATE operations SET state = ?1, evidence = ?2, finished_at = ?3 WHERE op_id = ?4",
                params![result.state(), evidence.to_string(), now_ms(), op_id],
            )?;
            let level = match result {
                OpResult::Succeeded => Level::Info,
                OpResult::Failed | OpResult::NotSent => Level::Info,
                OpResult::Unknown => Level::Error,
            };
            Ok((
                (),
                vec![ev(
                    "write.outcome",
                    level,
                    format!("{tool}: {}", result.state()),
                    json!({"opId": op_id, "result": result.state(), "late": state == "unknown"}),
                )],
            ))
        })
        .map(|(_, view)| view)
    }

    /// Settles a write whose outcome was unknown, after an authoritative read-back.
    pub(crate) fn resolve_operation(
        &self,
        run_id: &str,
        epoch: i64,
        op_id: &str,
        applied: bool,
        evidence: Value,
    ) -> Result<RunView, StoreError> {
        self.owned(run_id, epoch, &[RunState::Reconciling], |tx, _| {
            let state: String = tx
                .query_row(
                    "SELECT state FROM operations WHERE op_id = ?1 AND run_id = ?2",
                    params![op_id, run_id],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or(StoreError::NotFound)?;
            if state != "unknown" && state != "intent" {
                return Err(StoreError::Invalid("the operation is already settled".into()));
            }
            let pilot: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM pilot_scope WHERE run_id=?1 AND create_op=?2)", params![run_id, op_id], |r| r.get(0))?;
            if pilot {
                if applied {
                    let model = evidence.get("modelId").and_then(Value::as_str)
                        .and_then(|id| Uuid::parse_str(id).ok()).map(|id| id.to_string())
                        .ok_or_else(|| StoreError::Invalid("pilot reconciliation needs the verified model ID".into()))?;
                    tx.execute("UPDATE pilot_scope SET model_id=?2 WHERE run_id=?1", params![run_id, model])?;
                } else {
                    tx.execute("UPDATE pilot_scope SET create_op=NULL WHERE run_id=?1", [run_id])?;
                }
            }
            if applied && !pilot && tx.query_row("SELECT EXISTS(SELECT 1 FROM work_items WHERE run_id=?1 AND status='active')",[run_id],|r|r.get::<_,bool>(0))? && tx.query_row("SELECT tool='create_process_model' FROM operations WHERE op_id=?1",[op_id],|r|r.get::<_,bool>(0))? {
                let model=evidence["modelId"].as_str().and_then(|id|Uuid::parse_str(id).ok()).ok_or_else(||StoreError::Invalid("verified model ID required".into()))?.to_string();
                tx.execute("INSERT OR IGNORE INTO models(run_id,model_id,title,verified) VALUES (?1,?2,'',0)",params![run_id,model])?;
                tx.execute("UPDATE work_items SET model_id=?2 WHERE run_id=?1 AND status='active' AND model_id IS NULL",params![run_id,model])?;
            }
            let new_state = if applied { "reconciledApplied" } else { "reconciledNotApplied" };
            tx.execute(
                "UPDATE operations SET state = ?1, evidence = ?2, finished_at = ?3 WHERE op_id = ?4",
                params![new_state, bounded(evidence).to_string(), now_ms(), op_id],
            )?;
            Ok((
                (),
                vec![ev(
                    "write.reconciled",
                    Level::Info,
                    (if applied { "Ändring kontrollerad: gjord" } else { "Ändring kontrollerad: inte gjord" }).to_string(),
                    json!({"opId": op_id, "applied": applied}),
                )],
            ))
        })
        .map(|(_, view)| view)
    }

    /// Ends a stop: with `give_up`, calls still in flight become unknown. Returns the
    /// view and whether the run is now `stopped`.
    pub(crate) fn settle_stop(
        &self,
        run_id: &str,
        give_up: bool,
    ) -> Result<(RunView, bool), StoreError> {
        self.settle_stop_for_epoch(run_id, None, give_up)
    }

    pub(crate) fn settle_stop_for_epoch(
        &self,
        run_id: &str,
        epoch: Option<i64>,
        give_up: bool,
    ) -> Result<(RunView, bool), StoreError> {
        self.tx(|tx| {
            let mut row = load(tx, run_id)?.ok_or(StoreError::NotFound)?;
            if epoch.is_some_and(|epoch| row.worker_epoch != epoch) {
                return Ok((view(tx, &row)?, true));
            }
            if row.state != RunState::Stopping {
                return Ok((view(tx, &row)?, row.state == RunState::Stopped));
            }
            if give_up {
                tx.execute(
                    "UPDATE operations SET state = 'unknown' WHERE run_id = ?1 AND state = 'intent'",
                    [&row.run_id],
                )?;
            }
            let in_flight: i64 = tx.query_row(
                "SELECT COUNT(*) FROM operations WHERE run_id = ?1 AND state = 'intent'",
                [&row.run_id],
                |r| r.get(0),
            )?;
            if in_flight > 0 {
                return Ok((view(tx, &row)?, false));
            }
            let events = confirm_stop(tx, &mut row)?;
            commit_row(tx, &mut row, events)?;
            Ok((view(tx, &row)?, true))
        })
    }

    /// Start-up check: runs that were active when the server stopped never restart on
    /// their own. Writes possibly in flight become unknown; the run waits for `resume`.
    pub(crate) fn recover_on_start(&self) -> Result<Vec<String>, StoreError> {
        let ids = self.active_run_ids()?;
        for id in &ids {
            self.mutate(id, |tx, row| {
                tx.execute(
                    "UPDATE operations SET state = 'unknown' WHERE run_id = ?1 AND state = 'intent'",
                    [&row.run_id],
                )?;
                match row.state {
                    RunState::WaitingForDecision => {
                        let mut events=Vec::new();
                        approval::retire_duplicate(tx,row,&mut events)?;
                        if !events.is_empty() {
                            approval::record(tx,row,&mut events)?;
                            grant_build(tx,row,&mut events)?;
                            events.extend(confirm_stop(tx,row)?);
                        }
                        Ok(((),events))
                    }
                    _ => {
                        let unknown = unresolved_count(tx, &row.run_id)?;
                        let requested = row.stop_info.as_ref().map_or(now_ms(), |s| s.requested_at);
                        row.stop_info = Some(StopInfo {
                            requested_at: requested,
                            confirmed_at: Some(now_ms()),
                            unknown_writes: unknown,
                        });
                        let mut events = close_inference(tx, row, "unknown", "Oklart hur AI-anropet slutade.")?;
                        row.state = RunState::Stopped;
                        // Writes with unknown outcome keep the reservation until reconciled.
                        if unknown == 0 {
                            release(tx, &row.run_id)?;
                        }
                        events.push(ev("stop.confirmed", Level::Info, "JAIne startades om. Välj Fortsätt.",
                            json!({"reason": "restart", "unknownWrites": unknown})));
                        Ok(((), events))
                    }
                }
            })?;
        }
        Ok(ids)
    }

    pub(crate) fn unresolved(&self, run_id: &str) -> Result<Vec<OperationView>, StoreError> {
        self.tx(|tx| unresolved_ops(tx, run_id))
    }

    pub(crate) fn mandate(&self, run_id: &str) -> Result<Option<Mandate>, StoreError> {
        self.tx(|tx| Ok(load(tx, run_id)?.ok_or(StoreError::NotFound)?.mandate))
    }

    /// The note the user gave when asking for a directed change, for the new worker.
    pub(crate) fn latest_decision_note(
        &self,
        run_id: &str,
    ) -> Result<Option<(String, String)>, StoreError> {
        self.tx(|tx| {
            Ok(tx
                .query_row(
                    "SELECT status, COALESCE(note,'') FROM decisions WHERE run_id = ?1 AND status NOT IN ('pending','superseded')
                     ORDER BY resolved_at DESC, rowid DESC LIMIT 1",
                    [run_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?)
        })
    }

    /// Resolved decisions and their evidence, in the order they were answered.
    pub(crate) fn recent_writes(
        &self,
        run_id: &str,
    ) -> Result<Vec<(String, String, String)>, StoreError> {
        self.tx(|tx| {
            Ok(tx
                .prepare(
                    "SELECT op_id, summary, state FROM operations
             WHERE run_id=?1 AND class!='lock' ORDER BY seq DESC LIMIT 20",
                )?
                .query_map([run_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                .collect::<Result<_, _>>()?)
        })
    }

    /// Totals and times for a run, summed from its events and decisions.
    pub(crate) fn statistics(&self, run_id: &str) -> Result<Value, StoreError> {
        self.tx(|tx| {
            load(tx, run_id)?.ok_or(StoreError::NotFound)?;
            let events: Vec<super::statistics::Mark> = tx
                .prepare(
                    "SELECT at, kind, data FROM events WHERE run_id = ?1
                       AND kind IN ('provider.finished','tool.started','tool.completed',
                                    'stop.confirmed','run.failed','resume.requested','run.started','run.created','run.completed')
                     ORDER BY seq",
                )?
                .query_map(params![run_id], |r| {
                    let data: String = r.get(2)?;
                    Ok(super::statistics::Mark {
                        at: r.get(0)?,
                        kind: r.get(1)?,
                        data: serde_json::from_str(&data).unwrap_or(Value::Null),
                    })
                })?
                .collect::<Result<_, _>>()?;
            let waits: Vec<super::statistics::Wait> = tx
                .prepare(
                    "SELECT json_extract(request,'$.purpose'), requested_at, resolved_at
                       FROM decisions WHERE run_id = ?1",
                )?
                .query_map(params![run_id], |r| {
                    Ok(super::statistics::Wait {
                        purpose: r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                        from: r.get(1)?,
                        to: r.get(2)?,
                    })
                })?
                .collect::<Result<_, _>>()?;
            let mut stats=super::statistics::compute(&events,&waits);
            if let Some(c)=coverage::report(tx,run_id)? {stats["sourceCoverage"]=json!(c);}
            Ok(stats)
        })
    }

    pub(crate) fn decision_history(&self, run_id: &str) -> Result<Vec<Value>, StoreError> {
        self.tx(|tx| decisions_of(tx, run_id))
    }
}

/// The overviews of the register that show a flow under another overview.
fn also_shown_in(tx: &Transaction, run_id: &str, flow: &str) -> Result<Vec<String>, StoreError> {
    let Some(row) = load(tx, run_id)? else {
        return Ok(Vec::new());
    };
    let Ok(register) = plan_artifact_json(tx, &row, "register") else {
        return Ok(Vec::new());
    };
    Ok(register["processes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| {
            entry["alsoShows"]
                .as_array()
                .is_some_and(|shown| shown.iter().any(|id| id == flow))
        })
        .filter_map(|entry| entry["id"].as_str().map(str::to_owned))
        .collect())
}

/// Every decided decision of a run, in the order decided.
fn decisions_of(tx: &Transaction, run_id: &str) -> Result<Vec<Value>, StoreError> {
    let mut query = tx.prepare(
        "SELECT request, status, COALESCE(note, '') FROM decisions
         WHERE run_id = ?1 AND status NOT IN ('pending','superseded') ORDER BY resolved_at, rowid",
    )?;
    let rows = query.query_map([run_id], |row| {
        let request: String = row.get(0)?;
        let status: String = row.get(1)?;
        let note: String = row.get(2)?;
        Ok(json!({"decision": serde_json::from_str::<Value>(&request).unwrap_or(Value::Null), "status": status, "note": note}))
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

// ---- transaction helpers -----------------------------------------------------------

fn decided_languages(tx: &Transaction, run_id: &str) -> Result<Vec<String>, StoreError> {
    let saved: Option<String> = tx
        .query_row(
            "SELECT languages FROM run_languages WHERE run_id=?1",
            [run_id],
            |r| r.get(0),
        )
        .optional()?;
    match saved {
        Some(saved) => serde_json::from_str(&saved)
            .map_err(|_| StoreError::Invalid("the decided languages cannot be read".into())),
        None => Ok(Vec::new()),
    }
}

fn valid_key(key: &str) -> Result<(), StoreError> {
    if key.is_empty()
        || key.len() > MAX_KEY_LEN
        || !key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
    {
        return Err(StoreError::Invalid("invalid idempotency key".into()));
    }
    Ok(())
}

fn bounded(value: Value) -> Value {
    let text = value.to_string();
    if text.len() <= MAX_EVENT_DATA {
        value
    } else {
        json!({"truncated": true, "preview": clip(&text, 1024)})
    }
}

/// Locking the target repository is part of any write mandate: modelM8 requires it.
fn with_lock(classes: &[ToolClass]) -> Vec<ToolClass> {
    let mut out = classes.to_vec();
    if !out.contains(&ToolClass::Lock) {
        out.push(ToolClass::Lock);
    }
    out
}

fn dedup_classes(classes: &[ToolClass]) -> Vec<ToolClass> {
    let mut out: Vec<ToolClass> = Vec::new();
    for class in classes {
        if !out.contains(class) {
            out.push(*class);
        }
    }
    out
}

pub(crate) fn class_name(class: ToolClass) -> &'static str {
    match class {
        ToolClass::Read => "read",
        ToolClass::Create => "create",
        ToolClass::Modify => "modify",
        ToolClass::Lock => "lock",
    }
}

fn class_parse(name: &str) -> ToolClass {
    match name {
        "create" => ToolClass::Create,
        "modify" => ToolClass::Modify,
        "lock" => ToolClass::Lock,
        _ => ToolClass::Read,
    }
}

fn commit_row(tx: &Transaction, row: &mut Row, events: Vec<NewEvent>) -> Result<(), StoreError> {
    let now = now_ms();
    for event in events {
        row.event_seq += 1;
        tx.execute(
            "INSERT INTO events (run_id, seq, at, kind, level, message, data) VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![
                row.run_id,
                row.event_seq,
                now,
                event.kind,
                event.level.as_str(),
                clip(&event.message, MAX_EVENT_MESSAGE),
                bounded(event.data).to_string()
            ],
        )?;
    }
    row.revision += 1;
    row.updated_at = now;
    let opt = |v: Option<String>| v;
    tx.execute(
        "UPDATE runs SET state=?2, revision=?3, event_seq=?4, step=?5, repository_id=?6,
           pending_decision=?7, mandate=?8, last_checkpoint=?9, stop_info=?10, forked_from=?11,
           worker_epoch=?12, updated_at=?13 WHERE run_id=?1",
        params![
            row.run_id,
            row.state.as_str(),
            row.revision,
            row.event_seq,
            row.step,
            row.repository_id,
            opt(row.pending_decision.as_ref().map(json_text)),
            opt(row.mandate.as_ref().map(json_text)),
            opt(row.last_checkpoint.as_ref().map(json_text)),
            opt(row.stop_info.as_ref().map(json_text)),
            opt(row.forked_from.as_ref().map(json_text)),
            row.worker_epoch,
            row.updated_at
        ],
    )?;
    Ok(())
}

fn required_new_name(tx: &Transaction, row: &Row) -> Result<Option<String>, StoreError> {
    Ok(tx
        .query_row(
            "SELECT name FROM new_repository_targets WHERE run_id=?1",
            [&row.run_id],
            |r| r.get(0),
        )
        .optional()?)
}

// A rename must not silently change the target of an earlier approval.
// Use the first approval, including for runs saved before this check existed.
fn approved_name(tx: &Transaction, row: &Row) -> Result<Option<String>, StoreError> {
    let Some(repo) = &row.repository_id else {
        return Ok(None);
    };
    if let Some(name) = required_new_name(tx, row)? {
        return Ok(Some(name));
    }
    Ok(tx.query_row("SELECT json_extract(request,'$.repositoryName') FROM decisions
        WHERE run_id=?1 AND status='approved' AND json_extract(request,'$.repositoryId')=?2
        AND json_extract(request,'$.repositoryName') IS NOT NULL ORDER BY requested_at,rowid LIMIT 1",
        params![row.run_id, repo], |r| r.get(0)).optional()?)
}

fn check_target(
    tx: &Transaction,
    row: &Row,
    id: Option<&str>,
    name: Option<&str>,
    new: Option<&super::NewRepository>,
    purpose: Option<&str>,
) -> Result<(), StoreError> {
    if let Some(required) = required_new_name(tx, row)? {
        if row.repository_id.is_none() {
            if id.is_some()
                || new.is_some_and(|n| n.name != required)
                || (purpose == Some("preparation_review") && new.is_none())
            {
                return Err(StoreError::Invalid(format!(
                    "This run requires a NEW empty repository named {required}. Request newRepository with that exact name and no repositoryId. Never reuse an existing repository."
                )));
            }
        } else if new.is_some() || (id.is_some() && id != row.repository_id.as_deref()) {
            return Err(StoreError::Invalid(format!(
                "Only the repository {required} created for this run is allowed."
            )));
        }
    }
    if id.is_some()
        && id == row.repository_id.as_deref()
        && let Some(expected) = approved_name(tx, row)?
        && name != Some(expected.as_str())
    {
        return Err(StoreError::Invalid(format!(
            "Approved repository {expected} now has a different name. Do not write to it. For a new empty target use ‘Starta i nytt tomt repo’."
        )));
    }
    Ok(())
}

fn unresolved_count(tx: &Transaction, run_id: &str) -> Result<i64, StoreError> {
    Ok(tx.query_row(
        "SELECT COUNT(*) FROM operations WHERE run_id = ?1 AND state IN ('intent','unknown')",
        [run_id],
        |r| r.get(0),
    )?)
}

fn unresolved_ops(tx: &Transaction, run_id: &str) -> Result<Vec<OperationView>, StoreError> {
    Ok(tx
        .prepare(
            "SELECT op_id, seq, tool, class, repository_id, state, summary, evidence FROM operations
             WHERE run_id = ?1 AND state IN ('intent','unknown') ORDER BY seq",
        )?
        .query_map([run_id], |r| {
            let class: String = r.get(3)?;
            let evidence: Option<String> = r.get(7)?;
            Ok(OperationView {
                op_id: r.get(0)?,
                seq: r.get(1)?,
                tool: r.get(2)?,
                class: class_parse(&class),
                repository_id: r.get(4)?,
                state: r.get(5)?,
                summary: r.get(6)?,
                evidence: evidence.and_then(|e| serde_json::from_str(&e).ok()),
            })
        })?
        .collect::<Result<_, _>>()?)
}

fn created_by_run(tx: &Transaction, run_id: &str, model_id: &str) -> Result<bool, StoreError> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM operations WHERE run_id=?1 AND state IN ('succeeded','reconciledApplied') AND json_extract(evidence,'$.createdModelId')=?2)",
        params![run_id, model_id], |r| r.get(0),
    )?)
}

fn references_other_models(value: &Value, allowed: &str) -> bool {
    match value {
        Value::Object(map) => map.iter().any(|(key, value)| {
            let key = key.to_ascii_lowercase();
            (key.ends_with("modelid") && !value.is_null() && value.as_str() != Some(allowed))
                || references_other_models(value, allowed)
        }),
        Value::Array(values) => values.iter().any(|v| references_other_models(v, allowed)),
        _ => false,
    }
}

impl Store {
    pub(crate) fn pilot_binding(&self, run: &str) -> Result<Option<String>, StoreError> {
        self.tx(|tx| {
            Ok(tx
                .query_row(
                    "SELECT model_id FROM pilot_scope WHERE run_id=?1",
                    [run],
                    |r| r.get(0),
                )
                .optional()?
                .flatten())
        })
    }
}

fn check_detail_target(
    tx: &Transaction,
    row: &Row,
    intent: &OpIntent,
    build: bool,
) -> Result<(), StoreError> {
    let run = &row.run_id;
    let drawing = intent.tool == "draw_ims_proposal";
    // A detail cannot be assembled by hand as a fallback for failed preparation.
    // Once the structured tool has actually drawn it, targeted repairs are allowed.
    if matches!(
        intent.tool.as_str(),
        "add_process_step"
            | "create_canvas_edge"
            | "create_symbol"
            | "reuse_symbol"
            | "set_step_io"
            | "set_activity_performer"
            | "set_activity_controls"
            | "set_activity_used_by"
            | "apply_model_proposal"
            | "create_process_map"
            | "create_breakdown"
            | "retarget_vertex_symbol"
    ) && tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM ims_detail_runs WHERE run_id=?1 AND version=1)",
        [run],
        |r| r.get::<_, bool>(0),
    )? {
        let bound: Option<Option<String>> = if build {
            tx.query_row("SELECT model_id FROM work_items WHERE run_id=?1 AND status='active' AND form='detail'",[run],|r|r.get(0)).optional()?
        } else {
            tx.query_row(
                "SELECT model_id FROM pilot_scope WHERE run_id=?1",
                [run],
                |r| r.get(0),
            )
            .optional()?
        };
        if let Some(model) = bound {
            let drawn:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM operations WHERE run_id=?1 AND repository_id=?2 AND tool='draw_ims_proposal' AND target=?3 AND state='succeeded')",params![run,intent.repository_id,model],|r|r.get(0))?;
            if !drawn {
                return Err(StoreError::Invalid(
                    "Use ims_draw_detail first. Never assemble a structured detail manually."
                        .into(),
                ));
            }
        }
    }
    let target = intent.args.get("modelId").and_then(Value::as_str);
    if !drawing && target.is_none() && !references_other_models(&intent.args, "") {
        return Ok(());
    }
    let invalid = || {
        StoreError::Invalid("wrong or unbound detail model, process or reviewed proposal".into())
    };
    let process = if build {
        let active:Option<(String,Option<String>)>=tx.query_row("SELECT item_id,model_id FROM work_items WHERE run_id=?1 AND status='active' AND form='detail'",[run],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
        let Some((id, model)) = active else {
            return if drawing { Err(invalid()) } else { Ok(()) };
        };
        if !drawing && proposals::latest(tx, run, &format!("ims-v1/{id}"))?.is_none() {
            return Ok(());
        }
        if model.is_none()
            || ((drawing || target.is_some()) && model.as_deref() != target)
            || references_other_models(&intent.args, model.as_deref().unwrap_or_default())
        {
            return Err(invalid());
        }
        if tx.query_row("SELECT EXISTS(SELECT 1 FROM work_items WHERE run_id=?1 AND model_id=?2 AND item_id<>?3)",params![run,model,id],|r|r.get::<_,bool>(0))? {return Err(invalid())}
        id
    } else {
        if !drawing {
            return Ok(());
        }
        let evidence = current_evidence(tx, row, "pilot_scope")?;
        let text: String = tx.query_row(
            "SELECT content FROM artifacts WHERE run_id=?1 AND artifact_id=?2",
            params![run, evidence],
            |r| r.get(0),
        )?;
        serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v["processId"].as_str().map(str::to_owned))
            .ok_or_else(invalid)?
    };
    if drawing {
        let proposal = intent.args.get("proposal").ok_or_else(invalid)?;
        if super::descriptions::missing(proposal, &decided_languages(tx, run)?) {
            return Err(StoreError::Invalid(
                "complete translations with ims_review_detail before drawing".into(),
            ));
        }
        let key = format!("ims-v1/{process}");
        let state = proposals::latest(tx, run, &key)?.ok_or_else(invalid)?;
        let review =
            proposals::latest(tx, run, &format!("review/detail/{process}"))?.ok_or_else(invalid)?;
        if proposal["processId"] != process
            || !state.current
            || !review.current
            || review.payload["ok"] != true
            || review.inputs.get(&key) != Some(&state.fingerprint)
            || review.payload["revision"] != state.version
            || state.payload["manifest"] != row.source_manifest_id
        {
            return Err(invalid());
        }
        let text: String = tx.query_row(
            "SELECT content FROM artifacts WHERE run_id=?1 AND artifact_id=?2",
            params![run, state.payload["artifactId"].as_str()],
            |r| r.get(0),
        )?;
        if serde_json::from_str::<Value>(&text).ok().as_ref() != Some(proposal) {
            return Err(invalid());
        }
    }
    Ok(())
}

fn validate_write_scope(
    tx: &Transaction,
    row: &Row,
    mandate: &Mandate,
    intent: &OpIntent,
) -> Result<(), String> {
    let raw: String = tx.query_row("SELECT request FROM decisions WHERE run_id=?1 AND decision_id=?2 AND status='approved'", params![row.run_id, mandate.decision_id], |r| r.get(0)).map_err(|_| "approved write decision is unavailable".to_owned())?;
    let decision: PendingDecision =
        serde_json::from_str(&raw).map_err(|_| "approved write decision is invalid".to_owned())?;
    let request = DecisionRequest {
        title: decision.title,
        summary: decision.summary,
        evidence: decision.evidence,
        repository_id: decision.repository_id,
        classes: decision.classes,
        area: decision.area,
        new_repository: None,
        languages: decision.languages,
        options: Vec::new(),
    };
    validate_plan_decision(tx, row, &request, decision.purpose.as_deref())
        .map_err(|e| e.to_string())?;
    check_detail_target(
        tx,
        row,
        intent,
        decision.purpose.as_deref() == Some("build_write"),
    )
    .map_err(|e| e.to_string())?;
    if decision.purpose.as_deref() == Some("build_write") {
        // A work item has one model. One created for it is built on, also after a change of
        // its kind; a second one would be left behind empty.
        if intent.tool == "create_process_model"
            && let Some((name, model)) = tx
                .query_row(
                    "SELECT name, model_id FROM work_items WHERE run_id=?1 AND status='active' AND model_id IS NOT NULL",
                    [&row.run_id],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                )
                .optional()
                .map_err(|e| e.to_string())?
        {
            return Err(format!(
                "the active item {name} has its model already: {model}. Build it in that model (modelId {model}), also after a change of its kind; do not create another"
            ));
        }
        // A merge changes every model that shows a duplicate: only where all of them are the run's.
        if matches!(
            intent.tool.as_str(),
            "merge_duplicate_objects" | "merge_duplicate_documents"
        ) {
            let new_repository: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM new_repository_targets WHERE run_id=?1)",
                    [&row.run_id],
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())?;
            if !new_repository {
                return Err("duplicates are merged only in a new repository the run built; describe them in the delivery instead".into());
            }
        }
        if matches!(
            intent.tool.as_str(),
            "create_process_map" | "apply_model_proposal" | "draw_ims_proposal"
        ) {
            let id = intent.args.get("modelId").and_then(Value::as_str).ok_or_else(|| "the composite tool needs its target model first: call create_process_model for it (title, no body), then call this tool again with the modelId that returns.".to_owned())?;
            let tracked: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM models WHERE run_id=?1 AND model_id=?2)",
                    params![row.run_id, id],
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())?;
            if !tracked {
                return Err("the target model is not tracked by this IMS run".into());
            }
        }
        return Ok(());
    }
    if decision.purpose.as_deref() != Some("pilot_write") {
        return Err("pilot or build approval is required".into());
    }
    let (title, create_op, model_id): (String, Option<String>, Option<String>) = tx
        .query_row(
            "SELECT title, create_op, model_id FROM pilot_scope WHERE run_id=?1",
            [&row.run_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(|_| "pilot scope is unavailable".to_owned())?;
    match intent.tool.as_str() {
        "lock_write_repository" | "create_document_root" | "create_document_type" | "create_document_list" | "create_description_type" => Ok(()),
        "run_ims_document_smoke" if create_op.is_none() && model_id.is_none() => Ok(()),
        "link_document" if ["symbolId", "documentIds", "updateDocumentId", "updateDocumentBody"].iter().all(|key| intent.args.get(*key).is_none_or(Value::is_null)) => Ok(()),
        "create_process_model" if create_op.is_none() && model_id.is_none()
            && intent.args.get("title").and_then(Value::as_str) == Some(title.as_str())
            && intent.args.get("body").is_none_or(Value::is_null) => {
                let passed: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM operations WHERE run_id=?1 AND repository_id=?2 AND tool='run_ims_document_smoke' AND state='succeeded' AND json_extract(evidence,'$.smokePassed')=1 AND seq=(SELECT MAX(seq) FROM operations WHERE run_id=?1 AND tool='run_ims_document_smoke') AND seq > COALESCE((SELECT MAX(seq) FROM operations WHERE run_id=?1 AND tool IN ('create_document_root','create_document_type','create_description_type') AND state IN ('succeeded','reconciledApplied')), 0))", params![row.run_id, intent.repository_id], |r| r.get(0)).map_err(|error| error.to_string())?;
                if passed { Ok(()) } else { Err("A successful document smoke test with confirmed cleanup is required before creating the pilot".into()) }
            },
        "apply_model_proposal" | "draw_ims_proposal" | "add_process_step" | "create_canvas_edge" | "move_canvas_vertices"
        | "update_canvas_edges" | "set_step_io" | "set_activity_controls" | "set_activity_performer"
        | "set_activity_used_by" | "update_model_description" | "update_swimlane_settings" | "place_in_swimlane"
        | "link_documents_to_exclusive_model_symbol" | "delete_canvas_edge" | "delete_canvas_vertex"
            if model_id.as_deref().is_some_and(|id| intent.args.get("modelId").and_then(Value::as_str) == Some(id) && !references_other_models(&intent.args, id)) => Ok(()),
        "confirm_translations" => Err("confirm_translations changes the whole repository and is not part of the pilot; write titles with update_titles".into()),
        "update_titles" => match model_id.as_deref() {
            Some(pilot) => titles_within_pilot(tx, row, &intent.args, pilot),
            None => Err("create the pilot model before changing titles".into()),
        },
        // How an activity of the pilot is done is part of what the user comments on.
        "update_symbol_description" => match model_id.as_deref() {
            Some(pilot) => {
                let symbols = symbols_of_pilot(tx, row, pilot)?;
                let own = intent.args.get("symbolId").and_then(Value::as_str)
                    .is_some_and(|id| symbols.iter().any(|s| s == id));
                if own && !references_other_models(&intent.args, pilot) {
                    Ok(())
                } else {
                    Err("update_symbol_description in the pilot may only name symbols placed on the pilot model".into())
                }
            }
            None => Err("create the pilot model before describing its activities".into()),
        },
        "link_document" => Err("in the pilot, link_document only creates the document. Attach it to a symbol of the pilot model with link_documents_to_exclusive_model_symbol (modelId, symbolId, documentIds)".into()),
        _ => Err("the approved pilot scope permits one named process model and its own proposal only".into()),
    }
}

fn current_evidence(tx: &Transaction, row: &Row, id: &str) -> Result<String, StoreError> {
    plan_items(tx, row)?
        .into_iter()
        .find(|item| item.id == id && item.status == "done")
        .and_then(|item| item.artifact_id)
        .ok_or_else(|| StoreError::Invalid(format!("current evidence is required for {id}")))
}

/// Whether the delivery was approved after the last write and the pilot and delivery
/// approvals still rest on the current evidence. From then on nothing is left to do but
/// finish: any further save or write would make the approval stale.
fn delivery_approval_current(tx: &Transaction, row: &Row) -> Result<bool, StoreError> {
    Ok(tx.query_row("SELECT EXISTS(SELECT 1 FROM delivery_approvals a JOIN decisions d ON d.decision_id=a.decision_id AND d.run_id=a.run_id WHERE a.run_id=?1 AND d.status='approved' AND a.write_seq=(SELECT COALESCE(MAX(seq),0) FROM operations WHERE run_id=?1 AND class!='lock' AND (state IN ('succeeded','reconciledApplied') OR json_extract(evidence,'$.mayBePartial')=1)) AND a.decision_id=(SELECT decision_id FROM decisions WHERE run_id=?1 AND json_extract(request,'$.purpose')='delivery_review' ORDER BY requested_at DESC, rowid DESC LIMIT 1))", [&row.run_id], |r| r.get(0))?)
}

fn approved_evidence(
    tx: &Transaction,
    row: &Row,
    purpose: &str,
    item: &str,
) -> Result<bool, StoreError> {
    let artifact = current_evidence(tx, row, item)?;
    let mut query = tx.prepare("SELECT request, status FROM decisions WHERE run_id = ?1 AND status!='superseded' ORDER BY requested_at DESC, rowid DESC")?;
    let decisions = query.query_map([&row.run_id], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    for decision in decisions {
        let (request, status) = decision?;
        let request: PendingDecision = serde_json::from_str(&request)
            .map_err(|_| StoreError::Storage("invalid stored decision".into()))?;
        if request.purpose.as_deref() == Some(purpose) {
            let required: &[&str] = match purpose {
                "preparation_review" => &["sources", "register", "preparation"],
                "pilot_review" => &["repository_setup", "pilot_build"],
                "delivery_review" => &["build", "review", "delivery"],
                _ => &[item],
            };
            if status != "approved" || !request.evidence.contains(&artifact) {
                return Ok(false);
            }
            for id in required {
                let current = match current_evidence(tx, row, id) {
                    Ok(current) => current,
                    Err(StoreError::Invalid(_)) => return Ok(false),
                    Err(error) => return Err(error),
                };
                if !request.evidence.contains(&current) {
                    return Ok(false);
                }
            }
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether a preparation review asked now also lets the pilot be built: only when the run
/// has, or is to get, a repository the mandate can name.
fn grants_pilot(row: &Row, request: &DecisionRequest) -> bool {
    request.new_repository.is_some()
        || request.repository_id.is_some()
        || row.repository_id.is_some()
}

/// The approved preparation whose pilot is still to get its write mandate.
fn pilot_from_preparation(
    tx: &Transaction,
    row: &Row,
) -> Result<Option<PendingDecision>, StoreError> {
    let Some((preparation, at)) = approval::last_answer(tx, &row.run_id, "preparation_review")?
    else {
        return Ok(None);
    };
    if preparation.pilot_title.is_none() {
        return Ok(None);
    }
    let granted: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM decisions WHERE run_id=?1 AND status='approved'
         AND json_extract(request,'$.purpose')='pilot_write' AND requested_at>=?2)",
        params![row.run_id, at],
        |r| r.get(0),
    )?;
    Ok((!granted).then_some(preparation))
}

/// Records the pilot write the user granted by approving the preparation, as an approved
/// pilot_write, so that everything that follows the pilot's mandate treats it as one.
fn grant_pilot(
    tx: &Transaction,
    row: &mut Row,
    preparation: &PendingDecision,
    repository: &str,
    events: &mut Vec<NewEvent>,
) -> Result<(), StoreError> {
    let Some(title) = preparation.pilot_title.clone() else {
        return Ok(());
    };
    let evidence = vec![
        current_evidence(tx, row, "design")?,
        current_evidence(tx, row, "pilot_scope")?,
    ];
    let mut grant = granted(
        "pilot_write",
        preparation,
        repository,
        evidence,
        row.revision,
    );
    grant.pilot_title = Some(title.clone());
    grant.title = "Skrivmandat för piloten (ingår i förberedelserna)".into();
    grant.summary = format!("Piloten \"{title}\" får byggas. Godkänt med förberedelserna.");
    grant.repository_name = grant.repository_name.or_else(|| {
        preparation
            .new_repository
            .as_ref()
            .map(|new| new.name.clone())
    });
    record_grant(
        tx,
        row,
        grant,
        &format!("Ingår i förberedelsebeslutet {}", preparation.decision_id),
        format!("Piloten {title} får byggas"),
        events,
    )
}

/// Gives the build its write mandate when the user approved the pilot with a question that
/// said so, once the pilot decisions are documented: right away when there was no feedback,
/// otherwise when the agent has registered pilot_approval. Nothing happens when the
/// documentation does not hold yet; build_write can then still be asked.
fn grant_build(
    tx: &Transaction,
    row: &mut Row,
    events: &mut Vec<NewEvent>,
) -> Result<(), StoreError> {
    if row.instruction_version != "ims-plan-v3" || row.pending_decision.is_some() {
        return Ok(());
    }
    let (Some(review), Some(repository)) = (approval::current(tx, row)?, row.repository_id.clone())
    else {
        return Ok(());
    };
    if review.grants_build != Some(true) {
        return Ok(());
    }
    // Once per approval of the pilot: a review again during the build grants it anew.
    let built: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM decisions WHERE run_id=?1 AND status='approved'
         AND json_extract(request,'$.purpose')='build_write'
         AND requested_at>=(SELECT resolved_at FROM decisions WHERE decision_id=?2))",
        params![row.run_id, review.decision_id],
        |r| r.get(0),
    )?;
    if built {
        return Ok(());
    }
    let record = match current_evidence(tx, row, "pilot_approval") {
        Ok(record) => record,
        Err(StoreError::Invalid(_)) => return Ok(()),
        Err(error) => return Err(error),
    };
    let mut grant = granted(
        "build_write",
        &review,
        &repository,
        vec![record],
        row.revision,
    );
    grant.languages = decided_languages(tx, &row.run_id)?;
    match validate_plan_decision(tx, row, &grant.as_request(), Some("build_write")) {
        Ok(()) => {}
        Err(StoreError::Invalid(_)) => return Ok(()),
        Err(error) => return Err(error),
    }
    grant.title = "Skrivmandat för bygget (ingår i pilotgodkännandet)".into();
    grant.summary = "Resten av ledningssystemet får byggas. Godkänt med piloten.".into();
    record_grant(
        tx,
        row,
        grant,
        &format!("Ingår i pilotgodkännandet {}", review.decision_id),
        "Resten får byggas".into(),
        events,
    )
}

/// An approved write the user gave with another decision, before it is recorded.
fn granted(
    purpose: &str,
    from: &PendingDecision,
    repository: &str,
    evidence: Vec<String>,
    revision: i64,
) -> PendingDecision {
    PendingDecision {
        kind_change: None,
        decision_id: Uuid::new_v4().to_string(),
        purpose: Some(purpose.into()),
        languages: from.languages.clone(),
        pilot_title: None,
        grants_build: None,
        title: String::new(),
        summary: String::new(),
        options: Vec::new(),
        evidence,
        evidence_revision: revision,
        repository_id: Some(repository.to_owned()),
        repository_name: from.repository_name.clone(),
        primary_locale: from.primary_locale.clone(),
        secondary_locale: from.secondary_locale.clone(),
        model_count: None,
        is_empty: None,
        models_empty: None,
        previous_repository_id: None,
        previous_repository_name: None,
        classes: vec![ToolClass::Create, ToolClass::Modify],
        area: None,
        new_repository: None,
        requested_at: now_ms(),
    }
}

/// Records the write as approved and makes it the run's mandate.
fn record_grant(
    tx: &Transaction,
    row: &mut Row,
    grant: PendingDecision,
    note: &str,
    message: String,
    events: &mut Vec<NewEvent>,
) -> Result<(), StoreError> {
    tx.execute(
        "INSERT INTO decisions (decision_id, run_id, request, evidence_revision, status, note, requested_at, resolved_at)
         VALUES (?1,?2,?3,?4,'approved',?5,?6,?6)",
        params![
            grant.decision_id,
            row.run_id,
            json_text(&grant),
            grant.evidence_revision,
            note,
            grant.requested_at,
        ],
    )?;
    let repository = grant.repository_id.clone().unwrap_or_default();
    row.mandate = Some(Mandate {
        decision_id: grant.decision_id.clone(),
        repository_id: repository.clone(),
        classes: with_lock(&grant.classes),
        area: None,
        revision_only: false,
    });
    events.push(ev(
        "mandate.granted",
        Level::Info,
        message,
        json!({"decisionId": grant.decision_id, "purpose": grant.purpose, "repositoryId": repository}),
    ));
    Ok(())
}

fn pilot_title(tx: &Transaction, row: &Row) -> Result<String, StoreError> {
    let id = current_evidence(tx, row, "pilot_scope")?;
    let content: String = tx.query_row(
        "SELECT content FROM artifacts WHERE run_id = ?1 AND artifact_id = ?2",
        params![row.run_id, id],
        |r| r.get(0),
    )?;
    let value: Value = serde_json::from_str(&content).map_err(|_| {
        StoreError::Invalid("pilot_scope evidence must be JSON with pilotTitle".into())
    })?;
    let title = value
        .get("pilotTitle")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|title| !title.is_empty() && title.len() <= 200)
        .ok_or_else(|| StoreError::Invalid("pilot_scope evidence needs a pilotTitle".into()))?;
    Ok(title.to_owned())
}

/// Whether a model's latest review is newer than every write that can have changed it. A
/// write that names a model, or symbols only some models hold, leaves the other models'
/// reviews as they were; a write that names nothing identifiable can have changed any.
fn current_model_review(
    tx: &Transaction,
    run_id: &str,
    model_id: &str,
) -> Result<bool, StoreError> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM model_reviews WHERE run_id=?1 AND model_id=?2 AND write_seq >= COALESCE((SELECT MAX(seq) FROM operations WHERE run_id=?1 AND class!='lock' AND (state IN ('succeeded','reconciledApplied') OR json_extract(evidence,'$.mayBePartial')=1) AND (touches IS NULL OR EXISTS(SELECT 1 FROM json_each(touches) WHERE value=?2))),0))",
        params![run_id, model_id], |r| r.get(0)
    )?)
}

/// The models a write can change, from the models and symbols its arguments name. None
/// when that cannot be told, which is taken to mean every model.
fn touched_models(
    tx: &Transaction,
    run_id: &str,
    args: &Value,
) -> Result<Option<Vec<String>>, StoreError> {
    let entries: Vec<&Value> = std::iter::once(args)
        .chain(
            args.get("items")
                .and_then(Value::as_array)
                .into_iter()
                .flatten(),
        )
        .collect();
    let mut models: Vec<String> = Vec::new();
    let mut symbols: Vec<&str> = Vec::new();
    for entry in entries {
        let Some(map) = entry.as_object() else {
            continue;
        };
        for (key, value) in map {
            let key = key.to_ascii_lowercase();
            if key.ends_with("modelid")
                && let Some(id) = value.as_str()
            {
                if !models.iter().any(|m| m == id) {
                    models.push(id.to_owned());
                }
            } else if matches!(key.as_str(), "symbolid" | "edgeid" | "keepsymbolid")
                && let Some(id) = value.as_str()
            {
                symbols.push(id);
            } else if key == "duplicatesymbolids" {
                // A merge changes the models that show a duplicate.
                symbols.extend(
                    value
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str),
                );
            }
        }
    }
    if models.is_empty() && symbols.is_empty() {
        return Ok(None);
    }
    if !symbols.is_empty() {
        let mut held =
            tx.prepare("SELECT model_id, symbol_ids FROM translation_reviews WHERE run_id=?1")?;
        let rows: Vec<(String, String)> = held
            .query_map([run_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        for symbol in symbols {
            let owners: Vec<&String> = rows
                .iter()
                .filter(|(_, ids)| ids.contains(symbol))
                .map(|(model, _)| model)
                .collect();
            // A symbol no review has seen may belong to any model.
            if owners.is_empty() {
                return Ok(None);
            }
            for owner in owners {
                if !models.contains(owner) {
                    models.push(owner.clone());
                }
            }
        }
    }
    Ok(Some(models))
}

/// A model goes to the user only when its latest review found every language titled. A
/// review without a translation result (an older modelM8) does not hold anything back.
fn require_translations(tx: &Transaction, row: &Row, model_id: &str) -> Result<(), StoreError> {
    let open: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM translation_reviews WHERE run_id=?1 AND model_id=?2 AND passed=0)",
        params![row.run_id, model_id], |r| r.get(0)
    )?;
    if !open {
        return Ok(());
    }
    Err(StoreError::Invalid(format!(
        "model {model_id} has titles or descriptions that are missing or identical across languages: write every title with update_titles; for the descriptions of activities run ims_draw_detail again without arguments if the model was drawn with it, otherwise update_symbol_description. Then run review_process_model again (only real proper names go in its unchangedTitles)"
    )))
}

/// The names that were let through although they break the naming rules.
fn accepted_names(tx: &rusqlite::Transaction<'_>, run_id: &str) -> Result<Vec<String>, StoreError> {
    let mut statement = tx.prepare(
        "SELECT DISTINCT value FROM events, json_each(events.data, '$.names')
         WHERE run_id=?1 AND kind='names.accepted' ORDER BY value",
    )?;
    let names = statement
        .query_map([run_id], |row| row.get(0))?
        .collect::<Result<Vec<String>, _>>()?;
    Ok(names)
}

/// The titles the agent kept identical in every language, for the user to judge.
fn with_unchanged_titles(summary: &str, unchanged: &[String]) -> String {
    let mut text = summary
        .lines()
        .filter(|line| {
            let line = line.trim_start_matches([' ', '-', '*']);
            !line.starts_with("Lika på alla språk (namn, kontrollera):")
                && !line.starts_with("Lika på alla språk:")
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim_end()
        .to_owned();
    if !unchanged.is_empty() {
        text.push_str(&format!(
            "\n\nLika på alla språk (namn, kontrollera): {}",
            clip(&unchanged.join(", "), 900)
        ));
    }
    text
}

#[test]
fn repeated_pilot_review_has_one_canonical_translation_note() {
    let names = vec!["ABC".to_owned()];
    let first = with_unchanged_titles("Granska\n- **Lika på alla språk:** Exempel", &names);
    assert_eq!(
        first,
        "Granska\n\nLika på alla språk (namn, kontrollera): ABC"
    );
    assert_eq!(with_unchanged_titles(&first, &names), first);
    assert_eq!(with_unchanged_titles(&first, &[]), "Granska");
}

fn unchanged_titles(tx: &Transaction, row: &Row) -> Result<Vec<String>, StoreError> {
    let mut query = tx.prepare("SELECT unchanged FROM translation_reviews WHERE run_id=?1")?;
    let rows = query.query_map([&row.run_id], |r| r.get::<_, String>(0))?;
    let mut titles = std::collections::BTreeSet::new();
    for stored in rows {
        titles.extend(
            serde_json::from_str::<Vec<String>>(&stored?)
                .map_err(|_| StoreError::Storage("invalid stored translation review".into()))?,
        );
    }
    Ok(titles.into_iter().collect())
}

/// The symbols the latest review found on the pilot model.
fn symbols_of_pilot(tx: &Transaction, row: &Row, pilot: &str) -> Result<Vec<String>, String> {
    let stored: Option<String> = tx
        .query_row(
            "SELECT symbol_ids FROM translation_reviews WHERE run_id=?1 AND model_id=?2",
            params![row.run_id, pilot],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    stored
        .and_then(|s| serde_json::from_str(&s).ok())
        .ok_or_else(|| {
            "run review_process_model on the pilot before changing its titles or descriptions"
                .to_owned()
        })
}

/// `update_titles` within the pilot: the pilot model, its edge labels and the symbols its
/// latest review found on it.
fn titles_within_pilot(
    tx: &Transaction,
    row: &Row,
    args: &Value,
    pilot: &str,
) -> Result<(), String> {
    let symbols = symbols_of_pilot(tx, row, pilot)?;
    let items = args.get("items").and_then(Value::as_array);
    let entries = std::iter::once(args).chain(items.into_iter().flatten());
    for entry in entries {
        let given = |key: &str| entry.get(key).filter(|v| !v.is_null());
        if given("symbolId")
            .is_some_and(|v| !v.as_str().is_some_and(|id| symbols.iter().any(|s| s == id)))
        {
            return Err(
                "update_titles in the pilot may only name symbols placed on the pilot model".into(),
            );
        }
        let model = given("modelId").or_else(|| args.get("modelId"));
        if given("edgeId").is_some() && model.and_then(Value::as_str) != Some(pilot) {
            return Err("an edge label in the pilot needs the pilot's modelId".into());
        }
    }
    if references_other_models(args, pilot) {
        return Err("update_titles may only change the pilot model".into());
    }
    Ok(())
}

fn validate_pilot_decisions(tx: &Transaction, row: &Row) -> Result<(), StoreError> {
    let approval_artifact = current_evidence(tx, row, "pilot_approval")?;
    let pilot_artifact = current_evidence(tx, row, "pilot_build")?;
    let content: String = tx.query_row(
        "SELECT content FROM artifacts WHERE run_id=?1 AND artifact_id=?2",
        params![row.run_id, approval_artifact],
        |r| r.get(0),
    )?;
    let value: Value = serde_json::from_str(&content)
        .map_err(|_| StoreError::Invalid("pilot_approval evidence must be JSON".into()))?;
    if value.get("pilotBuildArtifactId").and_then(Value::as_str) != Some(pilot_artifact.as_str())
        || !value.get("decisions").is_some_and(Value::is_array)
    {
        return Err(StoreError::Invalid(
            "pilot approval must identify the current pilot artifact and contain shared decisions"
                .into(),
        ));
    }
    let feedback = value
        .get("feedbackDecisionIds")
        .and_then(Value::as_array)
        .ok_or_else(|| StoreError::Invalid("pilot approval needs feedbackDecisionIds".into()))?;
    let messages = value
        .get("feedbackMessageSeqs")
        .and_then(Value::as_array)
        .ok_or_else(|| StoreError::Invalid("pilot approval needs feedbackMessageSeqs".into()))?;
    let decisions = value.get("decisions").and_then(Value::as_array).unwrap();
    let mut decision_ids = std::collections::HashSet::new();
    for decision in decisions {
        let id = decision
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| StoreError::Invalid("each pilot decision needs an id".into()))?;
        if !decision_ids.insert(id)
            || decision
                .get("description")
                .and_then(Value::as_str)
                .is_none_or(|s| s.trim().is_empty())
            || !matches!(
                decision.get("appliesTo").and_then(Value::as_str),
                Some("all" | "pilot")
            )
        {
            return Err(StoreError::Invalid(
                "pilot decisions need unique ids, descriptions and an all or pilot scope".into(),
            ));
        }
    }
    for feedback_id in feedback {
        if feedback_id.as_str().is_none_or(|id| {
            !decisions.iter().any(|d| {
                d.get("feedbackDecisionIds")
                    .and_then(Value::as_array)
                    .is_some_and(|ids| ids.iter().any(|v| v.as_str() == Some(id)))
            })
        }) {
            return Err(StoreError::Invalid(
                "each pilot feedback decision needs a documented outcome".into(),
            ));
        }
    }
    for message in messages {
        if message.as_i64().is_none_or(|seq| {
            !decisions.iter().any(|d| {
                d.get("feedbackMessageSeqs")
                    .and_then(Value::as_array)
                    .is_some_and(|ids| ids.iter().any(|v| v.as_i64() == Some(seq)))
            })
        }) {
            return Err(StoreError::Invalid(
                "each pilot feedback message needs a documented outcome".into(),
            ));
        }
    }
    let mut query = tx.prepare("SELECT request, status, requested_at, resolved_at FROM decisions WHERE run_id=?1 ORDER BY requested_at DESC, rowid DESC")?;
    let rows = query.query_map([&row.run_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, Option<i64>>(3)?,
        ))
    })?;
    let mut approved_id = None;
    let mut approved_at = None;
    let mut first_review = None;
    for row in rows {
        let (request, status, requested_at, resolved_at) = row?;
        let decision: PendingDecision = serde_json::from_str(&request)
            .map_err(|_| StoreError::Storage("invalid stored decision".into()))?;
        if decision.purpose.as_deref() != Some("pilot_review") {
            continue;
        }
        first_review =
            Some(first_review.map_or(requested_at, |first: i64| first.min(requested_at)));
        if status == "approved" && approved_id.is_none() {
            approved_id = Some(decision.decision_id);
            approved_at = resolved_at;
        } else if status == "changesRequested"
            && !feedback
                .iter()
                .any(|id| id.as_str() == Some(decision.decision_id.as_str()))
        {
            return Err(StoreError::Invalid(
                "pilot feedback decisions must be included in the approved pilot record".into(),
            ));
        }
    }
    if value.get("pilotReviewDecisionId").and_then(Value::as_str) != approved_id.as_deref()
        || approved_id.is_none()
    {
        return Err(StoreError::Invalid(
            "pilot approval must identify the user's approved review".into(),
        ));
    }
    let mut query = tx.prepare("SELECT seq, delivered FROM run_messages WHERE run_id=?1 AND at>=?2 AND at<=?3 ORDER BY seq")?;
    let rows = query.query_map(
        params![
            row.run_id,
            first_review.unwrap_or_default(),
            approved_at.unwrap_or_default()
        ],
        |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?)),
    )?;
    for row in rows {
        let (seq, delivered) = row?;
        if !delivered || !messages.iter().any(|entry| entry.as_i64() == Some(seq)) {
            return Err(StoreError::Invalid(format!(
                "pilot comment {seq} must be read and included in the pilot decisions"
            )));
        }
    }
    Ok(())
}

fn plan_artifact_json(tx: &Transaction, row: &Row, item: &str) -> Result<Value, StoreError> {
    let id = current_evidence(tx, row, item)?;
    let content: String = tx.query_row(
        "SELECT content FROM artifacts WHERE run_id=?1 AND artifact_id=?2",
        params![row.run_id, id],
        |r| r.get(0),
    )?;
    serde_json::from_str(&content)
        .map_err(|_| StoreError::Invalid(format!("{item} evidence must be JSON")))
}

pub(crate) fn navigation_model_covered(
    reachable: &[String],
    exceptions: &[Value],
    model: &str,
) -> bool {
    reachable.iter().any(|id| id == model)
        || exceptions.iter().any(|exception| {
            exception.get("modelId").and_then(Value::as_str) == Some(model)
                && exception
                    .get("reason")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty())
        })
}

/// What the delivery still lacks after the last write to the repository, all at once, so
/// that the agent does a final sweep instead of finding the checks one refusal at a time.
fn missing_delivery_checks(tx: &Transaction, row: &Row) -> Result<Vec<String>, StoreError> {
    const LAST_WRITE: &str = "(SELECT COALESCE(MAX(seq),0) FROM operations WHERE run_id=?1 AND class!='lock' AND (state IN ('succeeded','reconciledApplied') OR json_extract(evidence,'$.mayBePartial')=1))";
    let current = |table: &str, extra: &str| -> Result<bool, StoreError> {
        Ok(tx.query_row(&format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE run_id=?1 {extra} AND write_seq={LAST_WRITE})"), [&row.run_id], |r| r.get(0))?)
    };
    let mut missing = Vec::new();
    let mut stale = Vec::new();
    let mut open_titles = Vec::new();
    let mut models = tx.prepare("SELECT model_id FROM models WHERE run_id=?1 ORDER BY model_id")?;
    for model in models.query_map([&row.run_id], |r| r.get::<_, String>(0))? {
        let model = model?;
        if !current_model_review(tx, &row.run_id, &model)? {
            stale.push(model.clone());
        }
        let open: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM translation_reviews WHERE run_id=?1 AND model_id=?2 AND passed=0)", params![row.run_id, model], |r| r.get(0))?;
        if open {
            open_titles.push(model);
        }
    }
    if !stale.is_empty() {
        let shown: Vec<&str> = stale.iter().take(4).map(String::as_str).collect();
        let more = stale.len().saturating_sub(shown.len());
        missing.push(format!("{} model(s) have no review after the last write ({}{}): run review_process_model on each, then ims_record_model", stale.len(), shown.join(", "), if more > 0 { format!(" and {more} more") } else { String::new() }));
    }
    if !open_titles.is_empty() {
        missing.push(format!("titles are missing or identical across languages in {}: write every language with update_titles and review again (only real proper names go in unchangedTitles)", open_titles.join(", ")));
    }
    if !current("document_reviews", "AND passed=1")? {
        missing
            .push("run verify_document_links for the entire repository and all languages".into());
    }
    if !current("navigation_reviews", "")? {
        missing.push("read the current navigation tree from the root model".into());
    }
    let entries = register_entry_count(tx, row);
    let every_entry = entries.map_or("every register entry".to_owned(), |n| {
        format!("all {n} register entries")
    });
    if !current("coverage_reviews", "")? {
        missing.push(format!(
            "run verify_process_coverage from the navigation root with {every_entry} as expected (every level: L0, L1 and L2)"
        ));
    } else if let Some(n) = entries {
        let covered: i64 = tx.query_row(&format!("SELECT expected_count FROM coverage_reviews WHERE run_id=?1 AND write_seq={LAST_WRITE}"), [&row.run_id], |r| r.get(0))?;
        if covered != n as i64 {
            missing.push(format!(
                "run verify_process_coverage again with all {n} register entries as expected (every level: L0, L1 and L2); the last run had {covered}"
            ));
        }
    }
    Ok(missing)
}

/// The changes to the register that hold: those since the build was last run again.
fn adjustments_of(tx: &Transaction, run_id: &str) -> Result<Vec<Value>, StoreError> {
    Ok(tx
        .prepare(
            "SELECT data FROM events WHERE run_id=?1 AND kind='register.adjusted'
             AND seq > (SELECT COALESCE(MAX(seq),0) FROM events WHERE run_id=?1 AND kind='run.redo'
                        AND json_extract(data,'$.phase')!='delivery')
             ORDER BY seq",
        )?
        .query_map([run_id], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?
        .iter()
        .filter_map(|data| serde_json::from_str(data).ok())
        .collect())
}

/// The register as the build holds it.
fn adjusted_register(tx: &Transaction, row: &Row) -> Result<Value, StoreError> {
    let mut register = plan_artifact_json(tx, row, "register")?;
    super::register::with_adjustments(&mut register, &adjustments_of(tx, &row.run_id)?);
    Ok(register)
}

/// How many entries the delivery's process coverage must have: every process of the register
/// and of approved splits. None when the register cannot be read.
fn register_entry_count(tx: &Transaction, row: &Row) -> Option<usize> {
    let register = adjusted_register(tx, row).ok()?;
    let registered = register.get("processes")?.as_array()?.clone();
    let history = decisions_of(tx, &row.run_id).ok()?;
    Some(super::register::with_approved_changes(registered, &history).len())
}

fn validate_delivery_coverage(tx: &Transaction, row: &Row) -> Result<(), StoreError> {
    let missing = missing_delivery_checks(tx, row)?;
    if !missing.is_empty() {
        let list: Vec<String> = missing
            .iter()
            .enumerate()
            .map(|(i, check)| format!("({}) {check}", i + 1))
            .collect();
        return Err(StoreError::Invalid(format!(
            "before delivery, after the last write to the repository, still missing: {}. Do all of them, then ask again; any further write makes the reviews stale",
            list.join("; ")
        )));
    }
    let documents_current: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM document_reviews WHERE run_id=?1 AND passed=1 AND write_seq=(SELECT COALESCE(MAX(seq),0) FROM operations WHERE run_id=?1 AND class!='lock' AND (state IN ('succeeded','reconciledApplied') OR json_extract(evidence,'$.mayBePartial')=1)))", [&row.run_id], |r| r.get(0))?;
    if !documents_current {
        return Err(StoreError::Invalid("run verify_document_links for the entire repository and all languages after the last write before delivery".into()));
    }
    let register = adjusted_register(tx, row)?;
    let build = plan_artifact_json(tx, row, "build")?;
    let review = plan_artifact_json(tx, row, "review")?;
    let nav: Option<(String, String)> = tx.query_row("SELECT root_model_id,reachable_models FROM navigation_reviews WHERE run_id=?1 AND write_seq=(SELECT COALESCE(MAX(seq),0) FROM operations WHERE run_id=?1 AND class!='lock' AND (state IN ('succeeded','reconciledApplied') OR json_extract(evidence,'$.mayBePartial')=1))", [&row.run_id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    let (root, nav) = nav.ok_or_else(|| {
        StoreError::Invalid(
            "read the current navigation tree from the root model before delivery".into(),
        )
    })?;
    let reachable: Vec<String> = serde_json::from_str(&nav)
        .map_err(|_| StoreError::Storage("invalid stored navigation review".into()))?;
    let root_verified: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM models WHERE run_id=?1 AND model_id=?2 AND verified=1)",
        params![row.run_id, root],
        |r| r.get(0),
    )?;
    if !root_verified {
        return Err(StoreError::Invalid(
            "the navigation root needs a verified model".into(),
        ));
    }
    let mut exceptions = review
        .get("navigationExceptions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    // The models of processes the build took out of the register.
    for adjustment in adjustments_of(tx, &row.run_id)? {
        for model in adjustment["left"].as_array().into_iter().flatten() {
            exceptions.push(serde_json::json!({"modelId": model, "reason": "taken out of the register during the build"}));
        }
    }
    let registered = register
        .get("processes")
        .and_then(Value::as_array)
        .filter(|v| !v.is_empty())
        .ok_or_else(|| StoreError::Invalid("register needs a nonempty processes list".into()))?;
    // The flows of an approved split are processes of the delivery too.
    let expected =
        super::register::with_approved_changes(registered.clone(), &decisions_of(tx, &row.run_id)?);
    let split: Vec<&str> = expected[registered.len()..]
        .iter()
        .filter_map(|p| p["id"].as_str())
        .collect();
    if expected.iter().any(|p| p.get("level").is_some())
        && let Some(problem) = super::register::structure_error(&expected)
    {
        return Err(StoreError::Invalid(format!(
            "the register structure is wrong: {problem}"
        )));
    }
    let built = build
        .get("processes")
        .and_then(Value::as_array)
        .ok_or_else(|| StoreError::Invalid("build evidence needs a processes list".into()))?;
    let coverage: Option<(String, String, String, i64, String, bool)> = tx.query_row("SELECT root_model_id,register_artifact_id,build_artifact_id,expected_count,matched_models,passed FROM coverage_reviews WHERE run_id=?1 AND write_seq=(SELECT COALESCE(MAX(seq),0) FROM operations WHERE run_id=?1 AND class!='lock' AND (state IN ('succeeded','reconciledApplied') OR json_extract(evidence,'$.mayBePartial')=1))", [&row.run_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))).optional()?;
    let (coverage_root, coverage_register, coverage_build, coverage_count, coverage_models, coverage_passed) = coverage.ok_or_else(|| StoreError::Invalid("run verify_process_coverage for the approved register and navigation root after the last write".into()))?;
    let coverage_models: Vec<String> = serde_json::from_str(&coverage_models)
        .map_err(|_| StoreError::Storage("invalid stored coverage review".into()))?;
    let mut coverage_problems = Vec::new();
    if !coverage_passed {
        coverage_problems.push("the last coverage run did not pass".to_owned());
    }
    if coverage_root != root {
        coverage_problems
            .push("coverage was run from another root than the current navigation root".to_owned());
    }
    if coverage_count != expected.len() as i64 {
        let added = if split.is_empty() {
            String::new()
        } else {
            format!(
                ", {} of them from approved splits ({})",
                split.len(),
                split.join(", ")
            )
        };
        coverage_problems.push(format!("coverage covers {coverage_count} rows but the register has {} entries (the overview and every level entry count){added}", expected.len()));
    }
    if coverage_register != current_evidence(tx, row, "register")? {
        coverage_problems.push("coverage was run against an older register".to_owned());
    }
    if coverage_build != current_evidence(tx, row, "build")? {
        coverage_problems.push("coverage was run against an older build evidence: run verify_process_coverage again after the last build save".to_owned());
    }
    if !coverage_problems.is_empty() {
        return Err(StoreError::Invalid(format!(
            "process coverage must pass for each registered process and the current navigation root: {}",
            coverage_problems.join("; ")
        )));
    }

    let reviewed = review
        .get("models")
        .and_then(Value::as_array)
        .ok_or_else(|| StoreError::Invalid("review evidence needs a models list".into()))?;
    let pilot = current_evidence(tx, row, "pilot_build")?;
    let pilot_decisions = plan_artifact_json(tx, row, "pilot_approval")?;
    let decision = pilot_decisions
        .get("pilotReviewDecisionId")
        .and_then(Value::as_str)
        .ok_or_else(|| StoreError::Invalid("pilot review decision missing".into()))?;
    let mut ids = std::collections::HashSet::new();
    let mut problems: Vec<String> = Vec::new();
    for process in &expected {
        let id = process
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| StoreError::Invalid("a register process needs an id".into()))?;
        if !ids.insert(id)
            || process
                .get("name")
                .and_then(Value::as_str)
                .is_none_or(|name| name.trim().is_empty())
            || process
                .get("sourceIds")
                .and_then(Value::as_array)
                .is_none_or(|sources| {
                    sources.is_empty()
                        || sources
                            .iter()
                            .any(|source| source.as_str().is_none_or(|s| s.trim().is_empty()))
                })
        {
            return Err(StoreError::Invalid(format!(
                "process {id} needs a unique id, name and sources"
            )));
        }
        let matches: Vec<_> = built
            .iter()
            .filter(|entry| entry.get("processId").and_then(Value::as_str) == Some(id))
            .collect();
        if matches.len() != 1 {
            problems.push(format!(
                "process {id} needs exactly one build record, found {}",
                matches.len()
            ));
            continue;
        }
        let entry = matches[0];
        let Some(model) = entry.get("modelId").and_then(Value::as_str) else {
            problems.push(format!("process {id} needs a modelId in its build record"));
            continue;
        };
        let shared: Vec<&str> = pilot_decisions
            .get("decisions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|d| d.get("appliesTo").and_then(Value::as_str) == Some("all"))
            .filter_map(|d| d.get("id").and_then(Value::as_str))
            .collect();
        let mut wrong = Vec::new();
        if entry.get("pilotBuildArtifactId").and_then(Value::as_str) != Some(pilot.as_str()) {
            wrong.push(format!("pilotBuildArtifactId must be {pilot}"));
        }
        if entry.get("pilotReviewDecisionId").and_then(Value::as_str) != Some(decision) {
            wrong.push(format!("pilotReviewDecisionId must be {decision}"));
        }
        match entry.get("appliedDecisionIds").and_then(Value::as_array) {
            None => wrong.push(format!("appliedDecisionIds (spelled exactly so) must be an array of the shared pilot decisions {}", json!(shared))),
            Some(applied) => for id in &shared {
                if !applied.iter().any(|v| v.as_str() == Some(*id)) { wrong.push(format!("appliedDecisionIds is missing shared pilot decision {id}")); }
            },
        }
        if !wrong.is_empty() {
            problems.push(format!(
                "process {id} is not bound to the approved pilot ({})",
                wrong.join(", ")
            ));
            continue;
        }
        if !coverage_models.iter().any(|id| id == model) {
            problems.push(format!(
                "process {id} is not included in the verified process coverage"
            ));
        }
        if !navigation_model_covered(&reachable, &exceptions, model) {
            problems.push(format!("process {id} is not reachable from the navigation root; if it is to stay unreachable, save an artifact with navigationExceptions [{{modelId, reason}}] and record it as review with ims_record_plan_item; JAIne keeps those exceptions in its review evidence"));
        }
        let verified: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM models WHERE run_id=?1 AND model_id=?2 AND verified=1)",
            params![row.run_id, model],
            |r| r.get(0),
        )?;
        if !verified {
            problems.push(format!(
                "process {id} (model {model}) is not verified: record it with ims_record_model"
            ));
        } else if !current_model_review(tx, &row.run_id, model)? {
            problems.push(format!("process {id} (model {model}) has no review after the last write to the repository: run review_process_model on it, then ims_record_model"));
        }
    }
    if !problems.is_empty() {
        return Err(StoreError::Invalid(problems.join("; ")));
    }
    if built.len() != expected.len() {
        return Err(StoreError::Invalid(
            "build evidence contains unregistered or duplicate processes".into(),
        ));
    }
    let mut query = tx.prepare("SELECT m.model_id, m.verified, r.error_count, r.warning_count FROM models m LEFT JOIN model_reviews r ON r.run_id=m.run_id AND r.model_id=m.model_id WHERE m.run_id=?1")?;
    let rows = query.query_map([&row.run_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, bool>(1)?,
            r.get::<_, Option<i64>>(2)?,
            r.get::<_, Option<i64>>(3)?,
        ))
    })?;
    let rows: Vec<(String, bool, Option<i64>, Option<i64>)> = rows.collect::<Result<_, _>>()?;
    let unreachable: Vec<&str> = rows
        .iter()
        .map(|(model, ..)| model.as_str())
        .filter(|model| !navigation_model_covered(&reachable, &exceptions, model))
        .collect();
    if !unreachable.is_empty() {
        return Err(StoreError::Invalid(format!(
            "these models are not reachable from the navigation root: {}. Link each into the navigation, or, if it is to stay unreachable, save an artifact with navigationExceptions [{{modelId, reason}}] for each and record it as review with ims_record_plan_item; JAIne keeps those exceptions in its review evidence",
            unreachable.join(", ")
        )));
    }
    for (model, verified, errors, warnings) in rows {
        if !verified
            || !current_model_review(tx, &row.run_id, &model)?
            || errors.is_none()
            || warnings.is_none()
        {
            return Err(StoreError::Invalid(format!(
                "model {model} needs a current read-back and review"
            )));
        }
        require_translations(tx, row, &model)?;
        let (errors, warnings) = (errors.unwrap(), warnings.unwrap());
        let entries: Vec<_> = reviewed
            .iter()
            .filter(|entry| entry.get("modelId").and_then(Value::as_str) == Some(model.as_str()))
            .collect();
        if entries.len() != 1
            || entries[0].get("errors").and_then(Value::as_i64) != Some(errors)
            || entries[0].get("warnings").and_then(Value::as_i64) != Some(warnings)
            || (errors > 0
                && entries[0]
                    .get("explanation")
                    .and_then(Value::as_str)
                    .is_none_or(|s| s.trim().is_empty()))
        {
            return Err(StoreError::Invalid(format!(
                "review evidence does not account for current findings in model {model}"
            )));
        }
    }
    Ok(())
}

/// One thing a decision needs. `status` is satisfied, stale or missing.
pub(crate) struct Requirement {
    pub(crate) id: String,
    pub(crate) status: &'static str,
    pub(crate) artifact: Option<String>,
}

/// The order the decisions of an IMS run are asked in.
pub(crate) const DECISION_ORDER: [&str; 5] = [
    "preparation_review",
    "pilot_write",
    "pilot_review",
    "build_write",
    "delivery_review",
];

/// What JAIne knows about the pilot from its last review.
pub(crate) struct PilotReview {
    pub(crate) model: String,
    /// Titles declared proper names, the same in every language.
    pub(crate) unchanged: Vec<String>,
    /// Whether nothing has been written since the review.
    pub(crate) current: bool,
    pub(crate) symbols: Vec<String>,
}

fn required_items(purpose: &str) -> Option<&'static [&'static str]> {
    Some(match purpose {
        "" => &[],
        // The pilot is chosen in the preparation: its approval also lets the pilot be built.
        "preparation_review" => &[
            "sources",
            "register",
            "preparation",
            "design",
            "pilot_scope",
        ],
        "pilot_write" => &["design", "pilot_scope"],
        "pilot_review" => &["repository_setup", "pilot_build"],
        "build_write" => &["pilot_approval"],
        "delivery_review" => &["build", "review", "delivery"],
        _ => return None,
    })
}

fn validate_plan_decision(
    tx: &Transaction,
    row: &Row,
    request: &DecisionRequest,
    purpose: Option<&str>,
) -> Result<(), StoreError> {
    let purpose = purpose.unwrap_or("");
    let writes = !request.classes.is_empty();
    if writes && !matches!(purpose, "pilot_write" | "build_write") {
        return Err(StoreError::Invalid(
            "a write decision needs purpose pilot_write or build_write".into(),
        ));
    }
    if !writes && matches!(purpose, "pilot_write" | "build_write") {
        return Err(StoreError::Invalid(
            "a write decision needs write classes".into(),
        ));
    }
    let existing_pilot: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pilot_scope WHERE run_id=?1 AND model_id IS NOT NULL)",
        [&row.run_id],
        |r| r.get(0),
    )?;
    if existing_pilot
        && request.repository_id.is_some()
        && row.repository_id.as_ref() != request.repository_id.as_ref()
    {
        return Err(StoreError::Invalid("the existing pilot belongs to a different repository; start a new run for another target".into()));
    }
    if purpose == "preparation_review" {
        coverage::check(tx, &row.run_id)?;
    }
    let required = required_items(purpose)
        .ok_or_else(|| StoreError::Invalid("unknown decision purpose".into()))?;
    for id in required {
        let artifact = current_evidence(tx, row, id)?;
        if !request.evidence.contains(&artifact) {
            return Err(StoreError::Invalid(format!(
                "decision must reference current evidence for {id}"
            )));
        }
    }
    if purpose == "pilot_write" && !approved_evidence(tx, row, "preparation_review", "preparation")?
    {
        return Err(StoreError::Invalid(
            "preparation must be approved before pilot writing".into(),
        ));
    }
    if purpose == "build_write" && !approved_evidence(tx, row, "pilot_review", "pilot_build")? {
        return Err(StoreError::Invalid(
            "the current pilot must be approved before building the remaining processes".into(),
        ));
    }
    if purpose == "build_write" {
        validate_pilot_decisions(tx, row)?;
    }
    if purpose == "delivery_review" {
        validate_pilot_decisions(tx, row)?;
        validate_delivery_coverage(tx, row)?;
    }
    if purpose == "pilot_review" {
        let (total, verified): (i64, i64) = tx.query_row(
            "SELECT COUNT(*), COALESCE(SUM(verified), 0) FROM models WHERE run_id = ?1",
            [&row.run_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let build_started = approval::build_started(tx, row)?;
        if row.forked_from.is_none() && !build_started && (total != 1 || verified != 1) {
            return Err(StoreError::Invalid("pilot review requires one verified pilot model: run review_process_model on the pilot, which registers it".into()));
        }
        let model: Option<String> = tx
            .query_row(
                "SELECT model_id FROM pilot_scope WHERE run_id=?1",
                [&row.run_id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        let Some(model) = model else {
            return Err(StoreError::Invalid(
                "the pilot model has not been bound to its creation".into(),
            ));
        };
        let recorded: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM models WHERE run_id=?1 AND model_id=?2 AND verified=1)",
            params![row.run_id, model],
            |r| r.get(0),
        )?;
        if !recorded {
            return Err(StoreError::Invalid(
                "the created pilot model must be read back and verified".into(),
            ));
        }
        if !current_model_review(tx, &row.run_id, &model)? {
            return Err(StoreError::Invalid(
                "the pilot model needs a current modelM8 review".into(),
            ));
        }
        let errors: i64 = tx
            .query_row(
                "SELECT COALESCE(error_count,0) FROM model_reviews WHERE run_id=?1 AND model_id=?2",
                params![row.run_id, model],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0);
        if errors > 0 && !build_started {
            return Err(StoreError::Invalid(format!(
                "the pilot model has {errors} review error(s). Correct them; a pilot is not presented with errors. Every activity needs a business object as its result: steps without one belong to a routine, so raise the level and model less detailed, or choose another pilot process"
            )));
        }
        require_translations(tx, row, &model)?;
        let artifact = current_evidence(tx, row, "pilot_build")?;
        let content: String = tx.query_row(
            "SELECT content FROM artifacts WHERE run_id=?1 AND artifact_id=?2",
            params![row.run_id, artifact],
            |r| r.get(0),
        )?;
        // JAIne knows which model the pilot is; only evidence that names another one is wrong.
        let value: Value = serde_json::from_str(&content).unwrap_or_default();
        if value
            .get("pilotModelId")
            .is_some_and(|named| named.as_str() != Some(model.as_str()))
        {
            return Err(StoreError::Invalid(
                "pilot evidence does not identify the created model".into(),
            ));
        }
    }
    Ok(())
}

fn validate_forked_pilot(
    tx: &Transaction,
    row: &Row,
    purpose: Option<&str>,
) -> Result<(), StoreError> {
    if row.forked_from.is_some() && purpose == Some("build_write") {
        let model: Option<String> = tx
            .query_row(
                "SELECT model_id FROM pilot_scope WHERE run_id=?1",
                [&row.run_id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        let Some(model) = model else {
            return Err(StoreError::Invalid(
                "the inherited pilot is not available".into(),
            ));
        };
        let verified: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM models WHERE run_id=?1 AND model_id=?2 AND verified=1)",
            params![row.run_id, model],
            |r| r.get(0),
        )?;
        if !verified || !current_model_review(tx, &row.run_id, &model)? {
            return Err(StoreError::Invalid(
                "read back and review the inherited pilot before requesting build access".into(),
            ));
        }
    }
    Ok(())
}

const WORK_NOTES: &str = "work-notes";

fn plan_items(tx: &Transaction, row: &Row) -> Result<Vec<PlanItem>, StoreError> {
    if !matches!(
        row.instruction_version.as_str(),
        "ims-plan-v2" | "ims-plan-v3"
    ) {
        return Ok(Vec::new());
    }
    let mut items = Vec::with_capacity(PLAN_ITEMS.len());
    for (id, label) in PLAN_ITEMS {
        let evidence: Option<(String, i64, i64, String)> = tx.query_row(
            "SELECT a.artifact_id, a.version, (SELECT MAX(b.version) FROM artifacts b WHERE b.run_id=a.run_id AND b.name=a.name), a.name
             FROM plan_evidence p JOIN artifacts a ON a.run_id=p.run_id AND a.artifact_id=p.artifact_id
             WHERE p.run_id=?1 AND p.item_id=?2",
            params![row.run_id, id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        ).optional()?;
        let (status, artifact_id, artifact_version) = match evidence {
            // The work notes are kept up to date by the agent all through the run; a newer
            // version of them says nothing about the evidence they were recorded as.
            Some((artifact_id, version, latest, name)) => (
                if version == latest || name == WORK_NOTES {
                    "done"
                } else {
                    "stale"
                },
                Some(artifact_id),
                Some(version),
            ),
            None => ("open", None, None),
        };
        items.push(PlanItem {
            id: (*id).into(),
            label: (*label).into(),
            status: status.into(),
            artifact_id,
            artifact_version,
        });
    }
    Ok(items)
}

/// Where the run is among its four phases, from the decisions the user has made.
fn phases(tx: &Transaction, row: &Row) -> Result<Vec<PhaseView>, StoreError> {
    if row.instruction_version != "ims-plan-v3" {
        return Ok(Vec::new());
    }
    let mut query = tx.prepare("SELECT json_extract(request,'$.purpose'), status, requested_at, resolved_at FROM decisions WHERE run_id=?1 ORDER BY rowid")?;
    let decisions: Vec<(Option<String>, String, i64, Option<i64>)> = query
        .query_map([&row.run_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<Result<_, _>>()?;
    let approved = |purpose: &str| {
        decisions
            .iter()
            .filter(|d| d.0.as_deref() == Some(purpose) && d.1 == "approved")
            .map(|d| d.3)
            .next_back()
    };
    let asked = |purpose: &str| {
        decisions
            .iter()
            .filter(|d| d.0.as_deref() == Some(purpose))
            .map(|d| d.2)
            .next_back()
    };
    let completed = row.state == RunState::Completed;
    let delivery_asked = asked("delivery_review");
    // (id, done, time to show). The preparation is done when the pilot may be built: its yes
    // grants that, and in an older run the pilot was asked about on its own.
    let steps: [(&str, bool, Option<i64>); 4] = [
        (
            "preparation",
            approved("preparation_review").is_some() && approved("pilot_write").is_some(),
            approved("pilot_write").flatten(),
        ),
        (
            "pilot_review",
            approved("pilot_review").is_some(),
            approved("pilot_review").flatten(),
        ),
        (
            "build",
            delivery_asked.is_some() || completed,
            if delivery_asked.is_some() {
                delivery_asked
            } else {
                approved("build_write").flatten()
            },
        ),
        (
            "delivery",
            completed || approved("delivery_review").is_some(),
            approved("delivery_review").flatten(),
        ),
    ];
    let mut current_taken = false;
    Ok(steps
        .iter()
        .map(|(id, done, at)| {
            let status = if *done {
                "done"
            } else if !current_taken {
                current_taken = true;
                "current"
            } else {
                "waiting"
            };
            PhaseView {
                id: (*id).into(),
                status: status.into(),
                at: if status == "waiting" { None } else { *at },
            }
        })
        .collect())
}

fn work_entries(tx: &Transaction, row: &Row) -> Result<Vec<WorkEntry>, StoreError> {
    let mut query = tx.prepare(
        "SELECT item_id, kind, name, status FROM work_items WHERE run_id=?1 ORDER BY position",
    )?;
    Ok(query
        .query_map([&row.run_id], |r| {
            Ok(WorkEntry {
                id: r.get(0)?,
                kind: r.get(1)?,
                name: r.get(2)?,
                status: r.get(3)?,
            })
        })?
        .collect::<Result<_, _>>()?)
}

fn active_inference(tx: &Transaction, row: &Row) -> Result<Option<Value>, StoreError> {
    if !matches!(row.state, RunState::Running | RunState::Reconciling) {
        return Ok(None);
    }
    let latest: Option<(String, String)> = tx
        .query_row(
            "SELECT kind,data FROM events WHERE run_id=?1 AND kind IN
         ('provider.waiting','provider.activity','provider.finished') ORDER BY seq DESC LIMIT 1",
            [&row.run_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((kind, data)) = latest else {
        return Ok(None);
    };
    if kind == "provider.finished" {
        return Ok(None);
    }
    let mut data: Value =
        serde_json::from_str(&data).map_err(|error| StoreError::Storage(error.to_string()))?;
    if data["epoch"].as_i64() != Some(row.worker_epoch) {
        return Ok(None);
    }
    if kind == "provider.waiting" {
        data["state"] = json!("waiting");
    }
    Ok(Some(data))
}

fn close_inference(
    tx: &Transaction,
    row: &Row,
    outcome: &str,
    message: &str,
) -> Result<Vec<NewEvent>, StoreError> {
    Ok(active_inference(tx, row)?
        .into_iter()
        .map(|mut data| {
            data["outcome"] = json!(outcome);
            ev("provider.finished", Level::Info, message, data)
        })
        .collect())
}

fn reserved_by(tx: &Transaction, repository_id: &str) -> Result<Option<String>, StoreError> {
    Ok(tx
        .query_row(
            "SELECT run_id FROM reservations WHERE repository_id = ?1",
            [repository_id],
            |r| r.get(0),
        )
        .optional()?)
}

fn reserve(tx: &Transaction, row: &Row, repository_id: &str) -> Result<(), StoreError> {
    match reserved_by(tx, repository_id)? {
        Some(other) if other != row.run_id => Err(StoreError::Reserved(other)),
        Some(_) => Ok(()),
        None => {
            tx.execute(
                "INSERT INTO reservations (repository_id, run_id, at) VALUES (?1,?2,?3)",
                params![repository_id, row.run_id, now_ms()],
            )?;
            Ok(())
        }
    }
}

fn release(tx: &Transaction, run_id: &str) -> Result<(), StoreError> {
    tx.execute("DELETE FROM reservations WHERE run_id = ?1", [run_id])?;
    Ok(())
}

fn confirm_stop(tx: &Transaction, row: &mut Row) -> Result<Vec<NewEvent>, StoreError> {
    let unknown = unresolved_count(tx, &row.run_id)?;
    let requested = row.stop_info.as_ref().map_or(now_ms(), |s| s.requested_at);
    row.state = RunState::Stopped;
    row.stop_info = Some(StopInfo {
        requested_at: requested,
        confirmed_at: Some(now_ms()),
        unknown_writes: unknown,
    });
    if unknown == 0 {
        release(tx, &row.run_id)?;
    }
    Ok(vec![ev(
        "stop.confirmed",
        Level::Info,
        if unknown == 0 {
            "Körningen stoppades".to_owned()
        } else {
            format!("Stoppad. {unknown} oklara ändringar kontrolleras vid Fortsätt.")
        },
        json!({"unknownWrites": unknown}),
    )])
}

// ---- commands ------------------------------------------------------------------------

fn stop(tx: &Transaction, row: &mut Row) -> Result<Vec<NewEvent>, StoreError> {
    match row.state {
        RunState::Queued
        | RunState::Running
        | RunState::WaitingForDecision
        | RunState::Reconciling => {}
        RunState::Stopping | RunState::Stopped => {
            return Err(StoreError::Invalid(
                "the run is already stopping or stopped".into(),
            ));
        }
        RunState::Blocked | RunState::Completed => {
            return Err(StoreError::Invalid(format!(
                "a {} run cannot be stopped",
                row.state.as_str()
            )));
        }
    }
    let in_flight: i64 = tx.query_row(
        "SELECT COUNT(*) FROM operations WHERE run_id = ?1 AND state = 'intent'",
        [&row.run_id],
        |r| r.get(0),
    )?;
    let mut events = close_inference(tx, row, "cancelled", "Väntan på AI-modellen avbröts.")?;
    // The old worker can never reach the gate again, even if it is still alive.
    row.worker_epoch += 1;
    let requested = now_ms();
    events.push(ev(
        "stop.requested",
        Level::Info,
        "Stopp begärt",
        json!({"inFlight": in_flight}),
    ));
    if in_flight > 0 {
        row.state = RunState::Stopping;
        row.stop_info = Some(StopInfo {
            requested_at: requested,
            confirmed_at: None,
            unknown_writes: 0,
        });
    } else {
        row.stop_info = Some(StopInfo {
            requested_at: requested,
            confirmed_at: None,
            unknown_writes: 0,
        });
        // A pending decision stays answerable after resume; it is not discarded.
        events.extend(confirm_stop(tx, row)?);
    }
    Ok(events)
}

fn resume(tx: &Transaction, row: &mut Row) -> Result<Vec<NewEvent>, StoreError> {
    if !matches!(row.state, RunState::Stopped | RunState::Blocked) {
        return Err(StoreError::Invalid(format!(
            "a {} run cannot be resumed",
            row.state.as_str()
        )));
    }
    if let Some(repo) = row.repository_id.clone() {
        reserve(tx, row, &repo)?;
    }
    row.worker_epoch += 1;
    row.state = RunState::Reconciling;
    row.stop_info = None;
    let mut events = Vec::new();
    approval::retire_duplicate(tx, row, &mut events)?;
    approval::record(tx, row, &mut events)?;
    grant_build(tx, row, &mut events)?;
    let unresolved = unresolved_count(tx, &row.run_id)?;
    events.push(ev(
        "resume.requested",
        Level::Info,
        "Fortsätter.",
        json!({"unresolvedWrites": unresolved}),
    ));
    Ok(events)
}

fn pending<'a>(row: &'a Row, decision_id: Option<&str>) -> Result<&'a PendingDecision, StoreError> {
    let decision = row
        .pending_decision
        .as_ref()
        .filter(|_| row.state == RunState::WaitingForDecision)
        .ok_or_else(|| StoreError::Invalid("there is no decision to answer".into()))?;
    match decision_id {
        Some(id) if id == decision.decision_id => Ok(decision),
        _ => Err(StoreError::Stale),
    }
}

impl PendingDecision {
    fn as_request(&self) -> DecisionRequest {
        DecisionRequest {
            title: self.title.clone(),
            summary: self.summary.clone(),
            evidence: self.evidence.clone(),
            repository_id: self.repository_id.clone(),
            classes: self.classes.clone(),
            area: self.area.clone(),
            new_repository: self.new_repository.clone(),
            languages: self.languages.clone(),
            options: self.options.clone(),
        }
    }

    /// A question that asks for nothing JAIne grants: no purpose, no permission, no
    /// repository other than the run's, no new repository and no change of the work list.
    /// Its answer leaves the mandate as it is.
    fn asks_nothing(&self, row: &Row) -> bool {
        row.instruction_version == "ims-plan-v3"
            && self.purpose.is_none()
            && self.classes.is_empty()
            && self.new_repository.is_none()
            && self.kind_change.is_none()
            && self
                .repository_id
                .as_ref()
                .is_none_or(|repo| row.repository_id.as_ref() == Some(repo))
    }

    /// Whether the user would read the same question again: everything they see and
    /// everything an approval grants is unchanged.
    fn same_question(&self, other: &PendingDecision) -> bool {
        self.purpose == other.purpose
            && self.title == other.title
            && self.summary == other.summary
            && self.options == other.options
            && self.evidence == other.evidence
            && self.repository_id == other.repository_id
            && self.classes == other.classes
            && self.area == other.area
            && self.new_repository == other.new_repository
            && self.kind_change == other.kind_change
    }
}

/// A comment the user gave instead of a yes, and what has come of it.
pub(crate) struct UserComment {
    pub(crate) note: String,
    /// Something was changed in 2c8 after it.
    pub(crate) written: bool,
    /// The agent has been told that nothing was.
    pub(crate) told: bool,
    /// Why it was not carried out, in the agent's words.
    reason: String,
}

impl UserComment {
    /// What the user reads first when the comment was not carried out.
    fn line(&self) -> Option<String> {
        let reason = clip(self.reason.trim(), 400);
        match (self.written, reason.is_empty()) {
            (true, true) => None,
            (true, false) => Some(format!("**Din kommentar är inte helt genomförd.** {reason}")),
            (false, true) => Some(
                "**Din kommentar är inte genomförd.** Inget har ändrats i 2c8 sedan du skrev den, och ingen orsak angavs.".into(),
            ),
            (false, false) => Some(format!(
                "**Din kommentar är inte genomförd.** Inget har ändrats i 2c8 sedan du skrev den. {reason}"
            )),
        }
    }
}

fn unmet_comment(
    tx: &Transaction,
    run_id: &str,
    purpose: &str,
) -> Result<Option<UserComment>, StoreError> {
    let Some((decision, note)) = changes_requested_last(tx, run_id)? else {
        return Ok(None);
    };
    if decision.purpose.as_deref() != Some(purpose) || note.trim().is_empty() {
        return Ok(None);
    }
    let at: i64 = tx.query_row(
        "SELECT resolved_at FROM decisions WHERE decision_id=?1",
        [&decision.decision_id],
        |r| r.get(0),
    )?;
    let written = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM operations WHERE run_id=?1 AND intent_at>=?2 AND state IN ('succeeded','reconciledApplied'))",
        params![run_id, at],
        |r| r.get(0),
    )?;
    let said: Option<String> = tx
        .query_row(
            "SELECT COALESCE(json_extract(data,'$.reason'),'') FROM events
             WHERE run_id=?1 AND kind='comment.unmet' AND at>=?2 ORDER BY seq DESC LIMIT 1",
            params![run_id, at],
            |r| r.get(0),
        )
        .optional()?;
    Ok(Some(UserComment {
        note,
        written,
        told: said.is_some(),
        reason: said.unwrap_or_default(),
    }))
}

/// The decision resolved last, with the user's note, when the user asked for changes to it.
fn changes_requested_last(
    tx: &Transaction,
    run_id: &str,
) -> Result<Option<(PendingDecision, String)>, StoreError> {
    let last: Option<(String, String, String)> = tx
        .query_row(
            "SELECT request, status, COALESCE(note, '') FROM decisions
             WHERE run_id=?1 AND status NOT IN ('pending','superseded')
             ORDER BY resolved_at DESC, rowid DESC LIMIT 1",
            [run_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    Ok(last
        .filter(|(_, status, _)| status == "changesRequested")
        .and_then(|(request, _, note)| {
            serde_json::from_str::<PendingDecision>(&request)
                .ok()
                .map(|decision| (decision, note))
        }))
}

fn approve(
    tx: &Transaction,
    row: &mut Row,
    decision_id: Option<&str>,
    note: Option<&str>,
) -> Result<Vec<NewEvent>, StoreError> {
    let decision = pending(row, decision_id)?.clone();
    // Before the run's repository can change below.
    let asks_nothing = decision.asks_nothing(row);
    check_target(
        tx,
        row,
        decision.repository_id.as_deref(),
        decision.repository_name.as_deref(),
        decision.new_repository.as_ref(),
        decision.purpose.as_deref(),
    )?;
    if row.instruction_version == "ims-plan-v3" {
        let request = decision.as_request();
        validate_plan_decision(tx, row, &request, decision.purpose.as_deref())?;
        approval::check_transition(tx, row, &request, decision.purpose.as_deref())?;
        validate_forked_pilot(tx, row, decision.purpose.as_deref())?;
        // The preparation that names the pilot settles it as the pilot write would.
        if decision.purpose.as_deref() == Some("pilot_write")
            || (decision.purpose.as_deref() == Some("preparation_review")
                && decision.pilot_title.is_some())
        {
            let title = pilot_title(tx, row)?;
            if decision.pilot_title.as_deref() != Some(title.as_str()) {
                return Err(StoreError::Stale);
            }
            let previous: Option<(String, Option<String>)> = tx
                .query_row(
                    "SELECT title, create_op FROM pilot_scope WHERE run_id = ?1",
                    [&row.run_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if previous
                .as_ref()
                .is_some_and(|(old, op)| old != &title && op.is_some())
            {
                return Err(StoreError::Invalid(
                    "a created pilot cannot be replaced in the same run".into(),
                ));
            }
            tx.execute("INSERT INTO pilot_scope(run_id, title) VALUES (?1, ?2) ON CONFLICT(run_id) DO UPDATE SET title=excluded.title", params![row.run_id, title])?;
        }
    }
    // What is approved here holds for the rest of the run.
    let approved = match &decision.new_repository {
        Some(new) if decision.languages.is_empty() => std::iter::once(new.primary_locale.clone())
            .chain(new.secondary_locale.clone())
            .collect(),
        _ => decision.languages.clone(),
    };
    let decided = decided_languages(tx, &row.run_id)?;
    if !approved.is_empty() {
        if !decided.is_empty() && !super::languages::same(&decided, &approved) {
            return Err(StoreError::Invalid(format!(
                "the languages of this run are decided and cannot change: {}",
                decided.join(", ")
            )));
        }
        tx.execute(
            "INSERT OR IGNORE INTO run_languages (run_id, languages) VALUES (?1,?2)",
            params![row.run_id, json_text(&approved)],
        )?;
    }
    if let Some(new) = &decision.new_repository {
        tx.execute(
            "INSERT INTO provisions (run_id, request, sent) VALUES (?1,?2,0)
             ON CONFLICT(run_id) DO UPDATE SET request=excluded.request, sent=0",
            params![row.run_id, json_text(new)],
        )?;
    }
    if let Some(repo) = &decision.repository_id {
        if row.repository_id.as_deref().is_some_and(|old| old != repo)
            && unresolved_count(tx, &row.run_id)? > 0
        {
            return Err(StoreError::Invalid(
                "unresolved writes must be reconciled before changing repository".into(),
            ));
        }
        reserve(tx, row, repo)?;
        if row.repository_id.as_deref().is_some_and(|old| old != repo) {
            tx.execute(
                "DELETE FROM reservations WHERE run_id=?1 AND repository_id<>?2",
                params![row.run_id, repo],
            )?;
        }
        row.repository_id = Some(repo.clone());
    }
    if let Some(change) = &decision.kind_change {
        work::apply_kind_change(tx, &row.run_id, change)?;
    }
    // A change of kind or a plain question asks for no permission, so it takes none away either.
    row.mandate = match (&decision.repository_id, decision.classes.is_empty()) {
        _ if decision.kind_change.is_some() || asks_nothing => row.mandate.take(),
        (Some(repo), false) => Some(Mandate {
            decision_id: decision.decision_id.clone(),
            repository_id: repo.clone(),
            classes: with_lock(&decision.classes),
            area: decision.area.clone(),
            revision_only: false,
        }),
        _ => None,
    };
    // Approving is the first button. With labels of their own, the agent is told which it was.
    let note = match decision.options.first() {
        Some(chosen) if decision.options.len() >= 2 => {
            let mut said = format!("Jag väljer: {}. {}", chosen.label, chosen.consequence);
            if let Some(note) = note.filter(|note| !note.trim().is_empty()) {
                said = format!("{} {note}", said.trim_end());
            }
            Some(said.trim_end().to_owned())
        }
        _ => note.map(str::to_owned),
    };
    tx.execute(
        "UPDATE decisions SET status='approved', note=?2, resolved_at=?3 WHERE decision_id=?1",
        params![decision.decision_id, note, now_ms()],
    )?;
    if row.instruction_version == "ims-plan-v3"
        && decision.purpose.as_deref() == Some("delivery_review")
    {
        let seq: i64 = tx.query_row("SELECT COALESCE(MAX(seq),0) FROM operations WHERE run_id=?1 AND class!='lock' AND (state IN ('succeeded','reconciledApplied') OR json_extract(evidence,'$.mayBePartial')=1)", [&row.run_id], |r| r.get(0))?;
        tx.execute("INSERT INTO delivery_approvals(run_id,decision_id,write_seq) VALUES (?1,?2,?3) ON CONFLICT(run_id) DO UPDATE SET decision_id=excluded.decision_id,write_seq=excluded.write_seq", params![row.run_id, decision.decision_id, seq])?;
        row.step = Some("Avslutar körningen".to_owned());
    }
    row.pending_decision = None;
    row.state = RunState::Running;
    row.worker_epoch += 1;
    let mut events = vec![ev(
        "decision.approved",
        Level::Info,
        decision.title.clone(),
        json!({"decisionId": decision.decision_id, "classes": decision.classes, "repositoryId": decision.repository_id}),
    )];
    // The pilot may be built from the preparation's yes once the run has its repository; a
    // repository still to be created gets the mandate when JAIne has made it.
    if row.instruction_version == "ims-plan-v3"
        && decision.purpose.as_deref() == Some("preparation_review")
        && decision.pilot_title.is_some()
        && decision.new_repository.is_none()
        && let Some(repository) = row.repository_id.clone()
    {
        grant_pilot(tx, row, &decision, &repository, &mut events)?;
    }
    if decision.purpose.as_deref() == Some("pilot_review") {
        // A previous record identifies a different decision. Preserve its artifact
        // in history, but never use it as evidence of the new approval.
        tx.execute(
            "DELETE FROM plan_evidence WHERE run_id=?1 AND item_id='pilot_approval'",
            [&row.run_id],
        )?;
        approval::record(tx, row, &mut events)?;
        grant_build(tx, row, &mut events)?;
    }
    Ok(events)
}

fn request_changes(
    tx: &Transaction,
    row: &mut Row,
    decision_id: Option<&str>,
    note: Option<&str>,
) -> Result<Vec<NewEvent>, StoreError> {
    let decision = pending(row, decision_id)?.clone();
    if note.is_none_or(|n| n.trim().is_empty()) {
        return Err(StoreError::Invalid(
            "requestChanges needs a note describing the change".into(),
        ));
    }
    // A request for changes never grants a new repository or new permissions.
    // An existing approval may only be narrowed to revision of its own repository. A new
    // question about the repository the run already has permission for, such as a layout
    // choice during the build, takes nothing away: the answer is no, the permission stays.
    let same_repository = decision.repository_id.is_some()
        && row.mandate.as_ref().map(|mandate| &mandate.repository_id)
            == decision.repository_id.as_ref();
    if decision.kind_change.is_none()
        && !decision.asks_nothing(row)
        && !same_repository
        && (row.instruction_version != "ims-plan-v3"
            || decision.purpose.as_deref() != Some("pilot_review"))
    {
        row.mandate = row.mandate.take().map(|mut mandate| {
            mandate
                .classes
                .retain(|class| matches!(class, ToolClass::Modify | ToolClass::Lock));
            mandate.revision_only = true;
            mandate
        });
    }
    tx.execute(
        "UPDATE decisions SET status='changesRequested', note=?2, resolved_at=?3 WHERE decision_id=?1",
        params![decision.decision_id, note, now_ms()],
    )?;
    row.pending_decision = None;
    row.state = RunState::Running;
    row.worker_epoch += 1;
    Ok(vec![ev(
        "decision.changesRequested",
        Level::Info,
        decision.title,
        json!({"decisionId": decision.decision_id}),
    )])
}

fn remap_checkpoint_ids(value: &mut Value, mapping: &std::collections::HashMap<String, String>) {
    match value {
        Value::String(text) => {
            if let Some(replacement) = mapping.get(text) {
                *text = replacement.clone();
            }
        }
        Value::Array(values) => values
            .iter_mut()
            .for_each(|value| remap_checkpoint_ids(value, mapping)),
        Value::Object(values) => values
            .values_mut()
            .for_each(|value| remap_checkpoint_ids(value, mapping)),
        _ => {}
    }
}

fn copy_plan_checkpoint(
    tx: &Transaction,
    source: &Row,
    fresh: &mut Row,
    checkpoint_id: &str,
    snapshot: &Value,
    now: i64,
) -> Result<(usize, Vec<NewEvent>), StoreError> {
    let artifacts = snapshot
        .get("artifacts")
        .and_then(Value::as_array)
        .ok_or_else(|| StoreError::Invalid("checkpoint artifacts are missing".into()))?;
    let decisions = snapshot
        .get("decisions")
        .and_then(Value::as_array)
        .ok_or_else(|| StoreError::Invalid("checkpoint decisions are missing".into()))?;
    let items = snapshot
        .get("planItems")
        .and_then(Value::as_array)
        .ok_or_else(|| StoreError::Invalid("checkpoint plan evidence is missing".into()))?;
    let mut mapping = std::collections::HashMap::new();
    for entry in artifacts.iter().chain(decisions) {
        let id = entry
            .get("artifactId")
            .or_else(|| entry.get("decisionId"))
            .and_then(Value::as_str)
            .ok_or_else(|| StoreError::Invalid("invalid checkpoint reference".into()))?;
        mapping.insert(id.to_owned(), Uuid::new_v4().to_string());
    }
    for entry in artifacts {
        let id = entry["artifactId"]
            .as_str()
            .ok_or_else(|| StoreError::Invalid("invalid artifact reference".into()))?;
        let (name, kind, version, content, refs): (String, String, i64, String, String) = tx.query_row(
            "SELECT name,kind,version,content,source_refs FROM artifacts WHERE run_id=?1 AND artifact_id=?2",
            params![source.run_id, id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        )?;
        let content = match serde_json::from_str::<Value>(&content) {
            Ok(mut value) => {
                remap_checkpoint_ids(&mut value, &mapping);
                value.to_string()
            }
            Err(_) => content,
        };
        tx.execute("INSERT INTO artifacts(artifact_id,run_id,name,kind,version,content,source_refs,at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![mapping[id], fresh.run_id, name, kind, version, content, refs, now])?;
    }
    for entry in decisions {
        let id = entry["decisionId"]
            .as_str()
            .ok_or_else(|| StoreError::Invalid("invalid decision reference".into()))?;
        let (request, status, note, requested_at, resolved_at): (String, String, Option<String>, i64, Option<i64>) = tx.query_row(
            "SELECT request,status,note,requested_at,resolved_at FROM decisions WHERE run_id=?1 AND decision_id=?2",
            params![source.run_id, id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))
        )?;
        if entry["status"].as_str() != Some(status.as_str()) {
            return Err(StoreError::Invalid("checkpoint decision changed".into()));
        }
        let mut request: Value = serde_json::from_str(&request)
            .map_err(|_| StoreError::Invalid("invalid checkpoint decision".into()))?;
        remap_checkpoint_ids(&mut request, &mapping);
        let evidence_revision = request["evidenceRevision"]
            .as_i64()
            .ok_or_else(|| StoreError::Invalid("invalid decision revision".into()))?;
        tx.execute("INSERT INTO decisions(decision_id,run_id,request,evidence_revision,status,note,requested_at,resolved_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![mapping[id], fresh.run_id, request.to_string(), evidence_revision, status, note, requested_at, resolved_at])?;
    }
    for entry in items {
        if entry["status"].as_str() != Some("done") {
            continue;
        }
        let item = entry["id"]
            .as_str()
            .ok_or_else(|| StoreError::Invalid("invalid plan item".into()))?;
        let artifact = entry["artifactId"]
            .as_str()
            .and_then(|id| mapping.get(id))
            .ok_or_else(|| StoreError::Invalid("missing plan evidence".into()))?;
        tx.execute(
            "INSERT INTO plan_evidence(run_id,item_id,artifact_id) VALUES (?1,?2,?3)",
            params![fresh.run_id, item, artifact],
        )?;
    }
    for model in snapshot["models"].as_array().into_iter().flatten() {
        let id = model["modelId"]
            .as_str()
            .ok_or_else(|| StoreError::Invalid("invalid checkpoint model".into()))?;
        let title = model["title"]
            .as_str()
            .ok_or_else(|| StoreError::Invalid("invalid checkpoint model title".into()))?;
        tx.execute(
            "INSERT INTO models(run_id,model_id,title,verified) VALUES (?1,?2,?3,0)",
            params![fresh.run_id, id, title],
        )?;
    }
    let original_pilot: Option<(Option<String>, Option<String>)> = tx
        .query_row(
            "SELECT create_op, model_id FROM pilot_scope WHERE run_id=?1",
            [&source.run_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let pilot = snapshot.get("pilotScope").filter(|value| !value.is_null());
    let snapshot_model = pilot.and_then(|value| value["modelId"].as_str());
    if original_pilot
        .as_ref()
        .is_some_and(|(op, model)| op.is_some() && model.is_none())
    {
        return Err(StoreError::Invalid(
            "pilot creation must be reconciled before forking".into(),
        ));
    }
    if original_pilot
        .and_then(|(_, model)| model)
        .as_deref()
        .is_some_and(|id| Some(id) != snapshot_model)
    {
        return Err(StoreError::Invalid(
            "checkpoint predates a created pilot; select a later checkpoint".into(),
        ));
    }
    if let Some(pilot) = pilot {
        let title = pilot["title"]
            .as_str()
            .ok_or_else(|| StoreError::Invalid("invalid checkpoint pilot".into()))?;
        if !pilot["createOp"].is_null() && snapshot_model.is_none() {
            return Err(StoreError::Invalid(
                "pilot creation must be reconciled before forking".into(),
            ));
        }
        fresh.repository_id = snapshot["repositoryId"].as_str().map(str::to_owned);
        if fresh.repository_id.is_none() {
            return Err(StoreError::Invalid(
                "checkpoint pilot repository is missing".into(),
            ));
        }
        let origin = snapshot_model.map(|_| format!("checkpoint:{checkpoint_id}"));
        tx.execute(
            "INSERT INTO pilot_scope(run_id,title,create_op,model_id) VALUES (?1,?2,?3,?4)",
            params![fresh.run_id, title, origin, snapshot_model],
        )?;
    }
    let last_message = snapshot["lastMessageSeq"]
        .as_i64()
        .ok_or_else(|| StoreError::Invalid("checkpoint message position is missing".into()))?;
    let messages: Vec<(i64, String, i64)> = tx
        .prepare("SELECT seq,text,at FROM run_messages WHERE run_id=?1 AND seq<=?2 ORDER BY seq")?
        .query_map(params![source.run_id, last_message], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<Result<_, _>>()?;
    let mut events = Vec::new();
    for (seq, text, at) in messages {
        tx.execute("INSERT INTO run_messages(run_id,seq,idem_key,text,at,delivered) VALUES (?1,?2,?3,?4,?5,1)", params![fresh.run_id,seq,Uuid::new_v4().to_string(),text,at])?;
        events.push(ev(
            "user.message",
            Level::Info,
            clip(&text, MAX_EVENT_MESSAGE),
            json!({"messageSeq":seq,"inherited":true}),
        ));
    }
    Ok((artifacts.len(), events))
}

fn fork(
    tx: &Transaction,
    row: &mut Row,
    checkpoint_id: Option<&str>,
) -> Result<String, StoreError> {
    let checkpoint_id =
        checkpoint_id.ok_or_else(|| StoreError::Invalid("checkpointId is required".into()))?;
    let (manifest, instruction, label): (String, String, String) = tx
        .query_row(
            "SELECT manifest_id, instruction_version, label FROM checkpoints WHERE checkpoint_id = ?1 AND run_id = ?2",
            params![checkpoint_id, row.run_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .ok_or_else(|| StoreError::Invalid("unknown checkpoint".into()))?;
    let now = now_ms();
    let mut fresh = Row {
        run_id: Uuid::new_v4().to_string(),
        project_id: row.project_id.clone(),
        state: RunState::Queued,
        revision: 0,
        event_seq: 0,
        step: None,
        instruction_version: instruction.clone(),
        source_manifest_id: manifest.clone(),
        agent: row.agent.clone(),
        repository_id: None,
        pending_decision: None,
        mandate: None,
        last_checkpoint: None,
        stop_info: None,
        forked_from: Some(ForkedFrom {
            run_id: row.run_id.clone(),
            checkpoint_id: checkpoint_id.to_owned(),
        }),
        worker_epoch: 0,
        created_at: now,
        updated_at: now,
    };
    tx.execute(
        "INSERT INTO runs (run_id, project_id, state, revision, event_seq, instruction_version,
           source_manifest_id, forked_from, agent, worker_epoch, created_at, updated_at)
         VALUES (?1,?2,'queued',0,0,?3,?4,?5,?7,0,?6,?6)",
        params![
            fresh.run_id,
            fresh.project_id,
            instruction,
            manifest,
            json_text(fresh.forked_from.as_ref().expect("set above")),
            now,
            json_text(&fresh.agent)
        ],
    )?;
    tx.execute("INSERT INTO new_repository_targets(run_id,name) SELECT ?1,name FROM new_repository_targets WHERE run_id=?2", params![fresh.run_id,row.run_id])?;
    tx.execute("INSERT INTO run_languages (run_id, languages) SELECT ?1, languages FROM run_languages WHERE run_id=?2", params![fresh.run_id, row.run_id])?;
    // What was read and found holds for the same sources.
    if manifest == row.source_manifest_id {
        tx.execute("INSERT INTO inventory_manifest(run_id,source_id,name,status,excluded_reason) SELECT ?1,source_id,name,status,excluded_reason FROM inventory_manifest WHERE run_id=?2 ORDER BY rowid",params![fresh.run_id,row.run_id])?;
        tx.execute("INSERT INTO source_progress (run_id, source_id, upto, complete, failed) SELECT ?1, source_id, upto, complete, failed FROM source_progress WHERE run_id=?2", params![fresh.run_id, row.run_id])?;
        tx.execute("INSERT INTO flow_inventory (run_id, source_id, name, flows, no_flows) SELECT ?1, source_id, name, flows, no_flows FROM flow_inventory WHERE run_id=?2 ORDER BY rowid", params![fresh.run_id, row.run_id])?;
    }
    // The checkpoint's own artifact versions are carried over, not later edits.
    let snapshot: String = tx.query_row(
        "SELECT snapshot FROM checkpoints WHERE checkpoint_id = ?1",
        [checkpoint_id],
        |r| r.get(0),
    )?;
    let snapshot: Value = serde_json::from_str(&snapshot).unwrap_or(Value::Null);
    let mut inherited_events = Vec::new();
    let mut carried = 0;
    if instruction == "ims-plan-v3" {
        (carried, inherited_events) =
            copy_plan_checkpoint(tx, row, &mut fresh, checkpoint_id, &snapshot, now)?;
    } else {
        for entry in snapshot["artifacts"].as_array().into_iter().flatten() {
            let Some(id) = entry["artifactId"].as_str() else {
                continue;
            };
            carried += tx.execute(
                "INSERT INTO artifacts (artifact_id, run_id, name, kind, version, content, source_refs, at)
                 SELECT ?1, ?2, name, kind, 1, content, source_refs, ?3 FROM artifacts
                 WHERE artifact_id = ?4 AND run_id = ?5",
                params![Uuid::new_v4().to_string(), fresh.run_id, now, id, row.run_id],
            )?;
        }
    }
    let mut events = vec![ev(
        "run.created",
        Level::Info,
        format!("Omgjord från ”{label}”"),
        json!({"forkedFrom": row.run_id, "checkpointId": checkpoint_id, "carriedArtifacts": carried}),
    )];
    events.extend(inherited_events);
    commit_row(tx, &mut fresh, events)?;
    Ok(fresh.run_id)
}

/// What the agent states about an information need.
#[derive(Default)]
pub(crate) struct NeedChange {
    pub(crate) title: String,
    pub(crate) kind: Option<String>,
    pub(crate) status: Option<String>,
    pub(crate) criticality: Option<String>,
    pub(crate) scopes: Vec<String>,
    pub(crate) evidence: Vec<String>,
    pub(crate) reason: Option<String>,
    /// The source registry the need was investigated against.
    pub(crate) registry: String,
    pub(crate) reopen: bool,
    /// This change records one more search for the need.
    pub(crate) searched: bool,
}

pub(crate) const NEED_STATUSES: [&str; 9] = [
    "identified",
    "investigating",
    "resolved",
    "not_found",
    "ambiguous",
    "unavailable",
    "deferred",
    "accepted_gap",
    "blocked",
];
pub(crate) const NEED_KINDS: [&str; 8] = [
    "document_reference",
    "role",
    "responsibility",
    "activity",
    "requirement",
    "decision",
    "repository_object",
    "other",
];

fn need_row(tx: &Transaction, run_id: &str, id: &str) -> Result<Option<Value>, StoreError> {
    Ok(tx
        .query_row(
            "SELECT title, kind, status, criticality, scopes, reason, evidence, registry, searches FROM information_needs WHERE run_id=?1 AND need_id=?2",
            params![run_id, id],
            |r| {
                let list = |i: usize| -> rusqlite::Result<Value> { Ok(serde_json::from_str(&r.get::<_, String>(i)?).unwrap_or(Value::Null)) };
                Ok(json!({"id": id, "title": r.get::<_, String>(0)?, "kind": r.get::<_, String>(1)?, "status": r.get::<_, String>(2)?,
                    "criticality": r.get::<_, String>(3)?, "scopes": list(4)?, "reason": r.get::<_, String>(5)?,
                    "evidenceRefs": list(6)?, "sourceRegistry": r.get::<_, String>(7)?, "searchAttempts": r.get::<_, i64>(8)?}))
            },
        )
        .optional()?)
}

/// The plan item as the user reads it in an event.
fn plan_item_label(item_id: &str) -> &str {
    match item_id {
        "sources" => "källor",
        "register" => "processregister",
        "preparation" => "förberedelse",
        "design" => "design",
        "pilot_scope" => "pilotval",
        "repository_setup" => "repo",
        "pilot_build" => "pilotbygge",
        "pilot_approval" => "pilotgodkännande",
        "build" => "bygge",
        "review" => "granskning",
        "delivery" => "leverans",
        other => other,
    }
}
