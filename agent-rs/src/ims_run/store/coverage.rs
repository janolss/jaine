//! Coverage belongs to the immutable source manifest, never to the model's narrative.
use super::*;
use rusqlite::OptionalExtension;

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Coverage {
    total: usize,
    with_flows: usize,
    without_flows: usize,
    excluded: usize,
    unreadable: usize,
    started: usize,
    pending: usize,
    inventoried: usize,
    accounted: usize,
    exceptions: Vec<Value>,
    next: Vec<Value>,
    pub(crate) summary: String,
}

impl Coverage {
    pub(crate) fn details(&self) -> String {
        let mut out = self.summary.clone();
        for entry in &self.exceptions {
            out.push_str(&format!("\n- {} — {}", entry["name"], entry["reason"]));
        }
        out
    }
}

pub(super) fn report(tx: &Transaction, run: &str) -> Result<Option<Coverage>, StoreError> {
    let mut stmt = tx.prepare(
        "SELECT m.source_id,m.name,m.status,m.excluded_reason,p.upto,p.complete,p.failed,json_array_length(i.flows)
        FROM inventory_manifest m LEFT JOIN source_progress p USING(run_id,source_id)
        LEFT JOIN flow_inventory i USING(run_id,source_id) WHERE m.run_id=?1 ORDER BY m.rowid",
    )?;
    let mut rows = stmt.query([run])?;
    let mut c = Coverage::default();
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let name: String = row.get(1)?;
        let status: String = row.get(2)?;
        let reason: Option<String> = row.get(3)?;
        let upto = row.get::<_, Option<i64>>(4)?.unwrap_or_default();
        let complete = row.get::<_, Option<bool>>(5)?.unwrap_or_default();
        let failed = row.get::<_, Option<bool>>(6)?.unwrap_or_default();
        let flows: Option<i64> = row.get(7)?;
        c.total += 1;
        if status != "readable" {
            c.unreadable += 1;
            c.exceptions
                .push(json!({"sourceId":id,"name":name,"reason":format!("Ej läsbar ({status})")}));
        } else if let Some(reason) = reason {
            c.excluded += 1;
            c.exceptions
                .push(json!({"sourceId":id,"name":name,"reason":reason}));
        } else if let Some(flows) = flows.filter(|_| complete) {
            if flows == 0 {
                c.without_flows += 1;
            } else {
                c.with_flows += 1;
            }
        } else {
            if complete || upto > 0 || failed {
                c.started += 1;
            } else {
                c.pending += 1;
            }
            if c.next.len() < 10 {
                c.next.push(json!({"sourceId":id,"name":name,"offset":upto,"complete":complete,"retry":failed}));
            }
        }
    }
    if c.total == 0 {
        return Ok(None);
    }
    c.inventoried = c.with_flows + c.without_flows;
    c.accounted = c.inventoried + c.excluded + c.unreadable;
    c.summary = format!(
        "Källor: {} av {} inventerade ({} med flöden, {} utan). {} undantagna, {} oläsbara, {} påbörjade, {} kvar. {} av {} redovisade.",
        c.inventoried,
        c.total,
        c.with_flows,
        c.without_flows,
        c.excluded,
        c.unreadable,
        c.started,
        c.pending,
        c.accounted,
        c.total
    );
    Ok(Some(c))
}

pub(super) fn check(tx: &Transaction, run: &str) -> Result<(), StoreError> {
    if let Some(c) = report(tx, run)?
        && c.accounted != c.total
    {
        return Err(StoreError::Invalid(format!(
            "{} Finish inventory or justify each exception with ims_source_coverage. Next: {}",
            c.summary, c.next[0]
        )));
    }
    Ok(())
}

pub(super) fn preparation_approved(tx: &Transaction, run: &str) -> Result<bool, StoreError> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM decisions WHERE run_id=?1 AND status='approved'
          AND json_extract(request,'$.purpose')='preparation_review')",
        [run],
        |r| r.get(0),
    )?)
}

impl Store {
    pub(crate) fn remember_manifest(
        &self,
        run: &str,
        epoch: i64,
        sources: &[inventory::SourceEntry],
    ) -> Result<(), StoreError> {
        self.tx(|tx| {
            let row = load(tx, run)?.ok_or(StoreError::NotFound)?;
            if row.worker_epoch != epoch {
                return Err(StoreError::Invalid("stale worker".into()));
            }
            if row.instruction_version == "ims-plan-v3" {
                let mut insert = tx.prepare(
                    "INSERT OR IGNORE INTO inventory_manifest(run_id,source_id,name,status)
                     VALUES(?1,?2,?3,?4)",
                )?;
                for source in sources {
                    insert.execute(params![run, source.source_id, source.name, source.status])?;
                }
            }
            Ok(())
        })
    }

