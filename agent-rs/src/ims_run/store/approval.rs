//! A user decision and the record of that decision are separate. A missing
//! record must never cause the agent to ask for the same approval twice.
use super::*;

pub(super) fn last_answer(
    tx: &Transaction,
    run: &str,
    purpose: &str,
) -> Result<Option<(PendingDecision, i64)>, StoreError> {
    let answer: Option<(String, String, Option<i64>)> = tx
        .query_row(
            "SELECT request,status,resolved_at FROM decisions WHERE run_id=?1
         AND json_extract(request,'$.purpose')=?2 AND status IN ('approved','changesRequested')
         ORDER BY requested_at DESC,rowid DESC LIMIT 1",
            params![run, purpose],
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

pub(super) fn current(tx: &Transaction, row: &Row) -> Result<Option<PendingDecision>, StoreError> {
    let Some((answer, at)) = last_answer(tx, &row.run_id, "pilot_review")? else {
        return Ok(None);
    };
    if !same_evidence(tx, row, &answer, "pilot_review")? {
        return Ok(None);
    }
    // A changed target, a later write or an unknown outcome needs its own assessment.
    let changed: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM operations WHERE run_id=?1 AND class!='lock'
         AND (state IN ('intent','unknown') OR (finished_at>?2 AND
         (touches IS NULL OR EXISTS(SELECT 1 FROM json_each(touches) WHERE value=
             (SELECT model_id FROM pilot_scope WHERE run_id=?1))) AND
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

// A mandate may be reused only within its actual scope. A narrower description
// supplied by the agent does not restrict an existing unrestricted mandate.
fn covers(m: &Mandate, repo: Option<&str>, classes: &[ToolClass], area: Option<&str>) -> bool {
    !m.revision_only
        && repo == Some(m.repository_id.as_str())
        && (m.area.is_none() || m.area.as_deref() == area)
        && classes.iter().all(|c| m.classes.contains(c))
}

fn same_evidence(
    tx: &Transaction,
    row: &Row,
    answer: &PendingDecision,
    purpose: &str,
) -> Result<bool, StoreError> {
    let items = plan_items(tx, row)?;
    for item in required_items(purpose).unwrap_or_default() {
        if !items.iter().any(|i| {
            i.id == *item
                && i.status == "done"
                && i.artifact_id
                    .as_ref()
                    .is_some_and(|id| answer.evidence.contains(id))
        }) {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn build_started(tx: &Transaction, row: &Row) -> Result<bool, StoreError> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM decisions WHERE run_id=?1 AND status='approved'
         AND json_extract(request,'$.purpose')='build_write')",
        [&row.run_id],
        |r| r.get(0),
    )?)
}

// Check the transition when asking AND when answering. Never apply this to
// use of an existing mandate: validating a write is not a request for a new one.
pub(super) fn check_transition(
    tx: &Transaction,
    row: &Row,
    request: &DecisionRequest,
    purpose: Option<&str>,
) -> Result<(), StoreError> {
    let Some(purpose) = purpose else {
        return Ok(());
    };
    let refuse = |why: &str| Err(StoreError::Invalid(why.into()));
    // A later preparation review would take the build mandate away, whether answered yes or no.
    if purpose == "preparation_review" && build_started(tx, row)? {
        return Err(StoreError::Invalid("the preparation is approved and the build is under way: do not ask for a preparation review again. Go on with ims_work_item; if a write is refused for lack of a mandate, ask with purpose build_write".into()));
    }
    if purpose == "pilot_write" {
        if build_started(tx, row)? {
            return refuse(
                "The build has already been approved. Never request pilot_write for work items. Continue the current item using the build mandate. Only request build_write if the existing mandate no longer covers the work.",
            );
        }
        if current(tx, row)?.is_some() {
            return refuse(
                "The pilot is already approved. Use build_write for the remaining work, not pilot_write.",
            );
        }
    }
    if request.new_repository.is_some()
        || request
            .repository_id
            .as_ref()
            .is_some_and(|id| Some(id) != row.repository_id.as_ref())
    {
        return Ok(());
    }
    let Some((answer, _)) = last_answer(tx, &row.run_id, purpose)? else {
        return Ok(());
    };
    if !same_evidence(tx, row, &answer, purpose)? {
        return Ok(());
    }
    match purpose {
        "preparation_review"
            if request.repository_id == answer.repository_id && answer.new_repository.is_none() =>
        {
            refuse(
                "The preparation is already approved on these versions. Continue to the next outstanding step.",
            )
        }
        "pilot_write" | "build_write"
            if row.mandate.as_ref().is_some_and(|m| {
                m.decision_id == answer.decision_id
                    && covers(
                        m,
                        request.repository_id.as_deref(),
                        &request.classes,
                        request.area.as_deref(),
                    )
            }) =>
        {
            refuse(
                "The current mandate already covers these writes. Call the working tool directly. Do not ask for permission per work item.",
            )
        }
        "pilot_review" if current(tx, row)?.is_some() => refuse(&format!(
            "pilot_review already approved on the current evidence ({}). Do not ask again. Document outstanding feedback if needed. Use the existing build mandate or request build_write if missing.",
            answer.decision_id
        )),
        "delivery_review" if delivery_approval_current(tx, row)? => {
            refuse("The current delivery is already approved. Finish with ims_complete.")
        }
        _ => Ok(()),
    }
}

fn covered_build(
    tx: &Transaction,
    row: &Row,
    p: &PendingDecision,
) -> Result<Option<String>, StoreError> {
    let Some(m) = &row.mandate else {
        return Ok(None);
    };
    if !matches!(p.purpose.as_deref(), Some("pilot_write" | "build_write"))
        || p.classes.is_empty()
        || !covers(m, p.repository_id.as_deref(), &p.classes, p.area.as_deref())
    {
        return Ok(None);
    }
    let Some((answer, _)) = last_answer(tx, &row.run_id, "build_write")? else {
        return Ok(None);
    };
    if answer.decision_id != m.decision_id
        || answer.repository_id != row.repository_id
        || p.repository_id != row.repository_id
        || p.languages != answer.languages
        || p.repository_name != answer.repository_name
    {
        return Ok(None);
    }
    // A changed pilot, stale plan or missing evidence must not be auto-resolved.
    match validate_plan_decision(tx, row, &answer.as_request(), Some("build_write")) {
        Ok(()) => Ok(Some(answer.decision_id)),
        Err(StoreError::Invalid(_)) => Ok(None),
        Err(e) => Err(e),
    }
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
        || p.new_repository.is_some()
        || !p.options.is_empty()
        || p.kind_change.is_some()
        || unresolved_count(tx, &row.run_id)? != 0
    {
        return Ok(());
    }
    let (approved_id, message) = if let Some(id) = covered_build(tx, row, p)? {
        (id, "Dubblett borttagen.")
    } else {
        // The build the approved pilot let start is no permission the duplicate could add to.
        let build_mandate = match &row.mandate {
            Some(m) => tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM decisions WHERE decision_id=?1 AND status='approved'
                 AND json_extract(request,'$.purpose')='build_write')",
                [&m.decision_id],
                |r| r.get(0),
            )?,
            None => false,
        };
        if p.purpose.as_deref() != Some("pilot_review")
            || !p.classes.is_empty()
            || (row.mandate.is_some() && !build_mandate)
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
        (answer.decision_id, "Dubblett borttagen.")
    };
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
        message,
        json!({"decisionId":p.decision_id,"approvedDecisionId":approved_id}),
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
        "Pilotgodkännande sparat",
        json!({"itemId":"pilot_approval","artifactId":id,"decisionId":answer.decision_id}),
    ));
    Ok(())
}

