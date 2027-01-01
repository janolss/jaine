//! The one write path. Every IMS tool call from a run goes through `execute`:
//! classify, freeze the effective arguments, check the mandate and store the intent
//! (one transaction), only then send, and record what came back.
//!
//! Unknown tool classes, an unconfirmed repository, a replaced worker or an
//! unreadable journal all mean stop, never a fallback route.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::store::{OpIntent, OpResult, Store, digest};
use super::{RunState, ToolClass};

/// What the model is told when it tries to change anything after the delivery was approved.
pub(crate) const FINISHED: &str = "The delivery is approved and nothing has changed since. Nothing more is to be written, saved or registered: it would make the approval stale and the run could not be completed. Call ims_complete with a short final report.";

pub(crate) const MAX_ARGS_BYTES: usize = 256 * 1024;
/// How long a sent call is awaited before its outcome is recorded as unknown.
pub(crate) const CALL_TIMEOUT: Duration = Duration::from_secs(120);

/// Draws a saved draft. What the model writes itself never goes this way.
pub(crate) const DRAW: &str = "draw_ims_proposal";

const CREATE: &[&str] = &[
    "run_ims_document_smoke",
    "create_process_model",
    "create_process_map",
    "create_symbol",
    "create_breakdown",
    "create_canvas_edge",
    "apply_model_proposal",
    // Only through ims_draw_detail, which sends the saved draft. Never shown to the model.
    DRAW,
    "add_process_step",
    // Repository set-up the assignment can call for; additive and inside the approved repository.
    "create_document_root",
    "create_document_type",
    "create_document_list",
    "create_description_type",
];

const MODIFY: &[&str] = &[
    "link_breakdown",
    "link_document",
    "link_documents_to_exclusive_model_symbol",
    "unlink_document",
    "reuse_symbol",
    "retarget_vertex_symbol",
    "update_titles",
    "update_model_description",
    "update_symbol_description",
    "update_canvas_edges",
    "move_canvas_vertices",
    "place_in_swimlane",
    "set_step_io",
    "set_activity_controls",
    "set_activity_performer",
    "set_activity_used_by",
    "update_swimlane_settings",
    "confirm_translations",
    // Correcting a drawing: the symbol stays in the repository. Only in a model the run made.
    "delete_canvas_edge",
    "delete_canvas_vertex",
    // The final review's merge of objects and document links that share a name: the kept one
    // replaces the others on every model of the run's repository. Never with deleteDuplicates.
    "merge_duplicate_objects",
    "merge_duplicate_documents",
];

/// Merges recreate vertices model by model and can take longer than one call usually may.
const MERGE_TIMEOUT: Duration = Duration::from_secs(600);

fn is_merge(tool: &str) -> bool {
    matches!(
        tool,
        "merge_duplicate_objects" | "merge_duplicate_documents"
    )
}

/// What class a tool belongs to, or `None` when IMS must not call it at all:
/// other deletes, repository/configuration changes, unlocking, scripts and anything new.
pub(crate) fn classify(tool: &str) -> Option<ToolClass> {
    if crate::tools::is_read_only_tool(tool) {
        Some(ToolClass::Read)
    } else if CREATE.contains(&tool) {
        Some(ToolClass::Create)
    } else if MODIFY.contains(&tool) {
        Some(ToolClass::Modify)
    } else if tool == "lock_write_repository" {
        Some(ToolClass::Lock)
    } else {
        None
    }
}

