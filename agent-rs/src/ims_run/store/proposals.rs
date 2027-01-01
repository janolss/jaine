//! Local IMS v1 results. Never use a saved decision or repository binding as
//! authorization to write. Re-read external state and pass the normal write gate.
use super::*;
use crate::ims_run::proposal::{self, field, list};
use crate::simple_web::ims_sources;
use std::collections::{BTreeMap, HashMap};

pub(crate) type Inputs = BTreeMap<String, String>;

#[derive(Debug)]
pub(crate) struct ResultVersion {
    pub version: i64,
    pub fingerprint: String,
    pub current: bool,
    pub payload: Value,
    pub inputs: Inputs,
}

pub(super) fn latest(
    tx: &Transaction,
    run: &str,
    node: &str,
) -> Result<Option<ResultVersion>, StoreError> {
    let raw = tx
        .query_row(
            "SELECT version,fingerprint,current,payload,inputs FROM ims_results
 WHERE run_id=?1 AND node=?2 ORDER BY version DESC LIMIT 1",
            params![run, node],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ))
            },
        )
        .optional()?;
    raw.map(|(version, fingerprint, current, payload, inputs)| {
        Ok(ResultVersion {
            version,
            fingerprint,
            current,
            payload: serde_json::from_str(&payload)
                .map_err(|e| StoreError::Storage(e.to_string()))?,
            inputs: serde_json::from_str(&inputs)
                .map_err(|e| StoreError::Storage(e.to_string()))?,
        })
    })
    .transpose()
}

pub(super) fn invalidate(tx: &Transaction, run: &str, node: &str) -> Result<(), StoreError> {
    tx.execute(
        "WITH RECURSIVE affected(node) AS (
 SELECT ?2 UNION SELECT child FROM ims_links JOIN affected ON parent=affected.node WHERE run_id=?1
 ) UPDATE ims_results SET current=0 WHERE run_id=?1 AND current=1 AND node IN affected",
        params![run, node],
    )?;
    Ok(())
}

// Reuse unchanged leaves. All other results must cite the exact input versions
// seen by the worker before it started computing, never a refreshed set at save time.
pub(super) fn put(
    tx: &Transaction,
    run: &str,
    node: &str,
    payload: &Value,
    inputs: &Inputs,
) -> Result<String, StoreError> {
    let previous = latest(tx, run, node)?;
    let fingerprint = digest(&json_text(&(run, node, payload, inputs)));
    if previous
        .as_ref()
        .is_some_and(|p| p.current && p.fingerprint == fingerprint)
    {
        return Ok(fingerprint);
    }
    let version = previous.map_or(1, |p| p.version + 1);
    invalidate(tx, run, node)?;
    tx.execute(
        "DELETE FROM ims_links WHERE run_id=?1 AND child=?2",
        params![run, node],
    )?;
    for (parent, hash) in inputs {
        // Checking after invalidation also rejects self-dependencies and cycles.
        if !latest(tx, run, parent)?.is_some_and(|p| p.current && p.fingerprint == *hash) {
            return Err(StoreError::Stale);
        }
        tx.execute(
            "INSERT INTO ims_links(run_id,parent,child) VALUES(?1,?2,?3)",
            params![run, parent, node],
        )?;
    }
    tx.execute(
        "INSERT INTO ims_results(run_id,node,version,fingerprint,payload,inputs,current)
         VALUES(?1,?2,?3,?4,?5,?6,1)",
        params![
            run,
            node,
            version,
            fingerprint,
            json_text(payload),
            json_text(inputs)
        ],
    )?;
    Ok(fingerprint)
}

