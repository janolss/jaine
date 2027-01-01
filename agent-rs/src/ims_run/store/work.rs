//! The work list of the build: one item per process of the register, so that the run takes
//! them one at a time and JAIne, not the conversation, knows what is built.

use super::*;

/// A model with the errors and warnings of its latest review.
pub(crate) type ModelCounts = (String, i64, i64);

pub(crate) struct WorkItem {
    pub(crate) id: String,
    pub(crate) kind: String,
    pub(crate) name: String,
    pub(crate) parent: Option<String>,
    pub(crate) band: Option<String>,
    /// What the model is: flow (a flow map), grouping (a grouped overview) or detail (a
    /// detail flow). Decided in the register and kept to the end.
    pub(crate) form: String,
    /// todo, active, done, or update (an overview whose processes have grown since it was built).
    pub(crate) status: String,
    pub(crate) model_id: Option<String>,
}

fn item(r: &rusqlite::Row) -> rusqlite::Result<WorkItem> {
    Ok(WorkItem {
        id: r.get(0)?,
        kind: r.get(1)?,
        name: r.get(2)?,
        parent: r.get(3)?,
        band: r.get(4)?,
        status: r.get(5)?,
        model_id: r.get(6)?,
        form: r.get::<_, Option<String>>(7)?.unwrap_or_default(),
    }
    .with_default_form())
}

const COLUMNS: &str = "item_id, kind, name, parent, band, status, model_id, form";

impl WorkItem {
    /// Items stored before the kinds existed: an overview is a flow map, the rest detail flows.
    fn with_default_form(mut self) -> Self {
        if self.form.is_empty() {
            self.form = super::super::register::default_kind(&self.kind).into();
        }
        self
    }

    /// An overview (flow map or grouped overview) has processes under it.
    pub(crate) fn is_overview(&self) -> bool {
        self.form != "detail"
    }

    /// The kind in plain words, for the person reading the run.
    pub(crate) fn form_name(&self) -> &'static str {
        form_name(&self.form)
    }
}

pub(crate) fn form_name(form: &str) -> &'static str {
    match form {
        "flow" => "flödeskarta",
        "grouping" => "grupperad översikt",
        _ => "detaljflöde",
    }
}

/// The overview a kind change is about, as (name, current kind). Only the two kinds of overview
/// can be exchanged: a detail flow has no processes under it, so that would change the register.
pub(super) fn overview_to_change(
    tx: &Transaction,
    run_id: &str,
    change: &KindChange,
) -> Result<(String, &'static str), StoreError> {
    let found: WorkItem = tx
        .query_row(
            &format!("SELECT {COLUMNS} FROM work_items WHERE run_id=?1 AND item_id=?2"),
            params![run_id, change.item_id],
            item,
        )
        .optional()?
        .ok_or_else(|| {
            StoreError::Invalid(format!("no item {} on the work list", change.item_id))
        })?;
    if found.kind == "L0" {
        return Err(StoreError::Invalid(format!(
            "{} is always a grouped overview that JAIne builds from the register",
            found.name
        )));
    }
    if !change.processes.is_empty() {
        return split_to_change(tx, run_id, change, found);
    }
    if !found.is_overview() || !matches!(change.kind.as_str(), "flow" | "grouping") {
        return Err(StoreError::Invalid(
            "only an overview can change kind, between flow and grouping (a detail flow that is several is split: give its processes)".into(),
        ));
    }
    if found.form == change.kind {
        return Err(StoreError::Invalid(format!(
            "{} is a {} already",
            found.name,
            found.form_name()
        )));
    }
    let from = found.form_name();
    Ok((found.name, from))
}

/// A question about the active overview that asks to change its kind but sends no kindChange.
/// Approving it would change nothing, so it is refused with the kindChange to send instead.
pub(super) fn unsent_kind_change(
    tx: &Transaction,
    run_id: &str,
    request: &DecisionRequest,
) -> Result<Option<String>, StoreError> {
    let Some(active) = tx
        .query_row(
            &format!("SELECT {COLUMNS} FROM work_items WHERE run_id=?1 AND status='active'"),
            [run_id],
            item,
        )
        .optional()?
    else {
        return Ok(None);
    };
    if !active.is_overview() {
        return Ok(None);
    }
    let other = if active.form == "flow" {
        "grouping"
    } else {
        "flow"
    };
    let text = format!("{} {}", request.title, request.summary).to_lowercase();
    let other_names: &[&str] = if other == "grouping" {
        &["grupperad översikt", "grouped overview", "grouping"]
    } else {
        &["flödeskarta", "flow map"]
    };
    let asks = other_names.iter().any(|name| text.contains(name))
        || [
            "typbyte",
            "byta typ",
            "byter typ",
            "ändra typen",
            "ändrar typen",
            "kind change",
            "change the kind",
        ]
        .iter()
        .any(|words| text.contains(words));
    if !asks {
        return Ok(None);
    }
    Ok(Some(format!(
        "this asks to change the kind of {} ({}) but sends no kindChange, so approving it would change nothing. Ask again with kindChange {{\"itemId\":\"{}\",\"kind\":\"{other}\"}} and no purpose, repositoryId or classes.",
        active.name,
        active.form_name(),
        active.id
    )))
}

