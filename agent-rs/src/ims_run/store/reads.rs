use super::*;

pub(super) fn load(tx: &Transaction, run_id: &str) -> Result<Option<Row>, StoreError> {
    Ok(tx
        .query_row(
            "SELECT run_id, project_id, state, revision, event_seq, step, instruction_version,
                    source_manifest_id, repository_id, pending_decision, mandate, last_checkpoint,
                    stop_info, forked_from, worker_epoch, created_at, updated_at, agent
             FROM runs WHERE run_id = ?1",
            [run_id],
            |r| {
                let state: String = r.get(2)?;
                Ok(Row {
                    run_id: r.get(0)?,
                    project_id: r.get(1)?,
                    state: RunState::parse(&state).unwrap_or(RunState::Blocked),
                    revision: r.get(3)?,
                    event_seq: r.get(4)?,
                    step: r.get(5)?,
                    instruction_version: r.get(6)?,
                    source_manifest_id: r.get(7)?,
                    repository_id: r.get(8)?,
                    // Also a question stored by an earlier version presents what its buttons have.
                    pending_decision: from_json(r.get(9)?).map(
                        |mut decision: super::super::PendingDecision| {
                            decision.summary = super::decision_text::without_other_answers(
                                &decision.summary,
                                decision.options.len() < 2,
                            );
                            decision
                        },
                    ),
                    mandate: from_json(r.get(10)?),
                    last_checkpoint: from_json(r.get(11)?),
                    stop_info: from_json(r.get(12)?),
                    forked_from: from_json(r.get(13)?),
                    worker_epoch: r.get(14)?,
                    created_at: r.get(15)?,
                    updated_at: r.get(16)?,
                    agent: from_json(r.get(17)?).unwrap_or(AgentChoice {
                        provider: String::new(),
                        model: String::new(),
                        reasoning_effort: None,
                        reasoning_by_phase: Default::default(),
                    }),
                })
            },
        )
        .optional()?)
}

pub(super) fn view(tx: &Transaction, row: &Row) -> Result<RunView, StoreError> {
    let artifacts = tx
        .prepare(
            "SELECT artifact_id, name, kind, version, at FROM artifacts a WHERE run_id = ?1
             AND version = (SELECT MAX(version) FROM artifacts WHERE run_id = a.run_id AND name = a.name)
             ORDER BY name",
        )?
        .query_map([&row.run_id], |r| {
            Ok(ArtifactRef {
                artifact_id: r.get(0)?,
                name: r.get(1)?,
                kind: r.get(2)?,
                version: r.get(3)?,
                at: r.get(4)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    let models = tx
        .prepare("SELECT model_id, title, verified FROM models WHERE run_id = ?1 ORDER BY title")?
        .query_map([&row.run_id], |r| {
            Ok(ModelRef {
                model_id: r.get(0)?,
                title: r.get(1)?,
                verified: r.get(2)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(RunView {
        run_id: row.run_id.clone(),
        project_id: row.project_id.clone(),
        revision: row.revision,
        event_seq: row.event_seq,
        state: row.state,
        step: row.step.clone(),
        instruction_version: row.instruction_version.clone(),
        source_manifest_id: row.source_manifest_id.clone(),
        new_repository_name: required_new_name(tx, row)?,
        approved_repository_name: approved_name(tx, row)?,
        agent: row.agent.clone(),
        repository_id: row.repository_id.clone(),
        pending_decision: row.pending_decision.clone(),
        mandate: row.mandate.clone(),
        last_checkpoint: row.last_checkpoint.clone(),
        stop_info: row.stop_info.clone(),
        unresolved_operations: unresolved_ops(tx, &row.run_id)?,
        artifacts,
        plan_items: plan_items(tx, row)?,
        phases: phases(tx, row)?,
        work: work_entries(tx, row)?,
        models,
        forked_from: row.forked_from.clone(),
        created_at: row.created_at,
        updated_at: row.updated_at,
        active_inference: active_inference(tx, row)?,
    })
}

impl Store {
    pub(crate) fn list(&self, project_id: &str) -> Result<Vec<RunView>, StoreError> {
        self.tx(|tx| {
            let ids: Vec<String> = tx
                .prepare("SELECT run_id FROM runs WHERE project_id = ?1 ORDER BY created_at DESC, rowid DESC")?
                .query_map([project_id], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            let mut out = Vec::new();
            for id in ids {
                if let Some(row) = load(tx, &id)? {
                    out.push(view(tx, &row)?);
                }
            }
            Ok(out)
        })
    }

    pub(crate) fn summaries(
        &self,
        project: &str,
        before: Option<(i64, String)>,
        limit: usize,
    ) -> Result<Value, StoreError> {
        self.tx(|tx| {
            let (time, id) = before.unwrap_or((i64::MAX, String::new()));
            let mut query = tx.prepare(
                "SELECT run_id,state,step,created_at FROM runs
                WHERE project_id=?1 AND (created_at,run_id)<(?2,?3)
                ORDER BY created_at DESC,run_id DESC LIMIT ?4",
            )?;
            let mut rows = query
                .query_map(params![project, time, id, (limit + 1) as i64], |r| {
                    Ok(
                        json!({"runId":r.get::<_,String>(0)?,"state":r.get::<_,String>(1)?,
                    "step":r.get::<_,Option<String>>(2)?,"createdAt":r.get::<_,i64>(3)?}),
                    )
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let next = if rows.len() > limit {
                rows.pop();
                rows.last().map(|r| {
                    format!(
                        "{}:{}",
                        r["createdAt"],
                        r["runId"].as_str().unwrap_or_default()
                    )
                })
            } else {
                None
            };
            Ok(json!({"runs":rows,"next":next}))
        })
    }
}

#[test]
fn summary_pages_break_time_ties() {
    let store = Store::open_memory();
    store.tx(|tx|{
        for id in ["a","b","c"] {
            tx.execute("INSERT INTO runs (run_id,project_id,state,revision,event_seq,instruction_version,source_manifest_id,created_at,updated_at)
                VALUES (?1,'p','queued',1,1,'v','s',42,42)",[id])?;
        }
        Ok(())
    }).unwrap();
    let page = store.summaries("p", None, 2).unwrap();
    assert_eq!(page["runs"][0]["runId"], "c");
    assert_eq!(page["next"], "42:b");
    let last = store.summaries("p", Some((42, "b".into())), 2).unwrap();
    assert_eq!(last["runs"][0]["runId"], "a");
    assert!(last["next"].is_null());
}

#[test]
#[ignore = "local storage timings"]
fn measure_storage_run_history() {
    let store = Store::open_memory();
    let mut previous = 0;
    for count in [10, 100, 1000] {
        store.tx(|tx|{
            for n in previous..count {
                tx.execute("INSERT INTO runs (run_id,project_id,state,revision,event_seq,instruction_version,source_manifest_id,created_at,updated_at)
                    VALUES (?1,'p','queued',1,1,'v','s',42,42)",[n.to_string()])?;
            }
            Ok(())
        }).unwrap();
        previous = count;
        crate::test_support::sample_storage(&format!("IMS first page of {count}"), || {
            assert_eq!(
                store.summaries("p", None, 25).unwrap()["runs"]
                    .as_array()
                    .unwrap()
                    .len(),
                count.min(25)
            );
        });
    }
}