// Capture dependencies at activity and output granularity. An edit to one
// requirement must not invalidate sibling activities or unchanged handovers.
fn leaves(p: &Value) -> BTreeMap<String, Value> {
    let process = field(p, "processId");
    // Hash each quotation and claim once, even when reused by many activities.
    let sources: HashMap<_, _> = list(p, "sources")
        .iter()
        .map(|s| (field(s, "id"), digest(&json_text(s))))
        .collect();
    let claim_hash = |n: &Value| {
        let refs: Vec<_> = list(n, "evidence")
            .iter()
            .map(|id| &sources[id.as_str().unwrap()])
            .collect();
        digest(&json_text(&(n, refs)))
    };
    let mut parts: BTreeMap<_, _> = BTreeMap::new();
    let mut types = HashMap::new();
    for group in ["activities", "gateways", "objects"] {
        for n in list(p, group) {
            let id = field(n, "id");
            types.insert(id, group);
            parts.insert(id, vec![claim_hash(n)]);
        }
    }
    for r in list(p, "relations") {
        let from = field(r, "from");
        let to = field(r, "to");
        let edge = claim_hash(r);
        for (id, other) in [(from, to), (to, from)] {
            let neighbor = parts[other][0].clone();
            let hashes = parts.get_mut(id).unwrap();
            hashes.push(edge.clone());
            if types[id] == "activities" {
                hashes.push(neighbor)
            }
        }
    }
    parts
        .into_iter()
        .map(|(id, hashes)| (format!("{}/{process}/{id}", types[id]), json!(hashes)))
        .collect()
}

fn verify_quotes(
    p: &Value,
    mut read: impl FnMut(&str) -> Result<String, StoreError>,
) -> Result<(), StoreError> {
    let mut texts = HashMap::new();
    for source in list(p, "sources") {
        let id = field(source, "sourceId");
        if !texts.contains_key(id) {
            let text = read(id)?;
            texts.insert(id, (digest(&text), text));
        }
        let (hash, text) = &texts[id];
        let start = source["startChar"].as_u64().unwrap() as usize;
        let quote = field(source, "quote");
        if hash != field(source, "textVersion")
            || !text
                .chars()
                .skip(start)
                .take(quote.chars().count())
                .eq(quote.chars())
        {
            return Err(StoreError::Invalid(
                "source-version-or-quote-mismatch".into(),
            ));
        }
    }
    Ok(())
}

impl Store {
    pub(crate) fn ims_result(
        &self,
        run: &str,
        node: &str,
    ) -> Result<Option<ResultVersion>, StoreError> {
        self.tx(|tx| latest(tx, run, node))
    }

    pub(crate) fn save_proposal(
        &self,
        data: &Path,
        run: &str,
        epoch: i64,
        p: &Value,
    ) -> Result<String, StoreError> {
        let view = self.view(run)?.ok_or(StoreError::NotFound)?;
        let parse = |s: &str| Uuid::parse_str(s).map_err(|e| StoreError::Invalid(e.to_string()));
        let manifest = ims_sources::load_manifest(
            data,
            parse(&view.project_id)?,
            parse(&view.source_manifest_id)?,
        )
        .map_err(StoreError::Invalid)?;
        self.save_verified(run, epoch, p, &view.source_manifest_id, |id| {
            ims_sources::source_text(data, &manifest, parse(id)?).map_err(StoreError::Invalid)
        })
    }

    #[cfg(test)]
    pub(in crate::ims_run) fn save_test_proposal(
        &self,
        run: &str,
        epoch: i64,
        p: &Value,
    ) -> Result<String, StoreError> {
        self.save_manifest_proposal(run, epoch, p, "manifest")
    }
    #[cfg(test)]
    pub(in crate::ims_run) fn save_manifest_proposal(
        &self,
        run: &str,
        epoch: i64,
        p: &Value,
        manifest: &str,
    ) -> Result<String, StoreError> {
        self.save_verified(run, epoch, p, manifest, |_| {
            Ok(field(&proposal::cases()["valid"]["sources"][0], "quote").into())
        })
    }
    pub(super) fn save_verified(
        &self,
        run: &str,
        epoch: i64,
        p: &Value,
        manifest: &str,
        read: impl FnMut(&str) -> Result<String, StoreError>,
    ) -> Result<String, StoreError> {
        let content = json_text(p);
        if content.len() > MAX_ARTIFACT_BYTES {
            return Err(StoreError::Invalid("proposal too large".into()));
        }
        proposal::validate(p).map_err(|e| StoreError::Invalid(e.into()))?;
        verify_quotes(p, read)?;
        let process = field(p, "processId");
        let name = format!("ims-v1/{process}");
        let revision = p["revision"]
            .as_i64()
            .ok_or_else(|| StoreError::Invalid("revision".into()))?;
        let parts = leaves(p);
        self.owned(run, epoch, &[RunState::Running], |tx, row| {
            if row.source_manifest_id != manifest { return Err(StoreError::Stale); }
            let previous = latest(tx, run, &name)?;
            if revision != previous.as_ref().map_or(1, |v| v.version + 1) {
                return Err(StoreError::Stale);
            }
            if let Some(old) = previous {
                for key in old.inputs.keys().filter(|k| !parts.contains_key(*k)) {
                    invalidate(tx, run, key)?;
                }
            }
            let mut inputs = Inputs::new();
            for (key, value) in parts {
                let hash = put(tx, run, &key, &value, &Inputs::new())?;
                inputs.insert(key, hash);
            }
            let artifact = Uuid::new_v4().to_string();
            tx.execute(
                "INSERT INTO artifacts(artifact_id,run_id,name,kind,version,content,source_refs,at)
                 VALUES(?1,?2,?3,'ims-proposal-v1',?4,?5,?6,?7)",
                params![artifact,run,name,revision,content,json_text(&p["sources"]),now_ms()],
            )?;
            let payload = json!({
                "artifactId":artifact,"manifest":manifest,"contentHash":digest(&content),
                "schemaValid":true,"quotesVerified":true,"openQuestions":list(p,"openQuestions").len()
            });
            let hash = put(tx,run,&name,&payload,&inputs)?;
            super::catalog::index(tx, run, p, &inputs)?;
            super::handovers::index(tx, run, p)?;
            let event = ev("proposal.saved", Level::Info, "Förslag sparat",
                json!({"process":process,"revision":revision,"fingerprint":hash}));
            Ok((hash,vec![event]))
        }).map(|(hash,_)|hash)
    }