/// Whether a detail flow may become an overview of the given detail flows.
fn split_to_change(
    tx: &Transaction,
    run_id: &str,
    change: &KindChange,
    found: WorkItem,
) -> Result<(String, &'static str), StoreError> {
    let refuse = |why: &str| Err(StoreError::Invalid(why.into()));
    if found.is_overview() || !matches!(change.kind.as_str(), "flow" | "grouping") {
        return refuse("only a detail flow can be split, into a flow map or a grouped overview");
    }
    if found.kind != "L1" {
        return refuse("only a level 1 detail flow can be split; there is no level below 2");
    }
    if found.status == "done" {
        return refuse("the flow is built already");
    }
    if change.processes.len() < 2 {
        return refuse("a split needs at least two processes");
    }
    let mut ids = std::collections::HashSet::new();
    for process in &change.processes {
        let taken: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM work_items WHERE run_id=?1 AND item_id=?2)",
            params![run_id, process.id],
            |r| r.get(0),
        )?;
        if process.id.trim().is_empty()
            || process.name.trim().is_empty()
            || taken
            || !ids.insert(process.id.as_str())
        {
            return refuse(
                "every process of a split needs a name and an id not used on the work list",
            );
        }
    }
    let from = found.form_name();
    Ok((found.name, from))
}

/// An overview that was built already needs work again, as the new kind.
pub(super) fn apply_kind_change(
    tx: &Transaction,
    run_id: &str,
    change: &KindChange,
) -> Result<(), StoreError> {
    overview_to_change(tx, run_id, change)?;
    if !change.processes.is_empty() {
        // The item waits for the detail flows now under it.
        tx.execute(
            "UPDATE work_items SET form=?3, status='todo' WHERE run_id=?1 AND item_id=?2",
            params![run_id, change.item_id, change.kind],
        )?;
        for process in &change.processes {
            tx.execute(
                "INSERT INTO work_items (run_id, item_id, position, kind, name, parent, status, form) SELECT ?1, ?2, COALESCE(MAX(position),0)+1, 'L2', ?3, ?4, 'todo', 'detail' FROM work_items WHERE run_id=?1",
                params![run_id, process.id, process.name, change.item_id],
            )?;
        }
        return Ok(());
    }
    tx.execute(
        "UPDATE work_items SET form=?3, status=CASE WHEN status='done' THEN 'update' ELSE status END WHERE run_id=?1 AND item_id=?2",
        params![run_id, change.item_id, change.kind],
    )?;
    Ok(())
}

fn start_work_item(
    tx: &Transaction,
    run_id: &str,
    wanted: Option<&str>,
) -> Result<Option<WorkItem>, StoreError> {
    let select = |sql: &str, args: &[&dyn rusqlite::ToSql]| {
        tx.query_row(
            &format!("SELECT {COLUMNS} FROM work_items WHERE run_id=?1 {sql}"),
            args,
            item,
        )
        .optional()
    };
    if let Some(active) = select("AND status='active'", &[&run_id])? {
        if wanted.is_none_or(|id| id == active.id) {
            return Ok(Some(active));
        }
        return Err(StoreError::Invalid(format!(
            "{} ({}) is the active item; finish it first",
            active.name, active.id
        )));
    }
    let next = match wanted {
        Some(id) => {
            let found = select("AND item_id=?2", &[&run_id, &id])?
                .ok_or_else(|| StoreError::Invalid(format!("no item {id} on the work list")))?;
            if found.status == "done" {
                return Err(StoreError::Invalid(format!(
                    "{} is built already",
                    found.name
                )));
            }
            Some(found)
        }
        // Detail flows first; then the overviews, the deepest level first, so that an
        // overview is built when everything under it exists.
        None => match select(
            "AND COALESCE(form,'detail')='detail' AND status='todo' ORDER BY position LIMIT 1",
            &[&run_id],
        )? {
            Some(found) => Some(found),
            None => match select(
                "AND status='update' ORDER BY kind DESC, position LIMIT 1",
                &[&run_id],
            )? {
                Some(found) => Some(found),
                None => select(
                    "AND status='todo' ORDER BY kind DESC, position LIMIT 1",
                    &[&run_id],
                )?,
            },
        },
    };
    let Some(mut next) = next else {
        return Ok(None);
    };
    tx.execute(
        "UPDATE work_items SET status='active' WHERE run_id=?1 AND item_id=?2",
        params![run_id, next.id],
    )?;
    next.status = "active".into();
    Ok(Some(next))
}