    pub(crate) fn current_source_details(
        &self,
        run: &str,
        artifact: &str,
    ) -> Result<Option<String>, StoreError> {
        self.tx(|tx| {
            let current: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM plan_evidence
                 WHERE run_id=?1 AND item_id='sources' AND artifact_id=?2)",
                params![run, artifact],
                |r| r.get(0),
            )?;
            if current {
                return Ok(report(tx, run)?.map(|c| c.details()));
            }
            Ok(None)
        })
    }

    /// Where the run is before the work list takes over, as a line for the user. The model
    /// reports steps only now and then, so JAIne says this itself.
    pub(crate) fn stage(&self, run: &str) -> Option<String> {
        self.tx(|tx| {
            let listed: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM work_items WHERE run_id=?1)",
                [run],
                |r| r.get(0),
            )?;
            let pilot_approved: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM decisions WHERE run_id=?1 AND status='approved'
                  AND json_extract(request,'$.purpose')='pilot_review')",
                [run],
                |r| r.get(0),
            )?;
            if listed || pilot_approved {
                return Ok(None);
            }
            if preparation_approved(tx, run)? {
                return Ok(Some("Bygger piloten".to_owned()));
            }
            Ok(report(tx, run)?.map(|c| {
                if c.pending + c.started > 0 {
                    format!("Inventerar källor: {} av {}", c.accounted, c.total)
                } else {
                    "Gör processregister och förberedelser".to_owned()
                }
            }))
        })
        .ok()
        .flatten()
    }

    pub(crate) fn coverage(&self, run: &str) -> Result<Option<Coverage>, StoreError> {
        self.tx(|tx| report(tx, run))
    }

    /// The path of every source in the folder, excluded ones included.
    pub(crate) fn source_names(&self, run: &str) -> Result<Vec<String>, StoreError> {
        self.tx(|tx| {
            Ok(tx
                .prepare("SELECT name FROM inventory_manifest WHERE run_id=?1 ORDER BY rowid")?
                .query_map([run], |r| r.get(0))?
                .collect::<Result<_, _>>()?)
        })
    }

    /// Whether the run has put the source files into this repository.
    pub(crate) fn documents_registered(&self, run: &str, repository: &str) -> bool {
        self.tx(|tx| {
            Ok(tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM events WHERE run_id=?1 AND kind='documents.registered'
                 AND json_extract(data,'$.repositoryId')=?2)",
                params![run, repository],
                |r| r.get::<_, bool>(0),
            )?)
        })
        .unwrap_or(false)
    }

    pub(crate) fn excluded_sources(
        &self,
        run: &str,
    ) -> Result<std::collections::HashSet<String>, StoreError> {
        self.tx(|tx|Ok(tx.prepare("SELECT source_id FROM inventory_manifest WHERE run_id=?1 AND excluded_reason IS NOT NULL")?
            .query_map([run],|r|r.get(0))?.collect::<Result<_,_>>()?))
    }

    pub(crate) fn exclude_source(
        &self,
        run: &str,
        epoch: i64,
        id: &str,
        reason: Option<&str>,
    ) -> Result<(), StoreError> {
        if reason.is_some_and(|s| s.trim().is_empty() || s.chars().count() > 500) {
            return Err(StoreError::Invalid(
                "give a reason in 1–500 characters".into(),
            ));
        }
        self.owned(run, epoch, &[RunState::Running], |tx, row| {
            if row.mandate.is_some() || preparation_approved(tx,run)? {
                return Err(StoreError::Invalid("preparation already approved".into()));
            }
            // A template may be excluded after it was read: its name already says what it is.
            let template = tx
                .query_row(
                    "SELECT name FROM inventory_manifest WHERE run_id=?1 AND source_id=?2",
                    params![run, id],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
                .is_some_and(|name| super::super::inventory::deferred(&name));
            let changed = tx.execute(
                "UPDATE inventory_manifest SET excluded_reason=?3
                 WHERE run_id=?1 AND source_id=?2 AND status='readable'
                 AND (?4 OR NOT EXISTS(SELECT 1 FROM source_progress WHERE run_id=?1 AND source_id=?2 AND (complete OR upto>0)))
                 AND NOT EXISTS(SELECT 1 FROM flow_inventory WHERE run_id=?1 AND source_id=?2)
                 AND (?3 IS NOT NULL OR excluded_reason IS NOT NULL)",
                params![run, id, reason, template],
            )?;
            if changed == 0 {
                return Err(StoreError::Invalid("only unread sources, templates and archived documents can be excluded or reopened, and none that is inventoried. Record a source you have read with ims_flow_inventory, giving noFlows if it describes no work".into()));
            }
            let message = if reason.is_some() { "Källan undantogs" } else { "Källan återöppnades" };
            Ok(((), vec![ev("inventory.exception", Level::Info, message, json!({"sourceId":id,"reason":reason}))]))
        }).map(|_| ())
    }
}
