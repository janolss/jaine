use super::*;

impl Store {
    pub(crate) fn record_model_review(
        &self,
        run_id: &str,
        epoch: i64,
        model_id: &str,
        errors: i64,
        warnings: i64,
    ) -> Result<RunView, StoreError> {
        if Uuid::parse_str(model_id).is_err() || errors < 0 || warnings < 0 {
            return Err(StoreError::Invalid("invalid model review".into()));
        }
        self.owned(run_id, epoch, &[RunState::Running], |tx, row| {
            let seq: i64 = tx.query_row("SELECT COALESCE(MAX(seq),0) FROM operations WHERE run_id=?1 AND class!='lock' AND (state IN ('succeeded','reconciledApplied') OR json_extract(evidence,'$.mayBePartial')=1)", [&row.run_id], |r| r.get(0))?;
            tx.execute("INSERT INTO model_reviews(run_id,model_id,write_seq,error_count,warning_count,reviewed_at) VALUES (?1,?2,?3,?4,?5,?6) ON CONFLICT(run_id,model_id) DO UPDATE SET write_seq=excluded.write_seq,error_count=excluded.error_count,warning_count=excluded.warning_count,reviewed_at=excluded.reviewed_at", params![row.run_id,model_id,seq,errors,warnings,now_ms()])?;
            Ok(((), vec![ev("model.reviewed", Level::Info, "Modellgranskning registrerad", json!({"modelId":model_id,"errors":errors,"warnings":warnings,"writeSeq":seq}))]))
        }).map(|(_, view)| view)
    }

    /// What the latest review of a model was told the model is (flow or grouping), so that
    /// an overview is closed only after it was reviewed as what the register says it is.
    pub(crate) fn record_review_kind(
        &self,
        run_id: &str,
        epoch: i64,
        model_id: &str,
        kind: Option<&str>,
    ) -> Result<RunView, StoreError> {
        self.owned(run_id, epoch, &[RunState::Running], |tx, row| {
            tx.execute(
                "UPDATE model_reviews SET overview_kind=?3 WHERE run_id=?1 AND model_id=?2",
                params![row.run_id, model_id, kind],
            )?;
            Ok(((), vec![]))
        })
        .map(|(_, view)| view)
    }

    /// What modelM8's review said about the languages of one model: whether every title is
    /// there, which symbols the model holds and which titles the agent declared proper names.
    pub(crate) fn record_translation_review(
        &self,
        run_id: &str,
        epoch: i64,
        model_id: &str,
        passed: bool,
        symbols: &[String],
        unchanged: &[String],
    ) -> Result<RunView, StoreError> {
        if Uuid::parse_str(model_id).is_err() || symbols.len() > 10_000 || unchanged.len() > 10_000
        {
            return Err(StoreError::Invalid("invalid translation review".into()));
        }
        self.owned(run_id, epoch, &[RunState::Running], |tx, row| {
            let seq: i64 = tx.query_row("SELECT COALESCE(MAX(seq),0) FROM operations WHERE run_id=?1 AND class!='lock' AND (state IN ('succeeded','reconciledApplied') OR json_extract(evidence,'$.mayBePartial')=1)", [&row.run_id], |r| r.get(0))?;
            tx.execute("INSERT INTO translation_reviews(run_id,model_id,write_seq,passed,symbol_ids,unchanged) VALUES (?1,?2,?3,?4,?5,?6) ON CONFLICT(run_id,model_id) DO UPDATE SET write_seq=excluded.write_seq,passed=excluded.passed,symbol_ids=excluded.symbol_ids,unchanged=excluded.unchanged", params![row.run_id,model_id,seq,passed,json_text(&symbols),json_text(&unchanged)])?;
            Ok(((), vec![ev("translations.reviewed", Level::Info, "Modellens språk granskade", json!({"modelId":model_id,"passed":passed,"unchanged":unchanged.len()}))]))
        }).map(|(_, view)| view)
    }

    pub(crate) fn clear_coverage_review(
        &self,
        run_id: &str,
        epoch: i64,
    ) -> Result<RunView, StoreError> {
        self.owned(run_id, epoch, &[RunState::Running], |tx, row| {
            tx.execute(
                "DELETE FROM coverage_reviews WHERE run_id=?1",
                [&row.run_id],
            )?;
            Ok((
                (),
                vec![ev(
                    "coverage.incomplete",
                    Level::Info,
                    "Processtäckningen kunde inte verifieras",
                    json!({}),
                )],
            ))
        })
        .map(|(_, view)| view)
    }