fn finish_work_item(
    tx: &Transaction,
    run_id: &str,
    item_id: &str,
    model_id: &str,
) -> Result<WorkItem, StoreError> {
    let found: WorkItem = tx
        .query_row(
            &format!("SELECT {COLUMNS} FROM work_items WHERE run_id=?1 AND item_id=?2"),
            params![run_id, item_id],
            item,
        )
        .optional()?
        .ok_or_else(|| StoreError::Invalid(format!("no item {item_id} on the work list")))?;
    if found.status != "active" {
        return Err(StoreError::Invalid(format!(
            "{} is not the active item",
            found.name
        )));
    }
    tx.execute(
        "UPDATE work_items SET status='done', model_id=?3 WHERE run_id=?1 AND item_id=?2",
        params![run_id, item_id, model_id],
    )?;
    if let Some(parent) = &found.parent {
        tx.execute("UPDATE work_items SET status='update' WHERE run_id=?1 AND item_id=?2 AND status='done'", params![run_id, parent])?;
    }
    // Also the overviews that show this flow without being its parent.
    for overview in super::also_shown_in(tx, run_id, item_id)? {
        tx.execute("UPDATE work_items SET status='update' WHERE run_id=?1 AND item_id=?2 AND status='done'", params![run_id, overview])?;
    }
    Ok(WorkItem {
        status: "done".into(),
        model_id: Some(model_id.into()),
        ..found
    })
}