/// The tool catalogue the agent is shown: classified tools only.
pub(crate) fn exposed_schemas(schemas: &Value) -> Value {
    Value::Array(
        schemas
            .as_array()
            .map(|tools| {
                tools
                    .iter()
                    .filter(|tool| {
                        tool["function"]["name"]
                            .as_str()
                            .is_some_and(|name| name != DRAW && classify(name).is_some())
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default(),
    )
}

pub(crate) struct Frozen {
    pub(crate) tool: String,
    pub(crate) class: ToolClass,
    pub(crate) args: Map<String, Value>,
    pub(crate) digest: String,
    pub(crate) target: Option<String>,
    pub(crate) summary: String,
}

fn normalized(id: &str) -> Option<String> {
    Uuid::parse_str(id).ok().map(|id| id.to_string())
}

/// Collects every repository identifier anywhere in the arguments. A model can put
/// one in a nested `body`, so the top level alone proves nothing.
fn repository_ids(value: &Value, found: &mut Vec<String>, bad: &mut bool) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                let key = key.to_ascii_lowercase();
                if key == "repositoryid" || key.ends_with("repositoryid") || key == "repository" {
                    match inner {
                        Value::Null => {}
                        Value::String(text) => match normalized(text) {
                            Some(id) => found.push(id),
                            None => *bad = true,
                        },
                        _ => *bad = true,
                    }
                } else {
                    repository_ids(inner, found, bad);
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|i| repository_ids(i, found, bad)),
        _ => {}
    }
}

/// Freezes the effective parameters server-side. What is compared with the mandate and
/// journaled is exactly what is sent.
pub(crate) fn freeze(
    bound_repository: &str,
    tool: &str,
    mut args: Map<String, Value>,
    schema_has_repository: bool,
) -> Result<Frozen, String> {
    let class = classify(tool).ok_or_else(|| format!("{tool} is not available in IMS runs"))?;
    let bound = normalized(bound_repository).ok_or("the run has no valid bound repository")?;
    let text = Value::Object(args.clone()).to_string();
    if text.len() > MAX_ARGS_BYTES {
        return Err("the tool arguments are too large".into());
    }
    let (mut found, mut bad) = (Vec::new(), false);
    repository_ids(&Value::Object(args.clone()), &mut found, &mut bad);
    if bad || found.iter().any(|id| *id != bound) {
        return Err("the call does not target the run's repository".into());
    }
    if schema_has_repository || !found.is_empty() {
        args.insert("repositoryId".into(), json!(bound));
    }
    if tool == "lock_write_repository" && args.keys().any(|key| key != "repositoryId") {
        return Err("lock_write_repository takes only the target repositoryId. You do not need it: JAIne locks the approved repository itself".into());
    }
    if is_merge(tool) && args.get("deleteDuplicates").and_then(Value::as_bool) == Some(true) {
        return Err("deleteDuplicates is not allowed in IMS runs: merge without it, and the duplicates stay unused in the repository".into());
    }
    let target = [
        "modelId",
        "targetModelId",
        "symbolId",
        "probeId",
        "title",
        "name",
    ]
    .iter()
    .find_map(|key| args.get(*key).and_then(Value::as_str))
    .map(|text| text.chars().take(120).collect::<String>());
    let summary = match &target {
        Some(target) => format!("{tool}: {target}"),
        None => tool.to_owned(),
    };
    let digest = digest(&Value::Object(args.clone()).to_string());
    Ok(Frozen {
        tool: tool.to_owned(),
        class,
        args,
        digest,
        target,
        summary,
    })
}

/// Whether a failed call may have written something before it failed.
fn may_be_partial(tool: &str, why: &str) -> bool {
    let several_steps = matches!(
        tool,
        "run_ims_document_smoke"
            | "apply_model_proposal"
            | DRAW
            | "create_process_map"
            | "add_process_step"
            | "link_document"
            | "link_documents_to_exclusive_model_symbol"
            | "set_activity_performer"
            | "set_activity_used_by"
            | "set_activity_controls"
            | "retarget_vertex_symbol"
            | "move_canvas_vertices"
            | "update_titles"
            | "delete_canvas_edge"
            | "delete_canvas_vertex"
            | "merge_duplicate_objects"
            | "merge_duplicate_documents"
    );
    // modelM8 says when it failed before its first write; invalid arguments never ran.
    several_steps
        && !why.contains("Nothing was written to 2c8.")
        && !why.starts_with("MCP error -32602")
}

#[derive(Debug)]
pub(crate) enum BackendError {
    /// Failed before anything was sent.
    NotSent(String),
    /// 2c8 answered with an error: nothing was applied.
    Rejected(String),
    /// Possibly sent; no usable answer (timeout, transport loss, malformed reply).
    Unknown(String),
}

/// The transport to modelM8. The real one is the run's own stdio process; tests script it.
pub(crate) trait Backend: Send + Sync {
    fn write_ready(&self) -> bool {
        true
    }
    fn call(
        &self,
        tool: &str,
        args: Value,
    ) -> impl Future<Output = Result<Value, BackendError>> + Send;
}

#[derive(Debug, PartialEq)]
pub(crate) enum Outcome {
    /// Read result or applied write; the text goes back to the model.
    Done {
        op_id: Option<String>,
        result: Value,
    },
    /// Not sent. Nothing changed.
    Refused { reason: String },
    /// The call answered with an error. A tool of several steps may have written some of
    /// them (`partial`); the agent reads before it tries again.
    Rejected {
        op_id: String,
        reason: String,
        partial: bool,
    },
    /// Outcome unknown: no further writes until a read-back settles it.
    Unknown { op_id: String, reason: String },
}

impl Outcome {
    /// What the model is told.
    pub(crate) fn for_model(&self, tool: &str) -> String {
        match self {
            Self::Done { result, .. } => result.to_string(),
            Self::Refused { reason } => json!({
                "error": format!("{reason} Nothing was changed."),
                "tool": tool,
            })
            .to_string(),
            Self::Rejected { reason, partial, .. } => json!({
                "error": reason,
                "tool": tool,
                "note": if *partial {
                    "The call failed and part of it may have been written. Read the model before trying again, and add only what is missing."
                } else {
                    "The call was rejected; nothing was changed. Correct it and try again."
                },
            })
            .to_string(),
            Self::Unknown { reason, .. } => json!({
                "error": format!("The outcome of this write is unknown: {reason}"),
                "tool": tool,
                "note": "No further writes will be sent until the outcome is settled by a read-back. Do not repeat the call.",
            })
            .to_string(),
        }
    }
}

pub(crate) struct RunHandle<'a, B: Backend> {
    pub(crate) store: &'a Arc<Store>,
    pub(crate) backend: &'a B,
    pub(crate) run_id: &'a str,
    pub(crate) epoch: i64,
    pub(crate) call_timeout: Duration,
}

impl<B: Backend> RunHandle<'_, B> {
    /// Runs one tool call for the agent through the gate.
    pub(crate) async fn execute(
        &self,
        tool: &str,
        args: Map<String, Value>,
        schema_has_repository: bool,
    ) -> Outcome {
        self.execute_traced(tool, args, schema_has_repository, None)
            .await
    }

    pub(crate) async fn execute_traced(
        &self,
        tool: &str,
        args: Map<String, Value>,
        schema_has_repository: bool,
        trace: Option<super::inference::ToolTrace>,
    ) -> Outcome {
        let Some(class) = classify(tool) else {
            return Outcome::Refused {
                reason: format!("{tool} is not available in IMS runs."),
            };
        };
        let view = match self.store.view(self.run_id) {
            Ok(Some(view)) => view,
            Ok(None) => {
                return Outcome::Refused {
                    reason: "The run does not exist.".into(),
                };
            }
            Err(error) => {
                return Outcome::Refused {
                    reason: error.to_string(),
                };
            }
        };
        if class == ToolClass::Read {
            let current = self.store.current_epoch(self.run_id).ok() == Some(self.epoch);
            if !current || !matches!(view.state, RunState::Running | RunState::Reconciling) {
                return Outcome::Refused {
                    reason: format!("The run is {}.", view.state.as_str()),
                };
            }
            return match tokio::time::timeout(
                self.call_timeout,
                self.backend.call(tool, Value::Object(args)),
            )
            .await
            {
                Ok(Ok(result)) => Outcome::Done {
                    op_id: None,
                    result,
                },
                Ok(Err(
                    BackendError::NotSent(why)
                    | BackendError::Rejected(why)
                    | BackendError::Unknown(why),
                )) => Outcome::Refused {
                    reason: format!("The read failed: {why}."),
                },
                Err(_) => Outcome::Refused {
                    reason: "The read timed out.".into(),
                },
            };
        }
        // An approved delivery leaves nothing to write; a write now would only make the approval stale.
        if self.store.delivery_approved_current(self.run_id) {
            return Outcome::Refused {
                reason: FINISHED.into(),
            };
        }
        // A write needs a bound repository before anything else.
        let Some(repository) = view.repository_id.clone() else {
            return Outcome::Refused {
                reason: "The run has no bound repository; ask for a decision first.".into(),
            };
        };
        if let Some(expected) = &view.approved_repository_name
            && let Err(reason) = super::provision::verify_target(
                self.backend,
                &repository,
                expected,
                self.call_timeout,
            )
            .await
        {
            return Outcome::Refused { reason };
        }
        if class != ToolClass::Lock {
            let decided = match self.store.decided_languages(self.run_id) {
                Ok(decided) => decided,
                Err(error) => {
                    return Outcome::Refused {
                        reason: error.to_string(),
                    };
                }
            };
            let rows = if decided.is_empty() {
                Vec::new()
            } else {
                match super::languages::rows(self.backend, &repository, self.call_timeout).await {
                    Ok(rows) => rows,
                    Err(reason) => return Outcome::Refused { reason },
                }
            };
            if !decided.is_empty()
                && let Err(reason) = super::languages::check(&decided, &rows)
            {
                return Outcome::Refused { reason };
            }
            // Every name is checked before it is written, in the language it is written in.
            if view.instruction_version == "ims-plan-v3"
                && let Some(default) = decided.first()
            {
                let mut names = super::names::written(tool, &args);
                // The model of an overview is made with create_process_model, to be filled by
                // create_process_map; its name is a map's, not a process's.
                if tool == "create_process_model"
                    && self
                        .store
                        .active_work_item(self.run_id)
                        .is_ok_and(|item| item.is_some_and(|item| item.is_overview()))
                {
                    for name in &mut names {
                        "processMap".clone_into(&mut name.object_type);
                    }
                }
                if !names.is_empty() {
                    match super::names::problems(
                        self.backend,
                        &names,
                        &rows,
                        default,
                        self.call_timeout,
                    )
                    .await
                    {
                        Ok(lines) if lines.is_empty() => {}
                        Ok(lines) => {
                            if super::names::judge(self.store, self.run_id, self.epoch, &lines) {
                                return Outcome::Refused {
                                    reason: super::names::refusal(&lines),
                                };
                            }
                        }
                        Err(reason) => return Outcome::Refused { reason },
                    }
                }
            }
        }
        let frozen = match freeze(&repository, tool, args, schema_has_repository) {
            Ok(frozen) => frozen,
            Err(reason) => {
                return Outcome::Refused {
                    reason: format!("{reason}."),
                };
            }
        };
        let intent = OpIntent {
            tool: frozen.tool.clone(),
            class: frozen.class,
            repository_id: repository.clone(),
            target: frozen.target.clone(),
            args_digest: frozen.digest.clone(),
            summary: frozen.summary.clone(),
            args: Value::Object(frozen.args.clone()),
        };
        let store = self.store.clone();
        let run_id = self.run_id.to_owned();
        let epoch = self.epoch;
        let begun = tokio::task::spawn_blocking(move || {
            store.begin_operation_traced(&run_id, epoch, &intent, trace)
        })
        .await;
        let op_id = match begun {
            Ok(Ok(op_id)) => op_id,
            Ok(Err(refusal)) => {
                return Outcome::Refused {
                    reason: format!("{refusal}."),
                };
            }
            Err(_) => {
                return Outcome::Refused {
                    reason: "The write intent could not be stored.".into(),
                };
            }
        };
        let pilot_creation = match self.store.is_pilot_creation(self.run_id, &op_id) {
            Ok(value) => value,
            Err(_) => {
                return Outcome::Unknown {
                    op_id,
                    reason: "the pilot scope could not be verified; the call was not sent".into(),
                };
            }
        };
        // From here the call may leave the server; every exit records an outcome.
        let timeout = if is_merge(&frozen.tool) {
            self.call_timeout.max(MERGE_TIMEOUT)
        } else {
            self.call_timeout
        };
        let sent = tokio::time::timeout(
            timeout,
            self.backend
                .call(&frozen.tool, Value::Object(frozen.args.clone())),
        )
        .await;
        let sent_not_sent = matches!(sent, Ok(Err(BackendError::NotSent(_))));
        let created_model = match &sent {
            Ok(Ok(answer)) => crate::changes::created_model(
                &frozen.tool,
                &Value::Object(frozen.args.clone()),
                answer,
            ),
            _ => None,
        };
        let (result, evidence, outcome) = match sent {
            Ok(Ok(result)) => {
                let model_id = result
                    .pointer("/data/uuid")
                    .or_else(|| result.pointer("/data/model/uuid"))
                    .and_then(Value::as_str)
                    .and_then(|id| Uuid::parse_str(id).ok())
                    .map(|id| id.to_string());
                let track_model = view.instruction_version == "ims-plan-v3"
                    && frozen.tool == "create_process_model";
                let smoke = view.instruction_version == "ims-plan-v3"
                    && frozen.tool == "run_ims_document_smoke";
                let smoke_data = result.get("data");
                let smoke_passed = smoke_data.is_some_and(|data| {
                    data.get("passed").and_then(Value::as_bool) == Some(true)
                        && data.get("cleanupVerified").and_then(Value::as_bool) == Some(true)
                        && data.get("reused").and_then(Value::as_bool) == Some(true)
                        && data.get("allPass").and_then(Value::as_bool) == Some(true)
                        && data.get("attachmentVerified").and_then(Value::as_bool) == Some(true)
                        && data.get("repositoryId").and_then(Value::as_str)
                            == Some(
                                frozen
                                    .args
                                    .get("repositoryId")
                                    .and_then(Value::as_str)
                                    .unwrap_or_default(),
                            )
                        && data
                            .get("languageIds")
                            .and_then(Value::as_array)
                            .is_some_and(|v| !v.is_empty())
                        && data
                            .get("documentTypeIds")
                            .and_then(Value::as_array)
                            .is_some_and(|v| !v.is_empty())
                        && data
                            .get("descriptionTypeIds")
                            .and_then(Value::as_array)
                            .is_some_and(|v| !v.is_empty())
                        && data
                            .get("documentId")
                            .and_then(Value::as_str)
                            .is_some_and(|s| !s.is_empty())
                });
                if smoke && !smoke_passed {
                    let why = format!("The document smoke test did not pass: {}", smoke_data.map_or_else(|| "no result".to_owned(), |data| json!({"step": data["step"], "failure": data["failure"], "cleanupErrors": data["cleanupErrors"], "fixture": data["fixture"]}).to_string()));
                    (
                        OpResult::Failed,
                        json!({"reason": why, "mayBePartial": true}),
                        Outcome::Rejected {
                            op_id: op_id.clone(),
                            reason: why,
                            partial: true,
                        },
                    )
                } else if (pilot_creation || track_model) && model_id.is_none() {
                    (OpResult::Unknown, json!({"reason": "created model id missing"}), Outcome::Unknown { op_id: op_id.clone(), reason: "the model was created but its ID was not returned; inspect the repository".into() })
                } else {
                    (
                        OpResult::Succeeded,
                        json!({"digest": frozen.digest, "smokePassed": smoke && smoke_passed, "smoke": if smoke { smoke_data } else { None }, "smokeSourceId": if smoke { frozen.args.get("sourceId") } else { None }, "smokeRelativePath": if smoke { frozen.args.get("relativePath") } else { None }, "smokeSourceSha256": if smoke { frozen.args.get("expectedSourceSha256") } else { None }, "createdModelId": if track_model { model_id.clone() } else { None }, "pilotModelId": if pilot_creation { model_id } else { None }}),
                        Outcome::Done {
                            op_id: Some(op_id.clone()),
                            result,
                        },
                    )
                }
            }
            Ok(Err(BackendError::NotSent(why))) => (
                OpResult::NotSent,
                json!({"reason": why}),
                Outcome::Refused {
                    reason: format!("The call was not sent: {why}."),
                },
            ),
            // The tool answered, so the outcome is not unknown: the agent corrects or reads.
            Ok(Err(BackendError::Rejected(why))) => {
                let partial = may_be_partial(&frozen.tool, &why);
                (
                    OpResult::Failed,
                    json!({"reason": why, "mayBePartial": partial}),
                    Outcome::Rejected {
                        op_id: op_id.clone(),
                        reason: why,
                        partial,
                    },
                )
            }
            Ok(Err(BackendError::Unknown(why))) => (
                OpResult::Unknown,
                json!({"reason": why}),
                Outcome::Unknown {
                    op_id: op_id.clone(),
                    reason: why,
                },
            ),
            Err(_) => (
                OpResult::Unknown,
                json!({"reason": "timeout"}),
                Outcome::Unknown {
                    op_id: op_id.clone(),
                    reason: "the call timed out".into(),
                },
            ),
        };
        // Clients that follow the changes (the plugin) are told, also after a failure that may have changed something.
        if !sent_not_sent && crate::changes::changes_models(&frozen.tool) {
            crate::changes::record_created(
                &repository,
                &frozen.tool,
                &Value::Object(frozen.args.clone()),
                created_model,
            );
        }
        let store = self.store.clone();
        let run_id = self.run_id.to_owned();
        let finished = tokio::task::spawn_blocking(move || {
            store.finish_operation(&run_id, &op_id, result, evidence)
        })
        .await;
        match finished {
            Ok(Ok(_)) => outcome,
            // The journal could not take the outcome: the write stays "intent", which
            // blocks further writes and becomes unknown on stop or restart.
            _ => Outcome::Unknown {
                op_id: match &outcome {
                    Outcome::Done {
                        op_id: Some(id), ..
                    } => id.clone(),
                    Outcome::Rejected { op_id, .. } | Outcome::Unknown { op_id, .. } => {
                        op_id.clone()
                    }
                    _ => String::new(),
                },
                reason: "the outcome could not be recorded".into(),
            },
        }
    }
}