    pub(crate) fn record_coverage_review(
        &self,
        run_id: &str,
        epoch: i64,
        root: &str,
        expected_count: i64,
        models: &[String],
        passed: bool,
    ) -> Result<RunView, StoreError> {
        if Uuid::parse_str(root).is_err()
            || !(1..=10_000).contains(&expected_count)
            || models.len() > 10_000
            || models.iter().any(|id| Uuid::parse_str(id).is_err())
        {
            return Err(StoreError::Invalid(
                "invalid process coverage review".into(),
            ));
        }
        self.owned(run_id, epoch, &[RunState::Running], |tx, row| {
            let seq: i64 = tx.query_row("SELECT COALESCE(MAX(seq),0) FROM operations WHERE run_id=?1 AND class!='lock' AND (state IN ('succeeded','reconciledApplied') OR json_extract(evidence,'$.mayBePartial')=1)", [&row.run_id], |r| r.get(0))?;
            let (register, build) = match (current_evidence(tx, row, "register"), current_evidence(tx, row, "build")) {
                (Err(error), _) if !matches!(error, StoreError::Invalid(_)) => return Err(error),
                (_, Err(error)) if !matches!(error, StoreError::Invalid(_)) => return Err(error),
                (Ok(register), Ok(build)) => (register, build),
                _ => {
                    tx.execute("DELETE FROM coverage_reviews WHERE run_id=?1", [&row.run_id])?;
                    return Ok(((), vec![ev("coverage.incomplete", Level::Info, "Processtäckningen behöver aktuellt register och byggunderlag", json!({}))]));
                }
            };
            tx.execute("INSERT INTO coverage_reviews(run_id,write_seq,root_model_id,register_artifact_id,build_artifact_id,expected_count,matched_models,passed,reviewed_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9) ON CONFLICT(run_id) DO UPDATE SET write_seq=excluded.write_seq,root_model_id=excluded.root_model_id,register_artifact_id=excluded.register_artifact_id,build_artifact_id=excluded.build_artifact_id,expected_count=excluded.expected_count,matched_models=excluded.matched_models,passed=excluded.passed,reviewed_at=excluded.reviewed_at", params![row.run_id,seq,root,register,build,expected_count,json_text(&models),passed,now_ms()])?;
            Ok(((), vec![ev("coverage.reviewed", Level::Info, "Processtäckning granskad", json!({"rootModelId":root,"expected":expected_count,"passed":passed,"writeSeq":seq}))]))
        }).map(|(_, view)| view)
    }

    pub(crate) fn clear_navigation_review(
        &self,
        run_id: &str,
        epoch: i64,
    ) -> Result<RunView, StoreError> {
        self.owned(run_id, epoch, &[RunState::Running], |tx, row| {
            tx.execute(
                "DELETE FROM navigation_reviews WHERE run_id=?1",
                [&row.run_id],
            )?;
            Ok((
                (),
                vec![ev(
                    "navigation.incomplete",
                    Level::Info,
                    "Navigationen kunde inte verifieras",
                    json!({}),
                )],
            ))
        })
        .map(|(_, view)| view)
    }

    pub(crate) fn record_navigation_review(
        &self,
        run_id: &str,
        epoch: i64,
        root: &str,
        models: &[String],
    ) -> Result<RunView, StoreError> {
        if Uuid::parse_str(root).is_err()
            || !models.iter().any(|id| id == root)
            || models.len() > 10_000
            || models.iter().any(|id| Uuid::parse_str(id).is_err())
        {
            return Err(StoreError::Invalid("invalid navigation review".into()));
        }
        self.owned(run_id, epoch, &[RunState::Running], |tx, row| {
            let seq: i64 = tx.query_row("SELECT COALESCE(MAX(seq),0) FROM operations WHERE run_id=?1 AND class!='lock' AND (state IN ('succeeded','reconciledApplied') OR json_extract(evidence,'$.mayBePartial')=1)", [&row.run_id], |r| r.get(0))?;
            tx.execute("INSERT INTO navigation_reviews(run_id,write_seq,root_model_id,reachable_models,reviewed_at) VALUES (?1,?2,?3,?4,?5) ON CONFLICT(run_id) DO UPDATE SET write_seq=excluded.write_seq,root_model_id=excluded.root_model_id,reachable_models=excluded.reachable_models,reviewed_at=excluded.reviewed_at", params![row.run_id,seq,root,json_text(&models),now_ms()])?;
            Ok(((), vec![ev("navigation.reviewed", Level::Info, "Modellnavigation granskad", json!({"rootModelId":root,"models":models.len(),"writeSeq":seq}))]))
        }).map(|(_, view)| view)
    }

    pub(crate) fn record_document_review(
        &self,
        run_id: &str,
        epoch: i64,
        passed: bool,
        documents: i64,
        languages: i64,
    ) -> Result<RunView, StoreError> {
        if documents < 0 || languages < 0 {
            return Err(StoreError::Invalid("invalid document review".into()));
        }
        self.owned(run_id, epoch, &[RunState::Running], |tx, row| {
            let seq: i64 = tx.query_row("SELECT COALESCE(MAX(seq),0) FROM operations WHERE run_id=?1 AND class!='lock' AND (state IN ('succeeded','reconciledApplied') OR json_extract(evidence,'$.mayBePartial')=1)", [&row.run_id], |r| r.get(0))?;
            tx.execute("INSERT INTO document_reviews(run_id,write_seq,passed,document_count,language_count,reviewed_at) VALUES (?1,?2,?3,?4,?5,?6) ON CONFLICT(run_id) DO UPDATE SET write_seq=excluded.write_seq,passed=excluded.passed,document_count=excluded.document_count,language_count=excluded.language_count,reviewed_at=excluded.reviewed_at", params![row.run_id,seq,passed,documents,languages,now_ms()])?;
            Ok(((), vec![ev("documents.reviewed", Level::Info, "Dokumentlänkar granskade", json!({"passed":passed,"documents":documents,"languages":languages,"writeSeq":seq}))]))
        }).map(|(_, view)| view)
    }
}
