//! Running a step of the run again, together with the steps after it. The first step starts a
//! new run, so that nothing of the old one is lost. A later step is wound back in the same run:
//! what was decided from there on no longer counts, and the models made from there on are to be
//! removed from the repository before the work starts again.

use serde::Serialize;

use super::*;

pub(crate) const UNRESOLVED: &str =
    "En ändring har oklart utfall. Välj Fortsätt så att den kontrolleras.";

pub(crate) const REDO_PHASES: [&str; 4] = ["preparation", "pilot_review", "build", "delivery"];

/// What a step was approved on, and what running it again would remove.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PhaseRecord {
    pub(crate) decisions: Vec<Value>,
    /// Models that are removed from the repository, as (id, title).
    pub(crate) models: Vec<(String, String)>,
    /// Why the step cannot be run again, when it cannot.
    pub(crate) blocked: Option<String>,
    pub(crate) new_run: bool,
    /// The step can be run again in a new repository, when the user names one.
    pub(crate) may_rename: bool,
    /// The name proposed for the new repository of a new run.
    pub(crate) name: Option<String>,
}

/// The phase a decision belongs to.
fn phase_of(purpose: &str, pilot_approved: bool) -> &'static str {
    match purpose {
        "preparation_review" | "pilot_write" => "preparation",
        "pilot_review" => "pilot_review",
        "build_write" => "build",
        "delivery_review" => "delivery",
        _ if pilot_approved => "build",
        _ => "preparation",
    }
}