    /// The latest proposal of every other process of the run, in the order the processes came.
    pub(crate) fn other_proposals(
        &self,
        run: &str,
        process: &str,
    ) -> Result<Vec<Value>, StoreError> {
        self.tx(|tx| {
            let mut query = tx.prepare(
                "SELECT content FROM artifacts a WHERE run_id=?1 AND name LIKE 'ims-v1/%' AND name<>?2
                 AND version=(SELECT MAX(version) FROM artifacts b WHERE b.run_id=a.run_id AND b.name=a.name)
                 ORDER BY (SELECT MIN(rowid) FROM artifacts c WHERE c.run_id=a.run_id AND c.name=a.name)",
            )?;
            let rows = query.query_map(params![run, format!("ims-v1/{process}")], |r| {
                r.get::<_, String>(0)
            })?;
            let mut proposals = Vec::new();
            for row in rows {
                proposals.extend(serde_json::from_str(&row?).ok());
            }
            Ok(proposals)
        })
    }

    /// Read one consistent restart point, including pending questions.
    pub(crate) fn active_proposal(
        &self,
        run: &str,
        process: &str,
    ) -> Result<Option<(ResultVersion, Value)>, StoreError> {
        self.tx(|tx| {
            let name = format!("ims-v1/{process}");
            let Some(state) = latest(tx, run, &name)?.filter(|s| s.current) else {
                return Ok(None);
            };
            let text: String = tx.query_row(
                "SELECT content FROM artifacts WHERE run_id=?1 AND name=?2
                 AND version=?3 AND artifact_id=?4",
                params![
                    run,
                    name,
                    state.version,
                    field(&state.payload, "artifactId")
                ],
                |row| row.get(0),
            )?;
            if digest(&text) != field(&state.payload, "contentHash") {
                return Err(StoreError::Storage("proposal hash mismatch".into()));
            }
            let p = serde_json::from_str(&text).map_err(|e| StoreError::Storage(e.to_string()))?;
            proposal::validate(&p).map_err(|e| StoreError::Invalid(e.into()))?;
            Ok(Some((state, p)))
        })
    }

    /// Avoid repeating a batch that was already cut off before the worker restarted.
    pub(crate) fn translation_cutoff(
        &self,
        run: &str,
        process: &str,
        revision: i64,
        locale: &str,
    ) -> Result<Option<usize>, StoreError> {
        self.tx(|tx| Ok(tx.query_row(
            "SELECT MIN(json_extract(data,'$.scope.fields')) FROM events
             WHERE run_id=?1 AND kind='structured.finished' AND json_extract(data,'$.task')='translate'
             AND json_extract(data,'$.outputTruncated')=1 AND json_extract(data,'$.scope.processId')=?2
             AND json_extract(data,'$.scope.revision')=?3 AND json_extract(data,'$.scope.language')=?4",
            params![run,process,revision,locale],|r|r.get::<_,Option<u32>>(0))?.map(|n|n as usize)))
    }

