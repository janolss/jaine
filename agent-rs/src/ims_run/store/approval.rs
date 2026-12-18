//! A user decision and the record of that decision are separate. A missing
//! record must never cause the agent to ask for the same approval twice.
use super::*;

fn last_answer(tx: &Transaction, run: &str) -> Result<Option<(PendingDecision, i64)>, StoreError> {
    let answer: Option<(String, String, Option<i64>)> = tx
        .query_row(
            "SELECT request,status,resolved_at FROM decisions WHERE run_id=?1
         AND json_extract(request,'$.purpose')='pilot_review' AND status IN ('approved','changesRequested')
         ORDER BY requested_at DESC,rowid DESC LIMIT 1",
            [run],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((raw, status, Some(at))) = answer else {
        return Ok(None);
    };
    if status != "approved" {
        return Ok(None);
    }
    let decision = serde_json::from_str(&raw)
        .map_err(|_| StoreError::Storage("invalid stored decision".into()))?;
    Ok(Some((decision, at)))
}

fn current(tx: &Transaction, row: &Row) -> Result<Option<PendingDecision>, StoreError> {
    let Some((answer, at)) = last_answer(tx, &row.run_id)? else {
        return Ok(None);
    };
    let items = plan_items(tx, row)?;
    for item in ["repository_setup", "pilot_build"] {
        if !items.iter().any(|i| {
            i.id == item
                && i.status == "done"
                && i.artifact_id
                    .as_ref()
                    .is_some_and(|id| answer.evidence.contains(id))
        }) {
            return Ok(None);
        }
    }
    // A changed target, a later write or an unknown outcome needs its own assessment.
    let changed: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM operations WHERE run_id=?1 AND class!='lock'
         AND (state IN ('intent','unknown') OR (finished_at>?2 AND
         (state IN ('succeeded','reconciledApplied') OR json_extract(evidence,'$.mayBePartial')=1))))",
        params![row.run_id,at], |r|r.get(0),
    )?;
    if changed
        || answer
            .repository_id
            .as_ref()
            .is_some_and(|repo| Some(repo) != row.repository_id.as_ref())
    {
        return Ok(None);
    }
    Ok(Some(answer))
}

pub(super) fn reject_repeat(
    tx: &Transaction,
    row: &Row,
    request: &DecisionRequest,
) -> Result<(), StoreError> {
    if request
        .repository_id
        .as_ref()
        .is_some_and(|id| Some(id) != row.repository_id.as_ref())
    {
        return Ok(());
    }
    if let Some(answer) = current(tx, row)? {
        return Err(StoreError::Invalid(format!(
            "pilot_review already approved on the current evidence ({}). Do not ask again. pilot_approval is the record of that decision. Document outstanding feedback if needed, then request build_write for the remaining work.",
            answer.decision_id
        )));
    }
    Ok(())
}

// Only retire an unambiguous duplicate left by an older agent. Keep its audit
// trail, never turn it into a second approval or confer write permissions.
pub(super) fn retire_duplicate(
    tx: &Transaction,
    row: &mut Row,
    events: &mut Vec<NewEvent>,
) -> Result<(), StoreError> {
    let Some(p) = row.pending_decision.as_ref() else {
        return Ok(());
    };
    if row.instruction_version != "ims-plan-v3"
        || p.purpose.as_deref() != Some("pilot_review")
        || !p.classes.is_empty()
        || p.new_repository.is_some()
        || !p.options.is_empty()
        || p.kind_change.is_some()
        || row.mandate.is_some()
        || unresolved_count(tx, &row.run_id)? != 0
    {
        return Ok(());
    }
    let Some(answer) = current(tx, row)? else {
        return Ok(());
    };
    if p.repository_id != answer.repository_id
        || p.languages != answer.languages
        || p.area != answer.area
        || !answer.evidence.iter().all(|id| p.evidence.contains(id))
        || p.evidence
            .iter()
            .any(|id| id != &answer.decision_id && !answer.evidence.contains(id))
    {
        return Ok(());
    }
    let retired = tx.execute(
        "UPDATE decisions SET status='superseded',resolved_at=?3
         WHERE run_id=?1 AND decision_id=?2 AND status='pending'",
        params![row.run_id, p.decision_id, now_ms()],
    )?;
    if retired != 1 {
        return Err(StoreError::Stale);
    }
    events.push(ev(
        "decision.superseded",
        Level::Info,
        "Dubblett borttagen. Det tidigare pilotgodkännandet gäller fortfarande.",
        json!({"decisionId":p.decision_id,"approvedDecisionId":answer.decision_id}),
    ));
    row.pending_decision = None;
    Ok(())
}