fn work_review_kind_ok(
    tx: &Transaction,
    run_id: &str,
    item: &WorkItem,
    model_id: &str,
) -> Result<(), StoreError> {
    if !item.is_overview() {
        return Ok(());
    }

    let kind: Option<String> = tx
        .query_row(
            "SELECT overview_kind FROM model_reviews WHERE run_id=?1 AND model_id=?2",
            params![run_id, model_id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    if kind.as_deref() != Some(item.form.as_str()) {
        return Err(StoreError::Invalid(format!(
            "{} is a {} in the register ({}). Review it with review_process_model overviewKind \"{}\"{}, then finish the item. If the sources do not support that kind, ask the user to change it with ims_request_decision and kindChange; a flow with handovers stays a flow, also when some of them do not fit",
            item.name,
            item.form_name(),
            item.form,
            item.form,
            if item.form == "flow" {
                " and detailModelIds"
            } else {
                ""
            }
        )));
    }
    Ok(())
}

fn work_model_ready(tx: &Transaction, row: &Row, model_id: &str) -> Result<i64, StoreError> {
    let run_id = &row.run_id;
    let verified: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM models WHERE run_id=?1 AND model_id=?2 AND verified=1)",
        params![run_id, model_id],
        |r| r.get(0),
    )?;
    if !verified {
        return Err(StoreError::Invalid(format!(
            "model {model_id} is not recorded as read back; read it, then record it with ims_record_model"
        )));
    }
    if !current_model_review(tx, &row.run_id, model_id)? {
        return Err(StoreError::Invalid(format!(
            "model {model_id} has no review after its last write; run review_process_model"
        )));
    }
    let (errors, warnings): (i64, i64) = tx.query_row(
        "SELECT error_count, warning_count FROM model_reviews WHERE run_id=?1 AND model_id=?2",
        params![run_id, model_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if errors > 0 {
        return Err(StoreError::Invalid(format!(
            "model {model_id} has {errors} review error(s); fix them first"
        )));
    }
    Ok(warnings)
}

pub(crate) enum WorkAction<'a> {
    Next(Option<&'a str>),
    Finish {
        model: &'a str,
        explanation: Option<&'a str>,
        advance: bool,
    },
}

pub(crate) struct WorkChange {
    pub(crate) finished: Option<WorkItem>,
    pub(crate) active: Option<WorkItem>,
    pub(crate) restart: bool,
    pub(crate) remaining: bool,
}

fn item_event(action: &str, work: &WorkItem, done: i64, total: i64) -> NewEvent {
    let label = if action == "finished" {
        "Klar:"
    } else {
        "Post:"
    };
    ev(
        "item.changed",
        Level::Info,
        format!(
            "{label} {} ({}, {})",
            work.name,
            work.form_name(),
            work.kind
        ),
        json!({"action":action,"itemId":work.id,"level":work.kind,"kind":work.form,"status":work.status,"done":done,"total":total}),
    )
}

fn change_work_item(
    tx: &Transaction,
    row: &mut Row,
    action: WorkAction<'_>,
) -> Result<(WorkChange, Vec<NewEvent>), StoreError> {
    let run_id = row.run_id.as_str();

    if row.pending_decision.is_some() || unresolved_count(tx, run_id)? != 0 {
        return Err(StoreError::Invalid(
            "settle pending decisions and writes before changing work items".into(),
        ));
    }
    let previous = tx
        .query_row(
            &format!("SELECT {COLUMNS} FROM work_items WHERE run_id=?1 AND status='active'"),
            [run_id],
            item,
        )
        .optional()?;
    let (finished, active) = match action {
        WorkAction::Next(wanted) => (None, start_work_item(tx, run_id, wanted)?),
        WorkAction::Finish {
            model,
            explanation,
            advance,
        } => {
            let current = previous
                .as_ref()
                .ok_or_else(|| StoreError::Invalid("no item is active".into()))?;
            // A replay of finish must never attach the previous model to the new item.
            let used: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM work_items WHERE run_id=?1 AND model_id=?2 AND item_id!=?3)",
                params![run_id, model, current.id], |r| r.get(0),
            )?;
            if used {
                return Err(StoreError::Invalid(
                    "this model already belongs to another work item".into(),
                ));
            }
            if let Some(own) = current.model_id.as_deref()
                && own != model
            {
                return Err(StoreError::Invalid(format!(
                    "the model of {} is {own}, created for it: build it there and finish with modelId {own}",
                    current.name
                )));
            }
            if current.form == "detail"
                && let Some(draft) =
                    proposals::latest(tx, run_id, &format!("ims-v1/{}", current.id))?
            {
                let key = format!("ims-v1/{}", current.id);
                if !draft.current
                    || !proposals::latest(tx, run_id, &format!("model/{}", current.id))?
                        .is_some_and(|r| {
                            r.current
                                && r.payload["processId"] == current.id
                                && r.payload["modelId"] == model
                                && r.payload["ok"] == true
                                && r.payload["revision"] == draft.version
                                && r.inputs.get(&key) == Some(&draft.fingerprint)
                        })
                {
                    return Err(StoreError::Invalid(
                        "current detail needs a successful draw and readback in its own model"
                            .into(),
                    ));
                }
            }
            let warnings = work_model_ready(tx, row, model)?;
            work_review_kind_ok(tx, run_id, current, model)?;
            if warnings > 0 && explanation.is_none_or(|t| t.trim().len() < 20) {
                return Err(StoreError::Invalid(format!(
                    "the review of model {model} has {warnings} warning(s). Fix each one, or finish again with warningsExplanation that says per warning why it stays."
                )));
            }
            let finished = finish_work_item(tx, run_id, &current.id, model)?;
            let automatic = advance
                && row
                    .mandate
                    .as_ref()
                    .is_some_and(|m| !m.revision_only && m.area.is_none());
            let next = if automatic {
                start_work_item(tx, run_id, None)?
            } else {
                None
            };
            (Some(finished), next)
        }
    };
    let (done, total): (i64, i64) = tx.query_row(
        "SELECT COUNT(CASE WHEN status='done' THEN 1 END),COUNT(*) FROM work_items WHERE run_id=?1",
        [run_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let restart = active
        .as_ref()
        .is_some_and(|next| previous.as_ref().is_none_or(|old| old.id != next.id));
    let mut events = Vec::new();
    if let Some(done_item) = &finished {
        events.push(item_event("finished", done_item, done, total));
    }
    if restart || finished.is_some() {
        let step = if let Some(next) = &active {
            events.push(item_event("started", next, done, total));
            format!("Bygger {} ({}, {})", next.name, next.kind, next.form_name())
        } else if done == total {
            "Arbetslistan klar".to_owned()
        } else {
            format!("{done} av {total} arbetsposter klara")
        };
        let step = clip(&step, 200);
        row.step = Some(step.clone());
        events.push(ev(
            "step.changed",
            Level::Info,
            step.clone(),
            json!({"step":step}),
        ));
        // A crash before the new brief is saved must not resume the old item.
        tx.execute("DELETE FROM transcripts WHERE run_id=?1", [run_id])?;
    }
    Ok((
        WorkChange {
            finished,
            active,
            restart,
            remaining: done < total,
        },
        events,
    ))
}
impl Store {
    /// A finish is explicit. Only the subsequent selection can be automatic.
    /// Commit the review checks, progress, next selection and transcript boundary together.
    pub(crate) fn change_work_item(
        &self,
        run_id: &str,
        epoch: i64,
        action: WorkAction<'_>,
    ) -> Result<WorkChange, StoreError> {
        self.owned(run_id, epoch, &[RunState::Running], |tx, row| {
            change_work_item(tx, row, action)
        })
        .map(|(change, _)| change)
    }

    /// Adds the register's processes that are not on the list yet. `built` is the pilot's
    /// process and model, which are done already.
    pub(crate) fn seed_work_items(
        &self,
        run_id: &str,
        processes: &[Value],
        built: Option<(&str, &str)>,
    ) -> Result<(), StoreError> {
        self.tx(|tx| {
            for (position, process) in processes.iter().enumerate() {
                let text = |key: &str| process.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
                let (Some(id), Some(kind)) = (text("id"), text("level")) else { continue };
                let pilot = built.filter(|(process, _)| *process == id).map(|(_, model)| model);
                // The main process map has one name. It is a flow when the register names what
                // its core processes hand over, and a grouped overview otherwise.
                let (name, form) = if kind == "L0" {
                    let flow = text("kind") == Some("flow")
                        && !super::super::register::core_objects(process).is_empty();
                    (super::super::delivery::START_MAP, if flow { "flow" } else { "grouping" })
                } else {
                    (text("name").unwrap_or(id), text("kind").unwrap_or_else(|| super::super::register::default_kind(kind)))
                };
                tx.execute(
                    "INSERT OR IGNORE INTO work_items (run_id, item_id, position, kind, name, parent, band, status, model_id, form) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                    params![run_id, id, position as i64, kind, name, text("parent"), text("band"), if pilot.is_some() { "done" } else { "todo" }, pilot, form],
                )?;
            }
            Ok(())
        })
    }

    /// Brings the list up to a register that was changed during the build: processes are
    /// added, renamed, moved and taken away. The item worked on is left, and an overview that
    /// gets or loses a process needs work again.
    pub(crate) fn sync_work_items(
        &self,
        run_id: &str,
        processes: &[Value],
    ) -> Result<(), StoreError> {
        let listed: std::collections::HashSet<&str> =
            processes.iter().filter_map(|p| p["id"].as_str()).collect();
        let before = self.work_items(run_id)?;
        self.seed_work_items(run_id, processes, None)?;
        self.tx(|tx| {
            let redraw = |id: Option<&str>| -> Result<(), StoreError> {
                tx.execute(
                    "UPDATE work_items SET status='update' WHERE run_id=?1 AND item_id=?2 AND status='done'",
                    params![run_id, id],
                )?;
                Ok(())
            };
            for item in &before {
                if item.kind != "L0" && item.status != "active" && !listed.contains(item.id.as_str()) {
                    tx.execute(
                        "DELETE FROM work_items WHERE run_id=?1 AND item_id=?2",
                        params![run_id, item.id],
                    )?;
                    redraw(item.parent.as_deref())?;
                }
            }
            for (position, process) in processes.iter().enumerate() {
                let (Some(id), Some(level)) = (process["id"].as_str(), process["level"].as_str()) else {
                    continue;
                };
                let parent = process["parent"].as_str();
                let name = process["name"].as_str().filter(|_| level != "L0");
                tx.execute(
                    "UPDATE work_items SET position=?3, name=COALESCE(?4,name), parent=?5 WHERE run_id=?1 AND item_id=?2",
                    params![run_id, id, position as i64, name, parent],
                )?;
                let old = before.iter().find(|item| item.id == id);
                if old.is_none_or(|old| old.parent.as_deref() != parent) {
                    redraw(parent)?;
                    redraw(old.and_then(|old| old.parent.as_deref()))?;
                }
            }
            Ok(())
        })
    }

    pub(crate) fn work_items(&self, run_id: &str) -> Result<Vec<WorkItem>, StoreError> {
        self.tx(|tx| {
            let mut query = tx.prepare(&format!(
                "SELECT {COLUMNS} FROM work_items WHERE run_id=?1 ORDER BY position"
            ))?;
            Ok(query.query_map([run_id], item)?.collect::<Result<_, _>>()?)
        })
    }

    pub(crate) fn active_work_item(&self, run_id: &str) -> Result<Option<WorkItem>, StoreError> {
        self.tx(|tx| {
            Ok(tx
                .query_row(
                    &format!(
                        "SELECT {COLUMNS} FROM work_items WHERE run_id=?1 AND status='active'"
                    ),
                    [run_id],
                    item,
                )
                .optional()?)
        })
    }

    /// The item the run works on. Without `wanted`: the active one, else the next level 1
    /// process, else an overview that needs work. None when everything is done.
    #[cfg(test)]
    pub(crate) fn start_work_item(
        &self,
        run_id: &str,
        wanted: Option<&str>,
    ) -> Result<Option<WorkItem>, StoreError> {
        self.tx(|tx| start_work_item(tx, run_id, wanted))
    }

    /// Marks the active item done with its model. An overview built earlier needs work again
    /// when one of its processes is finished afterwards.
    #[cfg(test)]
    pub(crate) fn finish_work_item(
        &self,
        run_id: &str,
        item_id: &str,
        model_id: &str,
    ) -> Result<WorkItem, StoreError> {
        self.tx(|tx| finish_work_item(tx, run_id, item_id, model_id))
    }

    /// The latest review of every model the run has recorded: model, errors, warnings. None
    /// when a model has no current review or is not read back.
    pub(crate) fn model_review_counts(
        &self,
        run_id: &str,
    ) -> Result<Option<Vec<ModelCounts>>, StoreError> {
        self.tx(|tx| {
            let row = load(tx, run_id)?.ok_or(StoreError::NotFound)?;
            let mut query = tx.prepare("SELECT m.model_id, m.verified, r.error_count, r.warning_count FROM models m LEFT JOIN model_reviews r ON r.run_id=m.run_id AND r.model_id=m.model_id WHERE m.run_id=?1 ORDER BY m.rowid")?;
            let rows: Vec<(String, bool, Option<i64>, Option<i64>)> = query.query_map([run_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<Result<_, _>>()?;
            let mut counts = Vec::new();
            for (model, verified, errors, warnings) in rows {
                let (Some(errors), Some(warnings)) = (errors, warnings) else { return Ok(None) };
                if !verified || !current_model_review(tx, &row.run_id, &model)? {
                    return Ok(None);
                }
                counts.push((model, errors, warnings));
            }
            Ok(Some(counts))
        })
    }

    /// Whether an overview was reviewed as what the register says it is (a flow map or a
    /// grouped overview), so that it is built and checked against the same kind.
    #[cfg(test)]
    pub(crate) fn work_review_kind_ok(
        &self,
        run_id: &str,
        item: &WorkItem,
        model_id: &str,
    ) -> Result<(), StoreError> {
        self.tx(|tx| work_review_kind_ok(tx, run_id, item, model_id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn register() -> Vec<Value> {
        vec![
            json!({"id": "map", "name": "Huvudprocesskarta", "level": "L0", "kind": "flow"}),
            json!({"id": "sales", "name": "Sälja", "level": "L1", "kind": "detail", "parent": "map", "band": "core"}),
            json!({"id": "delivery", "name": "Leverera", "level": "L1", "kind": "detail", "parent": "map", "band": "core"}),
            json!({"id": "it", "name": "IT", "level": "L1", "kind": "detail", "parent": "map", "band": "support"}),
        ]
    }

    fn ids(store: &Store) -> Vec<(String, String)> {
        store
            .work_items("run")
            .unwrap()
            .into_iter()
            .map(|i| (i.id, i.status))
            .collect()
    }

    #[test]
    fn the_pilot_is_done_and_the_processes_come_one_at_a_time_before_the_overview() {
        let store = Store::open_memory();
        store
            .seed_work_items("run", &register(), Some(("sales", "model-sales")))
            .unwrap();
        store.seed_work_items("run", &register(), None).unwrap(); // repeating changes nothing
        assert_eq!(ids(&store).len(), 4);
        assert_eq!(
            store
                .work_items("run")
                .unwrap()
                .iter()
                .find(|i| i.id == "sales")
                .unwrap()
                .model_id
                .as_deref(),
            Some("model-sales")
        );

        let first = store.start_work_item("run", None).unwrap().unwrap();
        assert_eq!(
            first.id, "delivery",
            "the pilot is done; the next process in register order"
        );
        assert_eq!(
            store.start_work_item("run", None).unwrap().unwrap().id,
            "delivery",
            "asking again returns the active item"
        );
        assert!(
            store.start_work_item("run", Some("it")).is_err(),
            "another item cannot start while one is active"
        );
        store
            .finish_work_item("run", "delivery", "model-delivery")
            .unwrap();
        assert_eq!(
            store.start_work_item("run", None).unwrap().unwrap().id,
            "it"
        );
        store.finish_work_item("run", "it", "model-it").unwrap();
        assert_eq!(
            store.start_work_item("run", None).unwrap().unwrap().id,
            "map",
            "the overview after its processes"
        );
        store.finish_work_item("run", "map", "model-map").unwrap();
        assert!(store.start_work_item("run", None).unwrap().is_none());
    }

    #[test]
    fn an_overview_can_start_early_and_needs_work_when_a_process_is_finished_later() {
        let store = Store::open_memory();
        store
            .seed_work_items("run", &register(), Some(("sales", "model-sales")))
            .unwrap();
        assert_eq!(
            store
                .start_work_item("run", Some("map"))
                .unwrap()
                .unwrap()
                .id,
            "map"
        );
        store.finish_work_item("run", "map", "model-map").unwrap();
        store.start_work_item("run", None).unwrap();
        store
            .finish_work_item("run", "delivery", "model-delivery")
            .unwrap();
        let status = |id: &str| {
            ids(&store)
                .into_iter()
                .find(|(item, _)| item == id)
                .unwrap()
                .1
        };
        assert_eq!(status("map"), "update");
        assert_eq!(
            store.start_work_item("run", None).unwrap().unwrap().id,
            "it",
            "processes still come first"
        );
        store.finish_work_item("run", "it", "model-it").unwrap();
        assert_eq!(
            store.start_work_item("run", None).unwrap().unwrap().id,
            "map",
            "an overview that needs work is next"
        );
    }

    #[test]
    fn only_the_active_item_can_be_finished_and_a_built_one_cannot_start() {
        let store = Store::open_memory();
        store
            .seed_work_items("run", &register(), Some(("sales", "model-sales")))
            .unwrap();
        assert!(store.finish_work_item("run", "delivery", "m").is_err());
        assert!(store.start_work_item("run", Some("sales")).is_err());
        assert!(store.start_work_item("run", Some("nope")).is_err());
    }

    #[test]
    fn a_mixed_hierarchy_is_built_from_the_detail_flows_up_and_an_overview_needs_its_own_kind_of_review()
     {
        let store = Store::open_memory();
        let register = vec![
            json!({"id": "map", "name": "Karta", "level": "L0", "kind": "flow"}),
            json!({"id": "sales", "name": "Sälja", "level": "L1", "kind": "detail", "parent": "map", "band": "core"}),
            json!({"id": "delivery", "name": "Leverans", "level": "L1", "kind": "grouping", "parent": "map", "band": "core"}),
            json!({"id": "stock", "name": "Lager", "level": "L2", "kind": "detail", "parent": "delivery"}),
            json!({"id": "it", "name": "IT", "level": "L1", "kind": "detail", "parent": "map", "band": "support"}),
        ];
        store.seed_work_items("run", &register, None).unwrap();
        let mut order = Vec::new();
        while let Some(item) = store.start_work_item("run", None).unwrap() {
            order.push(item.id.clone());
            store
                .finish_work_item("run", &item.id, &format!("model-{}", item.id))
                .unwrap();
            if order.len() > 12 {
                break;
            }
        }
        let first_overview = order
            .iter()
            .position(|id| id == "delivery" || id == "map")
            .unwrap();
        assert_eq!(
            &order[..first_overview],
            ["sales", "stock", "it"],
            "every detail flow before any overview"
        );
        let delivery = order.iter().position(|id| id == "delivery").unwrap();
        let map = order.iter().rposition(|id| id == "map").unwrap();
        assert!(
            delivery < map,
            "the grouped overview before the map that links to it: {order:?}"
        );
        let items = store.work_items("run").unwrap();
        let form = |id: &str| items.iter().find(|i| i.id == id).unwrap().form.clone();
        assert_eq!(
            (
                form("map").as_str(),
                form("delivery").as_str(),
                form("stock").as_str()
            ),
            ("grouping", "grouping", "detail")
        );
    }

    #[test]
    fn a_detail_flow_that_is_several_becomes_an_overview_with_the_flows_under_it() {
        let store = Store::open_memory();
        store
            .seed_work_items("run", &register(), Some(("sales", "model-sales")))
            .unwrap();
        let split = |item: &str, ids: &[&str]| KindChange {
            item_id: item.into(),
            kind: "grouping".into(),
            processes: ids
                .iter()
                .map(|id| crate::ims_run::SplitProcess {
                    id: (*id).into(),
                    name: id.to_uppercase(),
                })
                .collect(),
        };
        let check = |change: &KindChange| store.tx(|tx| overview_to_change(tx, "run", change));
        assert!(
            check(&split("sales", &["a", "b"])).is_err(),
            "built already"
        );
        assert!(check(&split("it", &["a"])).is_err(), "one is no split");
        assert!(check(&split("it", &["a", "delivery"])).is_err(), "id taken");

        store.start_work_item("run", Some("it")).unwrap();
        let change = split("it", &["identity", "support"]);
        store
            .tx(|tx| apply_kind_change(tx, "run", &change))
            .unwrap();
        assert!(store.active_work_item("run").unwrap().is_none());
        let items = store.work_items("run").unwrap();
        let it = items.iter().find(|i| i.id == "it").unwrap();
        assert_eq!((it.form.as_str(), it.status.as_str()), ("grouping", "todo"));
        let mut order = Vec::new();
        while let Some(item) = store.start_work_item("run", None).unwrap() {
            order.push(item.id.clone());
            store.finish_work_item("run", &item.id, "m").unwrap();
            assert!(order.len() < 10);
        }
        assert_eq!(
            order,
            ["delivery", "identity", "support", "it", "map"],
            "the detail flows, then the new overview, then the map"
        );
    }

    #[test]
    fn items_stored_without_a_kind_get_one_from_their_level() {
        let store = Store::open_memory();
        let old = vec![
            json!({"id": "map", "name": "Karta", "level": "L0"}),
            json!({"id": "a", "name": "A", "level": "L1", "parent": "map", "band": "core"}),
        ];
        store.seed_work_items("run", &old, None).unwrap();
        let items = store.work_items("run").unwrap();
        // The main process map is a grouped overview under one name, whatever was stored.
        let map = items.iter().find(|i| i.id == "map").unwrap();
        assert_eq!(
            (map.name.as_str(), map.form.as_str()),
            ("Huvudprocesskarta", "grouping")
        );
        assert_eq!(items.iter().find(|i| i.id == "a").unwrap().form, "detail");
    }

    #[test]
    fn an_overview_closes_only_after_a_review_as_the_kind_the_register_gave_it() {
        let store = Store::open_memory();
        let register = vec![
            json!({"id": "map", "name": "Karta", "level": "L0", "kind": "grouping"}),
            json!({"id": "a", "name": "A", "level": "L1", "kind": "detail", "parent": "map", "band": "core"}),
        ];
        store.seed_work_items("run", &register, None).unwrap();
        let items = store.work_items("run").unwrap();
        let map = items.iter().find(|i| i.id == "map").unwrap();
        let detail = items.iter().find(|i| i.id == "a").unwrap();
        let review = |kind: Option<&str>| {
            store.tx(|tx| {
                tx.execute("INSERT INTO model_reviews(run_id,model_id,write_seq,error_count,warning_count,reviewed_at,overview_kind) VALUES ('run','m',0,0,0,0,?1) ON CONFLICT(run_id,model_id) DO UPDATE SET overview_kind=excluded.overview_kind", params![kind])?;
                Ok(())
            }).unwrap();
        };
        review(None);
        let refused = store
            .work_review_kind_ok("run", map, "m")
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains("grupperad översikt") && refused.contains("overviewKind \"grouping\""),
            "{refused}"
        );
        review(Some("flow"));
        assert!(
            store.work_review_kind_ok("run", map, "m").is_err(),
            "reviewed as another kind than the register says"
        );
        review(Some("grouping"));
        assert!(store.work_review_kind_ok("run", map, "m").is_ok());
        review(None);
        assert!(
            store.work_review_kind_ok("run", detail, "m").is_ok(),
            "a detail flow is reviewed without a kind"
        );
    }
}