#[cfg(test)]
mod merge_tests {
    use super::*;

    const REPO: &str = "8f3c2a4e-1b2d-4c5e-9f70-112233445566";

    fn args(value: Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap()
    }

    #[test]
    fn duplicates_are_merged_in_the_runs_repository_without_deleting() {
        for tool in ["merge_duplicate_objects", "merge_duplicate_documents"] {
            assert_eq!(classify(tool), Some(ToolClass::Modify));
            assert!(may_be_partial(tool, "failed with 500"));
        }
        let merge = |extra: Value| {
            let mut call = args(
                json!({"repositoryId": REPO, "keepSymbolId": "a", "duplicateSymbolIds": ["b"]}),
            );
            call.extend(args(extra));
            freeze(REPO, "merge_duplicate_objects", call, true)
        };
        assert!(merge(json!({})).is_ok());
        assert!(merge(json!({"deleteDuplicates": false})).is_ok());
        let refused = merge(json!({"deleteDuplicates": true})).err().unwrap();
        assert!(refused.contains("deleteDuplicates"), "{refused}");
        let elsewhere = freeze(
            REPO,
            "merge_duplicate_objects",
            args(json!({"repositoryId": "0f3c2a4e-1b2d-4c5e-9f70-112233445566"})),
            true,
        );
        assert!(elsewhere.is_err());
    }
}