// Called in the same transaction as the approval or explicit resume. Leave
// comments and requested changes for the agent to document with their outcomes.
pub(super) fn record(
    tx: &Transaction,
    row: &Row,
    events: &mut Vec<NewEvent>,
) -> Result<(), StoreError> {
    if row.instruction_version != "ims-plan-v3" || row.pending_decision.is_some() {
        return Ok(());
    }
    let Some(answer) = current(tx, row)? else {
        return Ok(());
    };
    let has_record: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM plan_evidence WHERE run_id=?1 AND item_id='pilot_approval')",
        [&row.run_id],
        |r| r.get(0),
    )?;
    if has_record {
        return Ok(());
    }
    let feedback:bool=tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM decisions WHERE run_id=?1 AND json_extract(request,'$.purpose')='pilot_review'
         AND (status='changesRequested' OR trim(coalesce(note,''))!=''))
         OR EXISTS(SELECT 1 FROM run_messages WHERE run_id=?1 AND at >=
          (SELECT min(requested_at) FROM decisions WHERE run_id=?1 AND json_extract(request,'$.purpose')='pilot_review'))",
        [&row.run_id], |r|r.get(0),
    )?;
    if feedback {
        return Ok(());
    }
    let pilot = current_evidence(tx, row, "pilot_build")?;
    let content = json!({"pilotBuildArtifactId":pilot,"pilotReviewDecisionId":answer.decision_id,
        "feedbackDecisionIds":[],"feedbackMessageSeqs":[],"decisions":[]});
    let id = Uuid::new_v4().to_string();
    let name = "pilot-approval";
    let version: i64 = tx.query_row(
        "SELECT coalesce(max(version),0)+1 FROM artifacts WHERE run_id=?1 AND name=?2",
        params![row.run_id, name],
        |r| r.get(0),
    )?;
    tx.execute(
        "INSERT INTO artifacts(artifact_id,run_id,name,kind,version,content,source_refs,at)
        VALUES(?1,?2,?3,'decision',?7,?4,?5,?6)",
        params![
            id,
            row.run_id,
            name,
            content.to_string(),
            json!([pilot]).to_string(),
            now_ms(),
            version
        ],
    )?;
    tx.execute(
        "INSERT INTO plan_evidence(run_id,item_id,artifact_id) VALUES(?1,'pilot_approval',?2)",
        params![row.run_id, id],
    )?;
    validate_pilot_decisions(tx, row)?;
    events.push(ev(
        "evidence.auto",
        Level::Info,
        "Pilotgodkännandet dokumenterades automatiskt",
        json!({"itemId":"pilot_approval","artifactId":id,"decisionId":answer.decision_id}),
    ));
    Ok(())
}

#[cfg(test)]
impl Store {
    pub(crate) fn bind_test_pilot(&self, run: &str, model: &str) {
        self.tx(|tx| {
            tx.execute(
                "UPDATE pilot_scope SET model_id=?2 WHERE run_id=?1",
                params![run, model],
            )?;
            Ok(())
        })
        .unwrap();
    }

    pub(crate) fn simulate_pending_repeat(&self, run: &str) {
        self.mutate(run,|tx,row|{
            let (mut duplicate,_)=last_answer(tx,run)?.unwrap();
            duplicate.evidence.push(duplicate.decision_id.clone());
            duplicate.decision_id=Uuid::new_v4().to_string();
            duplicate.requested_at=now_ms();
            tx.execute("DELETE FROM plan_evidence WHERE run_id=?1 AND item_id='pilot_approval'",[run])?;
            tx.execute("INSERT INTO decisions(decision_id,run_id,request,evidence_revision,status,requested_at)
                VALUES(?1,?2,?3,?4,'pending',?5)",params![duplicate.decision_id,run,json_text(&duplicate),row.revision,duplicate.requested_at])?;
            row.pending_decision=Some(duplicate);
            row.state=RunState::WaitingForDecision;
            Ok(((),vec![]))
        }).unwrap();
    }
}
