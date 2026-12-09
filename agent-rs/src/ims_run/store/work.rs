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
    /// todo, active, done, or update (an overview whose processes have grown since it was built).
    pub(crate) status: String,
    pub(crate) model_id: Option<String>,
}

fn item(r: &rusqlite::Row) -> rusqlite::Result<WorkItem> {
    Ok(WorkItem { id: r.get(0)?, kind: r.get(1)?, name: r.get(2)?, parent: r.get(3)?, band: r.get(4)?, status: r.get(5)?, model_id: r.get(6)? })
}

const COLUMNS: &str = "item_id, kind, name, parent, band, status, model_id";

impl Store {
    /// Adds the register's processes that are not on the list yet. `built` is the pilot's
    /// process and model, which are done already.
    pub(crate) fn seed_work_items(&self, run_id: &str, processes: &[Value], built: Option<(&str, &str)>) -> Result<(), StoreError> {
        self.tx(|tx| {
            for (position, process) in processes.iter().enumerate() {
                let text = |key: &str| process.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
                let (Some(id), Some(kind)) = (text("id"), text("level")) else { continue };
                let pilot = built.filter(|(process, _)| *process == id).map(|(_, model)| model);
                tx.execute(
                    "INSERT OR IGNORE INTO work_items (run_id, item_id, position, kind, name, parent, band, status, model_id) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                    params![run_id, id, position as i64, kind, text("name").unwrap_or(id), text("parent"), text("band"), if pilot.is_some() { "done" } else { "todo" }, pilot],
                )?;
            }
            Ok(())
        })
    }

    pub(crate) fn work_items(&self, run_id: &str) -> Result<Vec<WorkItem>, StoreError> {
        self.tx(|tx| {
            let mut query = tx.prepare(&format!("SELECT {COLUMNS} FROM work_items WHERE run_id=?1 ORDER BY position"))?;
            Ok(query.query_map([run_id], item)?.collect::<Result<_, _>>()?)
        })
    }

    pub(crate) fn active_work_item(&self, run_id: &str) -> Result<Option<WorkItem>, StoreError> {
        self.tx(|tx| Ok(tx.query_row(&format!("SELECT {COLUMNS} FROM work_items WHERE run_id=?1 AND status='active'"), [run_id], item).optional()?))
    }

    /// The item the run works on. Without `wanted`: the active one, else the next level 1
    /// process, else an overview that needs work. None when everything is done.
    pub(crate) fn start_work_item(&self, run_id: &str, wanted: Option<&str>) -> Result<Option<WorkItem>, StoreError> {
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
                None => match select("AND kind='L1' AND status='todo' ORDER BY position LIMIT 1", &[&run_id])? {
                    Some(found) => Some(found),
                    None => match select("AND status='update' ORDER BY position LIMIT 1", &[&run_id])? {
                        Some(found) => Some(found),
                        None => select("AND status='todo' ORDER BY position LIMIT 1", &[&run_id])?,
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
    pub(crate) fn finish_work_item(&self, run_id: &str, item_id: &str, model_id: &str) -> Result<WorkItem, StoreError> {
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
            Ok(WorkItem { status: "done".into(), model_id: Some(model_id.into()), ..found })
        })
    }

    /// The latest review of every model the run has recorded: model, errors, warnings. None
    /// when a model has no current review or is not read back.
    pub(crate) fn model_review_counts(&self, run_id: &str) -> Result<Option<Vec<ModelCounts>>, StoreError> {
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
            json!({"id": "map", "name": "Huvudprocesskarta", "level": "L0"}),
            json!({"id": "sales", "name": "Sälja", "level": "L1", "parent": "map", "band": "core"}),
            json!({"id": "delivery", "name": "Leverera", "level": "L1", "parent": "map", "band": "core"}),
            json!({"id": "it", "name": "IT", "level": "L1", "parent": "map", "band": "support"}),
        ]
    }

    fn ids(store: &Store) -> Vec<(String, String)> {
        store.work_items("run").unwrap().into_iter().map(|i| (i.id, i.status)).collect()
    }

    #[test]
    fn the_pilot_is_done_and_the_processes_come_one_at_a_time_before_the_overview() {
        let store = Store::open_memory();
        store.seed_work_items("run", &register(), Some(("sales", "model-sales"))).unwrap();
        store.seed_work_items("run", &register(), None).unwrap(); // repeating changes nothing
        assert_eq!(ids(&store).len(), 4);
        assert_eq!(store.work_items("run").unwrap().iter().find(|i| i.id == "sales").unwrap().model_id.as_deref(), Some("model-sales"));

        let first = store.start_work_item("run", None).unwrap().unwrap();
        assert_eq!(first.id, "delivery", "the pilot is done; the next process in register order");
        assert_eq!(store.start_work_item("run", None).unwrap().unwrap().id, "delivery", "asking again returns the active item");
        assert!(store.start_work_item("run", Some("it")).is_err(), "another item cannot start while one is active");
        store.finish_work_item("run", "delivery", "model-delivery").unwrap();
        assert_eq!(store.start_work_item("run", None).unwrap().unwrap().id, "it");
        store.finish_work_item("run", "it", "model-it").unwrap();
        assert_eq!(store.start_work_item("run", None).unwrap().unwrap().id, "map", "the overview after its processes");
        store.finish_work_item("run", "map", "model-map").unwrap();
        assert!(store.start_work_item("run", None).unwrap().is_none());
    }

    #[test]
    fn an_overview_can_start_early_and_needs_work_when_a_process_is_finished_later() {
        let store = Store::open_memory();
        store.seed_work_items("run", &register(), Some(("sales", "model-sales"))).unwrap();
        assert_eq!(store.start_work_item("run", Some("map")).unwrap().unwrap().id, "map");
        store.finish_work_item("run", "map", "model-map").unwrap();
        store.start_work_item("run", None).unwrap();
        store.finish_work_item("run", "delivery", "model-delivery").unwrap();
        let status = |id: &str| ids(&store).into_iter().find(|(item, _)| item == id).unwrap().1;
        assert_eq!(status("map"), "update");
        assert_eq!(store.start_work_item("run", None).unwrap().unwrap().id, "it", "processes still come first");
        store.finish_work_item("run", "it", "model-it").unwrap();
        assert_eq!(store.start_work_item("run", None).unwrap().unwrap().id, "map", "an overview that needs work is next");
    }

    #[test]
    fn only_the_active_item_can_be_finished_and_a_built_one_cannot_start() {
        let store = Store::open_memory();
        store.seed_work_items("run", &register(), Some(("sales", "model-sales"))).unwrap();
        assert!(store.finish_work_item("run", "delivery", "m").is_err());
        assert!(store.start_work_item("run", Some("sales")).is_err());
        assert!(store.start_work_item("run", Some("nope")).is_err());
    }
}