    pub(crate) fn save_draft_input(
        &self,
        run: &str,
        epoch: i64,
        process: &str,
        input: &Value,
    ) -> Result<(), StoreError> {
        self.owned(run, epoch, &[RunState::Running], |tx, _| {
            put(
                tx,
                run,
                &format!("draft-input/{process}"),
                input,
                &Inputs::new(),
            )?;
            Ok(((), vec![]))
        })
        .map(|_| ())
    }

    // Results of later steps. They cite the exact catalog members they used.
    // Decisions here record history, never a write mandate.
    pub(crate) fn save_result(
        &self,
        run: &str,
        epoch: i64,
        result: Derived<'_>,
    ) -> Result<String, StoreError> {
        let Derived {
            node,
            base,
            payload,
            inputs,
        } = result;
        let valid_node = matches!(
            node.split_once('/'),
            Some(("catalog" | "handover" | "model" | "layout" | "l1" | "l0" |
                  "delivery" | "review" | "decision", id)) if !id.is_empty()
        );
        // Identity judgements and records are only written by the catalog itself.
        if ["decision/identity/", "catalog/member/", "catalog/entry/"]
            .iter()
            .any(|own| node.starts_with(own))
            || !valid_node
            || inputs.is_empty()
            || node.len() > 400
            || json_text(payload).len() > MAX_ARTIFACT_BYTES
        {
            return Err(StoreError::Invalid("invalid derived result".into()));
        }
        self.owned(run, epoch, &[RunState::Running], |tx, _| {
            if latest(tx, run, node)?.map_or(0, |p| p.version) != base {
                return Err(StoreError::Stale);
            }
            let hash = put(tx, run, node, payload, inputs)?;
            Ok((
                hash.clone(),
                vec![ev(
                    "proposal.result",
                    Level::Info,
                    "Resultat sparat",
                    json!({"node":node,"fingerprint":hash}),
                )],
            ))
        })
        .map(|(hash, _)| hash)
    }

