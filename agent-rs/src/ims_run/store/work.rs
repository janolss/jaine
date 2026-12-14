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

impl Store {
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
                tx.execute(
                    "INSERT OR IGNORE INTO work_items (run_id, item_id, position, kind, name, parent, band, status, model_id, form) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                    params![run_id, id, position as i64, kind, text("name").unwrap_or(id), text("parent"), text("band"), if pilot.is_some() { "done" } else { "todo" }, pilot, text("kind").unwrap_or_else(|| super::super::register::default_kind(kind))],
                )?;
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
    pub(crate) fn start_work_item(
        &self,
        run_id: &str,
        wanted: Option<&str>,
    ) -> Result<Option<WorkItem>, StoreError> {
        self.tx(|tx| {
            let select = |sql: &str, args: &[&dyn rusqlite::ToSql]| tx.query_row(&format!("SELECT {COLUMNS} FROM work_items WHERE run_id=?1 {sql}"), args, item).optional();
            if let Some(active) = select("AND status='active'", &[&run_id])? {
                if wanted.is_none_or(|id| id == active.id) {
                    return Ok(Some(active));
                }
                return Err(StoreError::Invalid(format!("{} ({}) is the active item; finish it first", active.name, active.id)));
            }
            let next = match wanted {
                Some(id) => {
                    let found = select("AND item_id=?2", &[&run_id, &id])?.ok_or_else(|| StoreError::Invalid(format!("no item {id} on the work list")))?;
                    if found.status == "done" {
                        return Err(StoreError::Invalid(format!("{} is built already", found.name)));
                    }
                    Some(found)
                }
                // Detail flows first; then the overviews, the deepest level first, so that an
                // overview is built when everything under it exists.
                None => match select("AND COALESCE(form,'detail')='detail' AND status='todo' ORDER BY position LIMIT 1", &[&run_id])? {
                    Some(found) => Some(found),
                    None => match select("AND status='update' ORDER BY kind DESC, position LIMIT 1", &[&run_id])? {
                        Some(found) => Some(found),
                        None => select("AND status='todo' ORDER BY kind DESC, position LIMIT 1", &[&run_id])?,
                    },
                },
            };
            let Some(mut next) = next else { return Ok(None) };
            tx.execute("UPDATE work_items SET status='active' WHERE run_id=?1 AND item_id=?2", params![run_id, next.id])?;
            next.status = "active".into();
            Ok(Some(next))
        })
    }

    /// Marks the active item done with its model. An overview built earlier needs work again
    /// when one of its processes is finished afterwards.
    pub(crate) fn finish_work_item(
        &self,
        run_id: &str,
        item_id: &str,
        model_id: &str,
    ) -> Result<WorkItem, StoreError> {
        self.tx(|tx| {
            let found: WorkItem = tx
                .query_row(&format!("SELECT {COLUMNS} FROM work_items WHERE run_id=?1 AND item_id=?2"), params![run_id, item_id], item)
                .optional()?
                .ok_or_else(|| StoreError::Invalid(format!("no item {item_id} on the work list")))?;
            if found.status != "active" {
                return Err(StoreError::Invalid(format!("{} is not the active item", found.name)));
            }
            tx.execute("UPDATE work_items SET status='done', model_id=?3 WHERE run_id=?1 AND item_id=?2", params![run_id, item_id, model_id])?;
            if let Some(parent) = &found.parent {
                tx.execute("UPDATE work_items SET status='update' WHERE run_id=?1 AND item_id=?2 AND status='done'", params![run_id, parent])?;
            }
            // Also the overviews that show this flow without being its parent.
            for overview in super::also_shown_in(tx, run_id, item_id)? {
                tx.execute("UPDATE work_items SET status='update' WHERE run_id=?1 AND item_id=?2 AND status='done'", params![run_id, overview])?;
            }
            Ok(WorkItem { status: "done".into(), model_id: Some(model_id.into()), ..found })
        })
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
                if !verified || !current_model_review(tx, &row, &model)? {
                    return Ok(None);
                }
                counts.push((model, errors, warnings));
            }
            Ok(Some(counts))
        })
    }

    /// Whether an overview was reviewed as what the register says it is (a flow map or a
    /// grouped overview), so that it is built and checked against the same kind.
    pub(crate) fn work_review_kind_ok(
        &self,
        run_id: &str,
        item: &WorkItem,
        model_id: &str,
    ) -> Result<(), StoreError> {
        if !item.is_overview() {
            return Ok(());
        }
        self.tx(|tx| {
            let kind: Option<String> = tx.query_row("SELECT overview_kind FROM model_reviews WHERE run_id=?1 AND model_id=?2", params![run_id, model_id], |r| r.get(0)).optional()?.flatten();
            if kind.as_deref() != Some(item.form.as_str()) {
                return Err(StoreError::Invalid(format!(
                    "{} is a {} in the register ({}). Review it with review_process_model overviewKind \"{}\"{}, then finish the item. If the sources do not support that kind, ask the user to change it with ims_request_decision and kindChange",
                    item.name, item.form_name(), item.form, item.form,
                    if item.form == "flow" { " and detailModelIds" } else { "" }
                )));
            }
            Ok(())
        })
    }

    /// Whether this model may close an item: read back, and its latest review (after the
    /// last write) found no errors.
    pub(crate) fn work_model_ready(&self, run_id: &str, model_id: &str) -> Result<(), StoreError> {
        self.tx(|tx| {
            let row = load(tx, run_id)?.ok_or(StoreError::NotFound)?;
            let verified: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM models WHERE run_id=?1 AND model_id=?2 AND verified=1)", params![run_id, model_id], |r| r.get(0))?;
            if !verified {
                return Err(StoreError::Invalid(format!("model {model_id} is not recorded as read back; read it, then record it with ims_record_model")));
            }
            if !current_model_review(tx, &row, model_id)? {
                return Err(StoreError::Invalid(format!("model {model_id} has no review after its last write; run review_process_model")));
            }
            let errors: i64 = tx.query_row("SELECT error_count FROM model_reviews WHERE run_id=?1 AND model_id=?2", params![run_id, model_id], |r| r.get(0))?;
            if errors > 0 {
                return Err(StoreError::Invalid(format!("model {model_id} has {errors} review error(s); fix them first")));
            }
            Ok(())
        })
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
            ("flow", "grouping", "detail")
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
        assert_eq!(items.iter().find(|i| i.id == "map").unwrap().form, "flow");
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