#[test]
fn duplicate_mandates_require_the_same_target_permissions_and_scope() {
    let mut m = Mandate {
        decision_id: "grant".into(),
        repository_id: "repo".into(),
        classes: vec![ToolClass::Create],
        area: Some("A".into()),
        revision_only: false,
    };
    let create = [ToolClass::Create];
    assert!(covers(&m, Some("repo"), &create, Some("A")));
    assert!(!covers(&m, Some("other"), &create, Some("A")));
    assert!(!covers(&m, Some("repo"), &[ToolClass::Modify], Some("A")));
    assert!(!covers(&m, Some("repo"), &create, None));
    assert!(!covers(&m, Some("repo"), &create, Some("B")));
    m.revision_only = true;
    assert!(!covers(&m, Some("repo"), &create, Some("A")));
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

    pub(crate) fn simulate_pending_repeat(&self, run: &str, purpose: &str) {
        self.mutate(run,|tx,row|{
            let (mut duplicate,_)=last_answer(tx,run,purpose)?.unwrap();
            duplicate.evidence.push(duplicate.decision_id.clone());
            duplicate.decision_id=Uuid::new_v4().to_string();
            duplicate.requested_at=now_ms();
            if purpose=="pilot_review" {
                tx.execute("DELETE FROM plan_evidence WHERE run_id=?1 AND item_id='pilot_approval'",[run])?;
            } else {
                duplicate.area=Some("Next item".into());
            }
            tx.execute("INSERT INTO decisions(decision_id,run_id,request,evidence_revision,status,requested_at)
                VALUES(?1,?2,?3,?4,'pending',?5)",params![duplicate.decision_id,run,json_text(&duplicate),row.revision,duplicate.requested_at])?;
            row.pending_decision=Some(duplicate);
            row.state=RunState::WaitingForDecision;
            Ok(((),vec![]))
        }).unwrap();
    }
}