    pub(crate) fn detail_answer(
        &self,
        run: &str,
        process: &str,
        revision: i64,
        question: &str,
    ) -> Result<Option<(Value, Vec<String>)>, StoreError> {
        let found: Option<(String, String)> = self.tx(|tx| {
            Ok(tx
                .query_row(
                    "SELECT answer,faults FROM ims_detail_answers WHERE run_id=?1
 AND ((process=?2 AND revision=?3) OR (stage='translated' AND ?3=0)) AND question=?4 AND done=1
 ORDER BY process=?2 DESC, at DESC LIMIT 1",
                    params![run, process, revision, question],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?)
        })?;
        found
            .map(|(answer, faults)| {
                let bad = |e: serde_json::Error| StoreError::Storage(e.to_string());
                Ok((
                    serde_json::from_str(&answer).map_err(bad)?,
                    serde_json::from_str(&faults).map_err(bad)?,
                ))
            })
            .transpose()
    }

    #[cfg(test)]
    pub(in crate::ims_run) fn detail_answers(
        &self,
        run: &str,
        process: &str,
    ) -> Result<Value, StoreError> {
        self.tx(|tx| {
            let mut q = tx.prepare(
                "SELECT stage,attempt,asked,answer,faults,question,revision FROM ims_detail_answers
 WHERE run_id=?1 AND process=?2 ORDER BY at,rowid",
            )?;
            let read = |s: String| serde_json::from_str::<Value>(&s).unwrap_or_default();
            let rows = q.query_map(params![run, process], |r| {
                Ok(
                    json!({"stage":r.get::<_, String>(0)?,"attempt":r.get::<_, i64>(1)?,
                    "asked":read(r.get(2)?),"answer":read(r.get(3)?),"faults":read(r.get(4)?),
                    "question":r.get::<_, String>(5)?,"revision":r.get::<_, i64>(6)?}),
                )
            })?;
            Ok(Value::Array(rows.collect::<Result<_, _>>()?))
        })
    }

    /// Keep an answer as it was given, also one with faults that is asked again.
    pub(crate) fn keep_detail_answer(
        &self,
        run: &str,
        epoch: i64,
        a: DetailAnswer<'_>,
    ) -> Result<(), StoreError> {
        self.owned(run, epoch, &[RunState::Running], |tx, _| {
            tx.execute(
                "INSERT OR REPLACE INTO ims_detail_answers(run_id,process,revision,stage,question,
 attempt,asked,answer,faults,done,at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
                params![
                    run,
                    a.process,
                    a.revision,
                    a.stage,
                    a.question,
                    a.attempt,
                    json_text(a.asked),
                    json_text(a.answer),
                    json_text(&a.faults),
                    a.done,
                    now_ms()
                ],
            )?;
            Ok(((), vec![]))
        })
        .map(|_| ())
    }
}
pub(crate) struct DetailAnswer<'a> {
    pub process: &'a str,
    pub revision: i64,
    pub stage: &'a str,
    pub question: &'a str,
    pub attempt: i64,
    pub asked: &'a Value,
    pub answer: &'a Value,
    pub faults: &'a [String],
    pub done: bool,
}
pub(crate) struct Derived<'a> {
    pub node: &'a str,
    pub base: i64,
    pub payload: &'a Value,
    pub inputs: &'a Inputs,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(db: &Store) -> (String, i64) {
        let choice = AgentChoice {
            provider: "ollama".into(),
            model: "test".into(),
            reasoning_effort: None,
            reasoning_by_phase: Default::default(),
        };
        let (v, _) = db
            .create_run("p", "key", "manifest", "i1", &choice)
            .unwrap();
        let epoch = db.claim(&v.run_id).unwrap();
        (v.run_id, epoch)
    }
    fn save(db: &Store, run: &str, epoch: i64, p: &Value) -> Result<String, StoreError> {
        let original = proposal::cases();
        db.save_verified(run, epoch, p, "manifest", |_| {
            Ok(field(&original["valid"]["sources"][0], "quote").into())
        })
    }
    fn state(db: &Store, run: &str, node: &str) -> ResultVersion {
        db.ims_result(run, node).unwrap().unwrap()
    }
    fn derive(db: &Store, run: &str, epoch: i64, node: &str, parent: &str) {
        let inputs = Inputs::from([(parent.into(), state(db, run, parent).fingerprint)]);
        db.save_result(
            run,
            epoch,
            Derived {
                node,
                base: 0,
                payload: &json!({"checked":true}),
                inputs: &inputs,
            },
        )
        .unwrap();
    }
    #[test]
    fn invalidation_follows_actual_dependencies() {
        let db = Store::open_memory();
        let (run, e) = start(&db);
        let mut p = proposal::cases()["valid"].clone();
        save(&db, &run, e, &p).unwrap();
        let mut other = p.clone();
        other["processId"] = "p2".into();
        save(&db, &run, e, &other).unwrap();
        let first = state(&db, &run, "ims-v1/p1");
        for (child, parent) in [
            ("review/a1", "activities/p1/a1"),
            ("review/a2", "activities/p1/a2"),
            ("catalog/req", "objects/p1/k1"),
            ("model/p1", "ims-v1/p1"),
            ("layout/p1", "model/p1"),
            ("decision/p1", "model/p1"),
            ("l1/unit", "model/p1"),
            ("l0/root", "l1/unit"),
            ("delivery/report", "l0/root"),
            ("model/p2", "ims-v1/p2"),
            ("decision/p2", "model/p2"),
            ("handover/to-p2", "objects/p1/b2"),
            ("review/receiver", "handover/to-p2"),
        ] {
            derive(&db, &run, e, child, parent)
        }
        p = proposal::correct(
            &p,
            proposal::Correction {
                revision: 1,
                target: "k1",
                field: "statement",
                replacement: "Nytt krav".into(),
            },
        )
        .unwrap();
        save(&db, &run, e, &p).unwrap();
        for node in [
            "review/a1",
            "catalog/req",
            "model/p1",
            "layout/p1",
            "decision/p1",
            "l1/unit",
            "l0/root",
            "delivery/report",
        ] {
            assert!(!state(&db, &run, node).current, "{node}");
        }
        for node in [
            "review/a2",
            "model/p2",
            "decision/p2",
            "handover/to-p2",
            "review/receiver",
        ] {
            assert!(state(&db, &run, node).current, "{node}");
        }
        let outdated = Inputs::from([("ims-v1/p1".into(), first.fingerprint)]);
        assert!(matches!(
            db.save_result(
                &run,
                e,
                Derived {
                    node: "decision/late",
                    base: 0,
                    payload: &Value::Null,
                    inputs: &outdated
                }
            ),
            Err(StoreError::Stale)
        ));
        p = proposal::correct(
            &p,
            proposal::Correction {
                revision: 2,
                target: "b2",
                field: "title",
                replacement: "Ändrat utflöde".into(),
            },
        )
        .unwrap();
        save(&db, &run, e, &p).unwrap();
        assert!(!state(&db, &run, "review/receiver").current);
        assert!(state(&db, &run, "decision/p2").current);
    }

    #[test]
    fn failed_event_rolls_back_artifact_and_invalidation() {
        let db = Store::open_memory();
        let (run, e) = start(&db);
        let mut p = proposal::cases()["valid"].clone();
        let hash = save(&db, &run, e, &p).unwrap();
        derive(&db, &run, e, "decision/p1", "ims-v1/p1");
        let prior = db.view(&run).unwrap().unwrap();
        db.tx(|tx| {
            tx.execute_batch(
                "CREATE TRIGGER stop_event BEFORE INSERT ON events
            WHEN NEW.kind='proposal.saved' BEGIN SELECT RAISE(ABORT,'stop'); END;",
            )?;
            Ok(())
        })
        .unwrap();
        p["revision"] = 2.into();
        p["objects"][6]["title"] = "Ändring".into();
        assert!(matches!(
            save(&db, &run, e, &p),
            Err(StoreError::Storage(_))
        ));
        assert_eq!(db.view(&run).unwrap().unwrap().event_seq, prior.event_seq);
        assert_eq!(state(&db, &run, "ims-v1/p1").fingerprint, hash);
        assert!(state(&db, &run, "decision/p1").current);
        assert!(db.artifact_version(&run, "ims-v1/p1", 2).unwrap().is_none());
    }
    #[test]
    fn verifies_snapshot_and_worker_before_save() {
        let db = Store::open_memory();
        let (run, e) = start(&db);
        let mut p = proposal::cases()["valid"].clone();
        assert!(save(&db, &run, e + 1, &p).is_err());
        assert!(
            db.save_verified(&run, e, &p, "manifest", |_| Ok("changed".into()))
                .is_err()
        );
        p["sources"][0]["textVersion"] = "0".repeat(64).into();
        assert!(save(&db, &run, e, &p).is_err());
        assert!(db.ims_result(&run, "ims-v1/p1").unwrap().is_none());
    }
    #[test]
    fn restart_and_competing_connections() {
        let dir = std::env::temp_dir().join(format!("ims-store-{}", Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("runs.sqlite3");
        let db = Store::open(&path).unwrap();
        let (run, e) = start(&db);
        let mut p = proposal::cases()["valid"].clone();
        p["openQuestions"] = json!([{"id":"q","target":"a1","field":"title","question":"Namn?"}]);
        save(&db, &run, e, &p).unwrap();
        derive(&db, &run, e, "decision/p1", "ims-v1/p1");
        drop(db);
        let db = Store::open(&path).unwrap();
        assert_eq!(db.active_proposal(&run, "p1").unwrap().unwrap().1, p);
        let (_, text) = db.artifact_by_name(&run, "ims-v1/p1").unwrap().unwrap();
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), p);
        assert!(state(&db, &run, "decision/p1").current);
        let second = Store::open(&path).unwrap();
        p["revision"] = 2.into();
        let mut alt = p.clone();
        alt["title"] = "Alternativ".into();
        let barrier = std::sync::Barrier::new(2);
        let results = std::thread::scope(|s| {
            let worker = s.spawn(|| {
                barrier.wait();
                save(&second, &run, e, &alt)
            });
            barrier.wait();
            [save(&db, &run, e, &p), worker.join().unwrap()]
        });
        assert_eq!(results.iter().filter(|v| v.is_ok()).count(), 1);
        assert_eq!(
            results
                .iter()
                .filter(|v| matches!(v, Err(StoreError::Stale)))
                .count(),
            1
        );
        assert!(matches!(save(&db, &run, e, &p), Err(StoreError::Stale)));
        assert!(!state(&db, &run, "decision/p1").current);
        assert_eq!(
            db.artifact_version(&run, "ims-v1/p1", 1)
                .unwrap()
                .unwrap()
                .1,
            text
        );
        assert_eq!(state(&db, &run, "ims-v1/p1").version, 2);
        drop(second);
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