/// The last decision that stays when `phase` is run again, and when it was given.
fn boundary(tx: &Transaction, run_id: &str, phase: &str) -> Result<Option<(i64, i64)>, StoreError> {
    let approved = |purpose: &str| {
        tx.query_row(
            "SELECT rowid, resolved_at FROM decisions WHERE run_id=?1 AND status='approved'
             AND json_extract(request,'$.purpose')=?2 ORDER BY rowid DESC LIMIT 1",
            params![run_id, purpose],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
    };
    Ok(match phase {
        // The pilot's permission, given on its own or along with the preparation.
        "pilot_review" => match approved("pilot_write")? {
            Some(found) => Some(found),
            None => approved("preparation_review")?,
        },
        "build" => approved("pilot_review")?,
        "delivery" => tx
            .query_row(
                "SELECT rowid - 1, requested_at FROM decisions WHERE run_id=?1
                 AND json_extract(request,'$.purpose')='delivery_review' ORDER BY rowid LIMIT 1",
                [run_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?,
        _ => None,
    })
}

/// The models the run made at or after `since`.
fn models_since(
    tx: &Transaction,
    run_id: &str,
    since: i64,
) -> Result<Vec<(String, String)>, StoreError> {
    let mut query = tx.prepare(
        "SELECT DISTINCT json_extract(o.evidence,'$.createdModelId'),
                COALESCE(m.title, o.summary)
         FROM operations o LEFT JOIN models m ON m.run_id=o.run_id
              AND m.model_id=json_extract(o.evidence,'$.createdModelId')
         WHERE o.run_id=?1 AND o.intent_at>=?2 AND o.state IN ('succeeded','reconciledApplied')
           AND json_extract(o.evidence,'$.createdModelId') IS NOT NULL
         ORDER BY o.seq",
    )?;
    Ok(query
        .query_map(params![run_id, since], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?)
}

/// `name`, then `name-2`, `name-3` …
fn next_name(name: &str) -> String {
    match name.rsplit_once('-') {
        Some((base, number)) if number.len() < 3 && number.parse::<u32>().is_ok() => {
            format!("{base}-{}", number.parse::<u32>().unwrap_or(1) + 1)
        }
        _ => format!("{name}-2"),
    }
}

fn record(tx: &Transaction, row: &Row, phase: &str) -> Result<PhaseRecord, StoreError> {
    if !REDO_PHASES.contains(&phase) || row.instruction_version != "ims-plan-v3" {
        return Err(StoreError::Invalid("unknown phase".into()));
    }
    let mut query = tx.prepare(
        "SELECT request, status, COALESCE(note,''), resolved_at FROM decisions
         WHERE run_id=?1 AND status IN ('approved','changesRequested') ORDER BY rowid",
    )?;
    let rows: Vec<(String, String, String, Option<i64>)> = query
        .query_map([&row.run_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<Result<_, _>>()?;
    let mut pilot_approved = false;
    let mut decisions = Vec::new();
    for (request, status, note, at) in rows {
        let request: Value = serde_json::from_str(&request).unwrap_or(Value::Null);
        let purpose = request["purpose"].as_str().unwrap_or("");
        if phase_of(purpose, pilot_approved) == phase {
            let labels: Vec<&Value> = request["options"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|option| &option["label"])
                .collect();
            let summary = super::decision_text::without_other_answers(
                request["summary"].as_str().unwrap_or(""),
                labels.len() < 2,
            );
            decisions.push(
                json!({"title": request["title"], "summary": summary, "options": labels,
                "status": status, "note": note, "at": at}),
            );
        }
        pilot_approved |= purpose == "pilot_review" && status == "approved";
    }
    let new_run = phase == "preparation";
    let boundary = boundary(tx, &row.run_id, phase)?;
    let models = match boundary {
        Some((_, since)) if phase != "delivery" => models_since(tx, &row.run_id, since)?,
        _ => Vec::new(),
    };
    let blocked = if matches!(
        row.state,
        RunState::Queued | RunState::Running | RunState::Stopping | RunState::Reconciling
    ) {
        Some("Körningen arbetar. Avbryt den först.".to_owned())
    } else if !new_run && boundary.is_none() {
        Some("Körningen har inte kommit till det steget.".to_owned())
    } else if !new_run && unresolved_count(tx, &row.run_id)? > 0 {
        Some(UNRESOLVED.to_owned())
    } else {
        None
    };
    let name: Option<String> = tx
        .query_row(
            "SELECT name FROM new_repository_targets WHERE run_id=?1",
            [&row.run_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(PhaseRecord {
        decisions,
        models,
        blocked,
        new_run,
        may_rename: phase == "pilot_review",
        name: name
            .filter(|_| new_run)
            .map(|name| match row.repository_id {
                Some(_) => next_name(&name),
                None => name,
            }),
    })
}

impl Store {
    pub(crate) fn phase_record(
        &self,
        run_id: &str,
        phase: &str,
    ) -> Result<PhaseRecord, StoreError> {
        self.tx(|tx| {
            let row = load(tx, run_id)?.ok_or(StoreError::NotFound)?;
            record(tx, &row, phase)
        })
    }

    /// A new run over the same sources with the same AI model. With `keep_read` it starts from
    /// what was already read out of the documents.
    pub(crate) fn redo_from_start(
        &self,
        run_id: &str,
        name: Option<&str>,
        keep_read: bool,
    ) -> Result<String, StoreError> {
        self.tx(|tx| {
            let row = load(tx, run_id)?.ok_or(StoreError::NotFound)?;
            let found = record(tx, &row, "preparation")?;
            if let Some(why) = found.blocked {
                return Err(StoreError::Invalid(why));
            }
            let now = now_ms();
            let fresh = Uuid::new_v4().to_string();
            tx.execute(
                "INSERT INTO runs (run_id, project_id, state, revision, event_seq,
                   instruction_version, source_manifest_id, agent, worker_epoch, created_at, updated_at)
                 SELECT ?1, project_id, 'queued', 0, 0, instruction_version, source_manifest_id,
                   agent, 0, ?2, ?2 FROM runs WHERE run_id=?3",
                params![fresh, now, run_id],
            )?;
            let name = name.map(str::trim).filter(|name| !name.is_empty());
            if let Some(name) = name.map(str::to_owned).or(found.name) {
                tx.execute(
                    "INSERT INTO new_repository_targets(run_id,name) VALUES (?1,?2)",
                    params![fresh, name],
                )?;
            }
            if keep_read {
                for copy in [
                    "INSERT INTO inventory_manifest(run_id,source_id,name,status,excluded_reason) SELECT ?1,source_id,name,status,excluded_reason FROM inventory_manifest WHERE run_id=?2 ORDER BY rowid",
                    "INSERT INTO source_progress(run_id,source_id,upto,complete,failed) SELECT ?1,source_id,upto,complete,failed FROM source_progress WHERE run_id=?2",
                    "INSERT INTO flow_inventory(run_id,source_id,name,flows,no_flows) SELECT ?1,source_id,name,flows,no_flows FROM flow_inventory WHERE run_id=?2 ORDER BY rowid",
                ] {
                    tx.execute(copy, params![fresh, run_id])?;
                }
            }
            let mut new = load(tx, &fresh)?.ok_or(StoreError::NotFound)?;
            commit_row(
                tx,
                &mut new,
                vec![ev(
                    "run.created",
                    Level::Info,
                    "Körs om från första steget",
                    json!({"redoOf": run_id}),
                )],
            )?;
            Ok(fresh)
        })
    }

    /// Winds the run back to the start of a later step and queues it. With a repository name
    /// the pilot step is run in a new repository of that name, and the old one is left alone.
    pub(crate) fn redo(
        &self,
        run_id: &str,
        phase: &str,
        repository: Option<&str>,
    ) -> Result<(), StoreError> {
        let repository = repository
            .map(str::trim)
            .filter(|name| !name.is_empty() && phase == "pilot_review");
        self.tx(|tx| {
            let mut row = load(tx, run_id)?.ok_or(StoreError::NotFound)?;
            // What was being written to the old repository does not matter in a new one.
            if repository.is_some() {
                tx.execute(
                    "UPDATE operations SET state='failed' WHERE run_id=?1 AND state IN ('intent','unknown')",
                    [run_id],
                )?;
            }
            let found = record(tx, &row, phase)?;
            if let Some(why) = found.blocked {
                return Err(StoreError::Invalid(why));
            }
            let (kept, _) = boundary(tx, run_id, phase)?
                .filter(|_| !found.new_run)
                .ok_or_else(|| StoreError::Invalid("unknown phase".into()))?;
            // A new repository takes the pilot's permission anew, from the preparation.
            let kept = match repository {
                Some(_) => tx.query_row(
                    "SELECT rowid FROM decisions WHERE run_id=?1 AND status='approved'
                     AND json_extract(request,'$.purpose')='preparation_review'
                     ORDER BY rowid DESC LIMIT 1",
                    [run_id],
                    |r| r.get(0),
                )?,
                None => kept,
            };
            tx.execute(
                "UPDATE decisions SET status='superseded' WHERE run_id=?1 AND rowid>?2",
                params![run_id, kept],
            )?;
            if repository.is_some() {
                for table in ["models", "model_reviews", "redo_deletes"] {
                    tx.execute(&format!("DELETE FROM {table} WHERE run_id=?1"), [run_id])?;
                }
            }
            for (model, title) in found.models.iter().filter(|_| repository.is_none()) {
                tx.execute(
                    "INSERT OR IGNORE INTO redo_deletes(run_id,model_id,title) VALUES (?1,?2,?3)",
                    params![run_id, model, title],
                )?;
                for table in ["models", "model_reviews"] {
                    tx.execute(
                        &format!("DELETE FROM {table} WHERE run_id=?1 AND model_id=?2"),
                        params![run_id, model],
                    )?;
                }
            }
            let undone: &[&str] = match phase {
                "pilot_review" => &[
                    "pilot_build",
                    "pilot_approval",
                    "build",
                    "review",
                    "delivery",
                ],
                "build" => &["build", "review", "delivery"],
                _ => &["review", "delivery"],
            };
            for item in undone {
                tx.execute(
                    "DELETE FROM plan_evidence WHERE run_id=?1 AND item_id=?2",
                    params![run_id, item],
                )?;
            }
            for table in [
                "translation_reviews",
                "document_reviews",
                "coverage_reviews",
                "navigation_reviews",
                "delivery_approvals",
                "transcripts",
            ] {
                tx.execute(&format!("DELETE FROM {table} WHERE run_id=?1"), [run_id])?;
            }
            // The work list is made anew from the register once the pilot is approved.
            if phase != "delivery" {
                tx.execute("DELETE FROM work_items WHERE run_id=?1", [run_id])?;
            }
            if phase == "pilot_review" {
                tx.execute(
                    "UPDATE pilot_scope SET create_op=NULL, model_id=NULL WHERE run_id=?1",
                    [run_id],
                )?;
            }
            if let Some(name) = repository {
                let languages = decided_languages(tx, run_id)?;
                let new = NewRepository {
                    name: name.to_owned(),
                    primary_locale: languages
                        .first()
                        .cloned()
                        .ok_or_else(|| StoreError::Invalid("no languages are decided".into()))?,
                    secondary_locale: languages.get(1).cloned(),
                };
                tx.execute(
                    "INSERT INTO new_repository_targets(run_id,name) VALUES (?1,?2)
                     ON CONFLICT(run_id) DO UPDATE SET name=excluded.name",
                    params![run_id, name],
                )?;
                tx.execute(
                    "INSERT INTO provisions (run_id, request, sent) VALUES (?1,?2,0)
                     ON CONFLICT(run_id) DO UPDATE SET request=excluded.request, sent=0",
                    params![run_id, json_text(&new)],
                )?;
                release(tx, run_id)?;
                row.repository_id = None;
                // The pilot the user chose is approved again, also when it was asked for on
                // its own: its permission then comes with the new repository.
                tx.execute(
                    "UPDATE decisions SET request=json_set(request,'$.pilotTitle',
                       (SELECT title FROM pilot_scope WHERE run_id=?1))
                     WHERE rowid=?2 AND json_extract(request,'$.pilotTitle') IS NULL
                       AND EXISTS(SELECT 1 FROM pilot_scope WHERE run_id=?1)",
                    params![run_id, kept],
                )?;
            } else if let Some(repository) = row.repository_id.clone() {
                reserve(tx, &row, &repository)?;
            }
            row.pending_decision = None;
            row.stop_info = None;
            row.step = None;
            row.state = RunState::Queued;
            row.worker_epoch += 1;
            let mut events = vec![ev(
                "run.redo",
                Level::Info,
                "Kör om ett steg och de efter",
                json!({"phase": phase, "removedModels": found.models.len()}),
            )];
            // The permission the kept approval gave holds again.
            if repository.is_some() {
                // Granted when the new repository has been created.
                row.mandate = None;
            } else if phase == "pilot_review" {
                let request: String = tx.query_row(
                    "SELECT request FROM decisions WHERE rowid=?1",
                    [kept],
                    |r| r.get(0),
                )?;
                let grant: PendingDecision = serde_json::from_str(&request)
                    .map_err(|_| StoreError::Invalid("the approval cannot be read".into()))?;
                row.mandate = grant
                    .repository_id
                    .clone()
                    .filter(|_| !grant.classes.is_empty())
                    .map(|repository_id| Mandate {
                        decision_id: grant.decision_id.clone(),
                        repository_id,
                        classes: with_lock(&grant.classes),
                        area: grant.area.clone(),
                        revision_only: false,
                    });
            } else if phase == "build" {
                row.mandate = None;
                grant_build(tx, &mut row, &mut events)?;
            }
            commit_row(tx, &mut row, events)
        })
    }

    /// The models still to be removed before a step is run again.
    pub(crate) fn pending_deletes(
        &self,
        run_id: &str,
    ) -> Result<Vec<(String, String)>, StoreError> {
        self.tx(|tx| {
            let mut query =
                tx.prepare("SELECT model_id, title FROM redo_deletes WHERE run_id=?1")?;
            Ok(query
                .query_map([run_id], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?)
        })
    }

    pub(crate) fn deleted(&self, run_id: &str, model_id: &str) -> Result<(), StoreError> {
        self.tx(|tx| {
            tx.execute(
                "DELETE FROM redo_deletes WHERE run_id=?1 AND model_id=?2",
                params![run_id, model_id],
            )?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_run_gets_the_next_repository_name() {
        assert_eq!(next_name("T7-9"), "T7-10");
        assert_eq!(next_name("Ledning"), "Ledning-2");
    }
}
