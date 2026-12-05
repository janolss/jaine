use axum::{
    body::Bytes,
    extract::{Path as ApiPath, Query, State, rejection::QueryRejection},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Json, Response},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, sync::Arc};
use uuid::Uuid;

use crate::{AppState, auth_ok, projects};

const MAX_SOURCE_REFS: usize = 64;
const MAX_RUN_PAGE: usize = 100;

/// Whether the run exists and is in the G1 phase. `None` if the run is unknown.
pub(crate) fn run_is_in_g1(data: &std::path::Path, project_id: Uuid, run_id: Uuid) -> Option<bool> {
    match disk::get(data, project_id, run_id) {
        Ok(Some(run)) => Some(run.phase == WorkflowPhase::G1),
        _ => None,
    }
}

pub(crate) struct G2SmokeContext {
    pub repository_id: String,
    pub language_id: String,
    pub language_ids: Vec<String>,
    pub root_key: String,
    pub root_value: String,
}

/// The target repository of a run that is in G2, for the automatic G2 check.
pub(crate) fn g2_target_repository(
    data: &std::path::Path,
    project_id: Uuid,
    run_id: Uuid,
) -> Result<String, String> {
    let run = disk::get(data, project_id, run_id)
        .map_err(|_| "Körningen kunde inte läsas")?
        .ok_or("Körningen finns inte")?;
    if run.phase != WorkflowPhase::G2 || run.status != WorkflowStatus::InProgress {
        return Err("Kontrollen kan bara köras medan körningen är i G2".into());
    }
    run.target_repository_id.ok_or_else(|| "Körningen saknar målrepository".into())
}

/// What the smoke fixture needs from a run: it must be in G2 with a confirmed, empty
/// target repository, and the fixture is created in the primary language.
pub(crate) fn g2_smoke_context(
    data: &std::path::Path,
    project_id: Uuid,
    run_id: Uuid,
) -> Result<G2SmokeContext, String> {
    let run = disk::get(data, project_id, run_id)
        .map_err(|_| "Körningen kunde inte läsas")?
        .ok_or("Körningen finns inte")?;
    if run.phase != WorkflowPhase::G2 || run.status != WorkflowStatus::InProgress {
        return Err("Testunderlaget kan bara hanteras medan körningen är i G2".into());
    }
    let repository_id = run.target_repository_id.clone().ok_or("Körningen saknar målrepository")?;
    let setup = run.g2_setup.as_ref().ok_or("G2-underlaget är inte sparat")?;
    if !setup.valid() || !setup.repository_confirmed || !setup.empty_repository_confirmed {
        return Err(
            "Bekräfta att repositoryt är rätt och tomt och spara G2-framsteg innan testunderlaget skapas".into(),
        );
    }
    Ok(G2SmokeContext {
        repository_id,
        language_id: setup.language_ids.first().cloned().ok_or("Körningen saknar språk")?,
        language_ids: setup.language_ids.clone(),
        root_key: setup.document_root_key.clone(),
        root_value: setup.document_root_value.clone(),
    })
}

pub(crate) struct PilotRunInputs {
    pub repository_id: String,
    pub language_ids: Vec<String>,
    pub pilot_process: String,
    pub pilot_area: String,
    pub document_root_key: String,
    /// `(business object, producer process, consumer process)` from the reviewed handoff.
    pub handoffs: Vec<(String, String, String)>,
}

/// What JAIne needs to build the pilot itself: a run in the pilot phase with a reviewed
/// handoff and an approved G1 design.
pub(crate) fn pilot_inputs(
    data: &std::path::Path,
    project_id: Uuid,
    run_id: Uuid,
) -> Result<PilotRunInputs, String> {
    let run = disk::get(data, project_id, run_id)
        .map_err(|_| "Körningen kunde inte läsas")?
        .ok_or("Körningen finns inte")?;
    if run.phase != WorkflowPhase::Pilot || run.status != WorkflowStatus::InProgress {
        return Err("Piloten kan bara byggas medan körningen är i pilotsteget".into());
    }
    let repository_id = run.target_repository_id.clone().ok_or("Körningen saknar målrepository")?;
    let setup = run.g2_setup.as_ref().ok_or("G2-underlaget är inte sparat")?;
    let scope = read_g1_scope(data, project_id, &run, &run.gate_evidence)
        .map_err(|_| "Den godkända G1-designen kunde inte läsas")?;
    let handoff = read_handoff(data, project_id, &run.gate_evidence)
        .map_err(|_| "Överlämningen kunde inte läsas")?;
    Ok(PilotRunInputs {
        repository_id,
        language_ids: setup.language_ids.clone(),
        pilot_process: scope.pilot_process.clone(),
        pilot_area: scope.pilot_area.clone(),
        document_root_key: setup.document_root_key.clone(),
        handoffs: handoff
            .contract_rows
            .iter()
            .map(|row| (row.business_object.clone(), row.producer_process.clone(), row.consumer_process.clone()))
            .collect(),
    })
}

pub(crate) struct ExpansionRunInputs {
    pub repository_id: String,
    pub language_ids: Vec<String>,
    pub document_root_key: String,
    pub pilot_process: String,
    pub pilot_area: String,
    pub planned_areas: Vec<String>,
    /// The approved process register: `(title, source id)`.
    pub register: Vec<(String, String)>,
    /// `(business object, producer process, consumer process)` from the reviewed handoff.
    pub handoffs: Vec<(String, String, String)>,
    pub pilot_detail_model_ids: Vec<String>,
    pub pilot_overview_model_id: Option<String>,
}

/// What JAIne needs to build the remaining areas itself: a run in the Expansion phase with an
/// approved pilot, a reviewed handoff and an approved G1 design.
pub(crate) fn expansion_inputs(
    data: &std::path::Path,
    project_id: Uuid,
    run_id: Uuid,
) -> Result<ExpansionRunInputs, String> {
    let run = disk::get(data, project_id, run_id)
        .map_err(|_| "Körningen kunde inte läsas")?
        .ok_or("Körningen finns inte")?;
    if run.phase != WorkflowPhase::Expansion || run.status != WorkflowStatus::InProgress {
        return Err("Områdena kan bara byggas medan körningen är i expansionssteget".into());
    }
    let repository_id = run.target_repository_id.clone().ok_or("Körningen saknar målrepository")?;
    let setup = run.g2_setup.as_ref().ok_or("G2-underlaget är inte sparat")?;
    let pilot = run.pilot_evidence.as_ref().ok_or("Pilotens underlag saknas")?;
    let scope = read_g1_scope(data, project_id, &run, &run.gate_evidence)
        .map_err(|_| "Den godkända G1-designen kunde inte läsas")?;
    let handoff = read_handoff(data, project_id, &run.gate_evidence)
        .map_err(|_| "Överlämningen kunde inte läsas")?;
    Ok(ExpansionRunInputs {
        repository_id,
        language_ids: setup.language_ids.clone(),
        document_root_key: setup.document_root_key.clone(),
        pilot_process: scope.pilot_process.clone(),
        pilot_area: scope.pilot_area.clone(),
        planned_areas: scope.planned_areas.clone(),
        register: scope.process_register.iter().map(|p| (p.title.clone(), p.source_id.clone())).collect(),
        handoffs: handoff
            .contract_rows
            .iter()
            .map(|row| (row.business_object.clone(), row.producer_process.clone(), row.consumer_process.clone()))
            .collect(),
        pilot_detail_model_ids: pilot.detail_model_ids.clone(),
        pilot_overview_model_id: pilot.overview_model_id.clone(),
    })
}

/// One group of models the L0 map has to reach: an Expansion area, or the pilot.
pub(crate) struct L0Area {
    pub name: String,
    pub detail_model_ids: Vec<String>,
    pub overview_model_id: Option<String>,
}

pub(crate) struct L0RunInputs {
    pub repository_id: String,
    pub language_ids: Vec<String>,
    /// The areas that were built (not the ones left out of scope), then the pilot.
    pub areas: Vec<L0Area>,
}

/// What JAIne needs to build L0 itself: a run in the L0 phase with the approved Expansion.
pub(crate) fn l0_inputs(
    data: &std::path::Path,
    project_id: Uuid,
    run_id: Uuid,
) -> Result<L0RunInputs, String> {
    let run = disk::get(data, project_id, run_id)
        .map_err(|_| "Körningen kunde inte läsas")?
        .ok_or("Körningen finns inte")?;
    if run.phase != WorkflowPhase::L0 || run.status != WorkflowStatus::InProgress {
        return Err("L0 kan bara byggas medan körningen är i L0-steget".into());
    }
    let repository_id = run.target_repository_id.clone().ok_or("Körningen saknar målrepository")?;
    let setup = run.g2_setup.as_ref().ok_or("G2-underlaget är inte sparat")?;
    let pilot = run.pilot_evidence.as_ref().ok_or("Pilotens underlag saknas")?;
    let expansion = read_gate_artifact::<ExpansionEvidenceArtifact>(
        data,
        project_id,
        &run.gate_evidence,
        WorkflowGate::Expansion,
        "IMS-EXPANSION.json",
    )
    .map_err(|_| "Expansionens underlag kunde inte läsas")?
    .ok_or("Expansionens underlag saknas")?;
    Ok(L0RunInputs {
        repository_id,
        language_ids: setup.language_ids.clone(),
        areas: built_areas(&expansion, pilot),
    })
}

fn built_areas(expansion: &ExpansionEvidenceArtifact, pilot: &PilotEvidence) -> Vec<L0Area> {
    let mut areas: Vec<L0Area> = expansion
        .areas
        .iter()
        .filter(|area| area.disposition == AreaDisposition::Completed)
        .map(|area| L0Area {
            name: area.name.clone(),
            detail_model_ids: area.detail_model_ids.clone(),
            overview_model_id: area.overview_model_id.clone(),
        })
        .collect();
    areas.push(L0Area {
        name: pilot.pilot_area.clone(),
        detail_model_ids: pilot.detail_model_ids.clone(),
        overview_model_id: pilot.overview_model_id.clone(),
    });
    areas
}

pub(crate) struct QaRunInputs {
    pub repository_id: String,
    pub language_ids: Vec<String>,
    pub l0_model_id: String,
    /// The approved process register: `(title, source id)`.
    pub register: Vec<(String, String)>,
    /// `(business object, producer model, consumer model)` of the handoff contract, from Consolidation.
    pub handoffs: Vec<(String, String, String)>,
    pub areas: Vec<L0Area>,
    /// The plan and every source of the locked baseline.
    pub source_ids: Vec<String>,
}

/// What JAIne needs to run Q4 and Q5 itself: a run in the Q4/Q5 phase with an approved Consolidation.
pub(crate) fn qa_inputs(
    data: &std::path::Path,
    project_id: Uuid,
    run_id: Uuid,
) -> Result<QaRunInputs, String> {
    let run = disk::get(data, project_id, run_id)
        .map_err(|_| "Körningen kunde inte läsas")?
        .ok_or("Körningen finns inte")?;
    if run.phase != WorkflowPhase::Q4Q5 || run.status != WorkflowStatus::InProgress {
        return Err("Q4 och Q5 kan bara köras medan körningen är i det steget".into());
    }
    let repository_id = run.target_repository_id.clone().ok_or("Körningen saknar målrepository")?;
    let setup = run.g2_setup.as_ref().ok_or("G2-underlaget är inte sparat")?;
    let pilot = run.pilot_evidence.as_ref().ok_or("Pilotens underlag saknas")?;
    let scope = read_g1_scope(data, project_id, &run, &run.gate_evidence)
        .map_err(|_| "Den godkända G1-designen kunde inte läsas")?;
    if scope.version != 2 {
        return Err("G1-designens processregister är i ett gammalt format; börja om vid G1".into());
    }
    let handoff = read_handoff(data, project_id, &run.gate_evidence)
        .map_err(|_| "Överlämningen kunde inte läsas")?;
    let expansion = read_gate_artifact::<ExpansionEvidenceArtifact>(
        data, project_id, &run.gate_evidence, WorkflowGate::Expansion, "IMS-EXPANSION.json",
    )
    .map_err(|_| "Expansionens underlag kunde inte läsas")?
    .ok_or("Expansionens underlag saknas")?;
    let l0 = read_gate_artifact::<L0EvidenceArtifact>(
        data, project_id, &run.gate_evidence, WorkflowGate::L0, "L0-DELIVERY.json",
    )
    .map_err(|_| "L0-underlaget kunde inte läsas")?
    .ok_or("L0-underlaget saknas")?;
    let consolidation = read_gate_artifact::<ConsolidationEvidenceArtifact>(
        data, project_id, &run.gate_evidence, WorkflowGate::Consolidation, "CONSOLIDATION.json",
    )
    .map_err(|_| "Konsolideringens underlag kunde inte läsas")?
    .ok_or("Konsolideringens underlag saknas")?;
    let handoffs = consolidation
        .contract_models(&handoff)
        .ok_or("Konsolideringen saknar en modell för en process i överlämningarna")?
        .into_iter()
        .map(|(object, producer, consumer)| (object, producer.to_owned(), consumer.to_owned()))
        .collect();
    let mut source_ids = vec![run.plan.source_id.clone()];
    for source in &run.source_baseline {
        if !source_ids.contains(&source.source_id) {
            source_ids.push(source.source_id.clone());
        }
    }
    Ok(QaRunInputs {
        repository_id,
        language_ids: setup.language_ids.clone(),
        l0_model_id: l0.model_id.clone(),
        register: scope.process_register.iter().map(|p| (p.title.clone(), p.source_id.clone())).collect(),
        handoffs,
        areas: built_areas(&expansion, pilot),
        source_ids,
    })
}

pub(crate) struct ConsolidationRunInputs {
    pub repository_id: String,
    pub language_ids: Vec<String>,
    /// `(business object, producer process, consumer process)` from the reviewed handoff.
    pub handoffs: Vec<(String, String, String)>,
    /// Every detail model built so far: the pilot's and the Expansion areas'.
    pub detail_model_ids: Vec<String>,
}

/// What JAIne needs to consolidate itself: a run in the Consolidation phase with an approved L0.
pub(crate) fn consolidation_inputs(
    data: &std::path::Path,
    project_id: Uuid,
    run_id: Uuid,
) -> Result<ConsolidationRunInputs, String> {
    let run = disk::get(data, project_id, run_id)
        .map_err(|_| "Körningen kunde inte läsas")?
        .ok_or("Körningen finns inte")?;
    if run.phase != WorkflowPhase::Consolidation || run.status != WorkflowStatus::InProgress {
        return Err("Konsolideringen kan bara köras medan körningen är i konsolideringssteget".into());
    }
    let repository_id = run.target_repository_id.clone().ok_or("Körningen saknar målrepository")?;
    let setup = run.g2_setup.as_ref().ok_or("G2-underlaget är inte sparat")?;
    let pilot = run.pilot_evidence.as_ref().ok_or("Pilotens underlag saknas")?;
    let handoff = read_handoff(data, project_id, &run.gate_evidence)
        .map_err(|_| "Överlämningen kunde inte läsas")?;
    let expansion = read_gate_artifact::<ExpansionEvidenceArtifact>(
        data,
        project_id,
        &run.gate_evidence,
        WorkflowGate::Expansion,
        "IMS-EXPANSION.json",
    )
    .map_err(|_| "Expansionens underlag kunde inte läsas")?
    .ok_or("Expansionens underlag saknas")?;
    let mut detail_model_ids = pilot.detail_model_ids.clone();
    for id in expansion.areas.iter().flat_map(|area| area.detail_model_ids.iter()) {
        if !detail_model_ids.contains(id) {
            detail_model_ids.push(id.clone());
        }
    }
    Ok(ConsolidationRunInputs {
        repository_id,
        language_ids: setup.language_ids.clone(),
        handoffs: handoff
            .contract_rows
            .iter()
            .map(|row| (row.business_object.clone(), row.producer_process.clone(), row.consumer_process.clone()))
            .collect(),
        detail_model_ids,
    })
}

/// The runs whose JAIne reports make up the delivery: the run itself and the runs it continues.
pub(crate) fn delivery_inputs(
    data: &std::path::Path,
    project_id: Uuid,
    run_id: Uuid,
) -> Result<Vec<Uuid>, String> {
    let run = disk::get(data, project_id, run_id)
        .map_err(|_| "Körningen kunde inte läsas")?
        .ok_or("Körningen finns inte")?;
    if run.phase != WorkflowPhase::Acceptance
        || !matches!(run.status, WorkflowStatus::InProgress | WorkflowStatus::NeedsCorrection)
    {
        return Err("Leveransen kan bara sammanställas medan körningen är i leveranssteget".into());
    }
    let mut runs: Vec<Uuid> = run.inherited_run_ids.iter().filter_map(|id| canonical_uuid(id)).collect();
    runs.push(run_id);
    Ok(runs)
}

/// The newest recorded tool event of a run: its id, tool and result text.
pub(crate) fn newest_tool_event(
    data: &std::path::Path,
    project_id: Uuid,
    run_id: Uuid,
) -> Option<(String, String, Option<String>)> {
    let texts = projects::list_run_tool_event_texts(data, project_id, run_id).ok()?;
    texts
        .into_iter()
        .filter_map(|(_, text)| serde_json::from_str::<serde_json::Value>(&text).ok())
        .filter_map(|event| {
            Some((
                event["recordedAtMs"].as_u64()?,
                event["eventId"].as_str()?.to_owned(),
                event["tool"].as_str()?.to_owned(),
                event["result"].as_str().map(str::to_owned),
            ))
        })
        .max_by_key(|event| event.0)
        .map(|(_, id, tool, result)| (id, tool, result))
}

pub(crate) async fn lock_workflow_operation(
    data: std::path::PathBuf,
    project_id: &str,
) -> Result<crate::platform::private_fs::FileLock, String> {
    let project_id = canonical_uuid(project_id).ok_or("invalid IMS project ID")?;
    tokio::task::spawn_blocking(move || {
        use crate::platform::private_fs::{
            LockMode, create_parents, lock_exclusive, open_private, private_dir,
        };
        create_parents(data.parent().ok_or("invalid project storage path")?)?;
        private_dir(&data)?;
        let dir = data.join("ims-operation-locks");
        private_dir(&dir)?;
        let file = open_private(&dir.join(format!("{project_id}.lock")), true)?;
        lock_exclusive(file, LockMode::Wait)
    })
    .await
    .map_err(|_| "IMS operation lock unavailable".to_string())?
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum WorkflowPhase {
    G0,
    G1,
    Handoff,
    G2,
    Pilot,
    Expansion,
    L0,
    Consolidation,
    #[serde(rename = "q4_q5")]
    Q4Q5,
    Acceptance,
}

fn phase_rank(phase: &WorkflowPhase) -> u8 {
    match phase {
        WorkflowPhase::G0 => 0,
        WorkflowPhase::G1 => 1,
        WorkflowPhase::Handoff => 2,
        WorkflowPhase::G2 => 3,
        WorkflowPhase::Pilot => 4,
        WorkflowPhase::Expansion => 5,
        WorkflowPhase::L0 => 6,
        WorkflowPhase::Consolidation => 7,
        WorkflowPhase::Q4Q5 => 8,
        WorkflowPhase::Acceptance => 9,
    }
}

fn gates_before_phase(phase: &WorkflowPhase) -> Vec<WorkflowGate> {
    let gates = [
        WorkflowGate::G0,
        WorkflowGate::G1,
        WorkflowGate::G2,
        WorkflowGate::G3,
        WorkflowGate::Expansion,
        WorkflowGate::L0,
        WorkflowGate::Consolidation,
        WorkflowGate::Q4,
        WorkflowGate::Q5,
    ];
    let required = match phase {
        WorkflowPhase::G0 => 0,
        WorkflowPhase::G1 => 1,
        WorkflowPhase::Handoff | WorkflowPhase::G2 => 2,
        WorkflowPhase::Pilot => 3,
        WorkflowPhase::Expansion => 4,
        WorkflowPhase::L0 => 5,
        WorkflowPhase::Consolidation => 6,
        WorkflowPhase::Q4Q5 => 7,
        WorkflowPhase::Acceptance => 9,
    };
    gates[..required].to_vec()
}

fn valid_artifact_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphanumeric())
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || b".-_".contains(&byte))
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum WorkflowStatus {
    InProgress,
    WaitingForUser,
    NeedsCorrection,
    Blocked,
    Complete,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ToolCallOutcome {
    Succeeded,
    Failed,
    Unknown,
    NotExecuted,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum ToolEventKind {
    Started,
    Finished,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct ModelToolEvent {
    version: u8,
    event_id: String,
    project_id: String,
    run_id: String,
    repository_id: String,
    phase: WorkflowPhase,
    tool: String,
    outcome: ToolCallOutcome,
    recorded_at_ms: u64,
    approval_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    requested_model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    requested_language_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    compare_language_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    review_detail_model_ids: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    review_layout_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    find_query: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    area: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    operation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    event_kind: Option<ToolEventKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    creation_attempt: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    verified_creation_operation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    phase_write_snapshot: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    check_scope_complete: Option<bool>,
    result: Option<String>,
    result_omitted: Option<String>,
}

impl ModelToolEvent {
    fn valid(&self) -> bool {
        matches!(self.version, 1..=7)
            && canonical_uuid(&self.event_id).is_some()
            && canonical_uuid(&self.project_id).is_some()
            && canonical_uuid(&self.run_id).is_some()
            && canonical_uuid(&self.repository_id).is_some()
            && matches!(
                self.phase,
                WorkflowPhase::G2
                    | WorkflowPhase::Pilot
                    | WorkflowPhase::Expansion
                    | WorkflowPhase::L0
                    | WorkflowPhase::Consolidation
                    | WorkflowPhase::Q4Q5
            )
            && !self.tool.is_empty()
            && self.tool.len() <= 128
            && !self.tool.chars().any(char::is_control)
            && self.recorded_at_ms > 0
            && self
                .approval_id
                .as_deref()
                .is_none_or(|id| canonical_uuid(id).is_some())
            && self.requested_model_id.as_deref().is_none_or(|id| {
                self.version >= 2
                    && tool_model_id_field(&self.tool).is_some()
                    && canonical_uuid(id).is_some()
            })
            && self.requested_language_id.as_deref().is_none_or(|id| {
                self.version == 5
                    && self.tool == "list_untranslated_symbols"
                    && canonical_uuid(id).is_some()
            })
            && self.compare_language_id.as_deref().is_none_or(|id| {
                self.version == 5
                    && self.tool == "list_untranslated_symbols"
                    && canonical_uuid(id).is_some()
                    && self.requested_language_id.as_deref() != Some(id)
            })
            && self.review_detail_model_ids.as_ref().is_none_or(|ids| {
                self.version == 5
                    && self.tool == "review_process_model"
                    && !ids.is_empty()
                    && ids.len() <= 64
                    && ids.iter().all(|id| canonical_uuid(id).is_some())
            })
            && self.find_query.as_deref().is_none_or(|query| {
                self.version >= 2
                    && self.tool == "find_models"
                    && !query.is_empty()
                    && query.len() <= 160
                    && !query.chars().any(char::is_control)
            })
            && self.review_layout_mode.as_deref().is_none_or(|mode| {
                self.version == 5
                    && self.tool == "review_process_model"
                    && matches!(
                        mode,
                        "linear" | "parallelTracks" | "peerRows" | "threeBand" | "auto"
                    )
            })
            && match (&self.operation_id, &self.event_kind) {
                (None, None) => self.version <= 2 || self.version >= 4,
                (Some(id), Some(kind)) => {
                    (self.version == 3 || self.version == 4)
                        && canonical_uuid(id).is_some()
                        && self.approval_id.is_some()
                        && (kind != &ToolEventKind::Started
                            || self.outcome == ToolCallOutcome::Unknown)
                }
                _ => false,
            }
            && self.creation_attempt.is_none_or(|creation| {
                self.version == 4
                    && creation
                    && self.operation_id.is_some()
                    && matches!(
                        self.tool.as_str(),
                        "create_process_model" | "apply_model_proposal" | "create_process_map"
                    )
            })
            && self
                .verified_creation_operation_id
                .as_deref()
                .is_none_or(|id| {
                    self.version == 4
                        && self.operation_id.is_none()
                        && self.tool == "get_process_overview"
                        && self.outcome == ToolCallOutcome::Succeeded
                        && self.requested_model_id.is_some()
                        && canonical_uuid(id).is_some()
                })
            && (self.version != 4
                || self.creation_attempt.is_some()
                || self.verified_creation_operation_id.is_some())
            && match self.phase_write_snapshot.as_deref() {
                Some(hash) => {
                    self.version == 5
                        && self.operation_id.is_none()
                        && check_tool(&self.tool)
                        && hash.len() == 64
                        && hash
                            .bytes()
                            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
                }
                None => self.version != 5,
            }
            && self.check_scope_complete.is_none_or(|_| {
                self.version == 5
                    && matches!(
                        self.tool.as_str(),
                        "verify_document_links"
                            | "list_orphan_symbols"
                            | "list_untranslated_symbols"
                    )
            })
            && (self.version != 6
                || (self.tool == "__ims_recovery_decision"
                    && self.outcome == ToolCallOutcome::Succeeded
                    && self.operation_id.is_none()
                    && self.result.is_some()))
            && (self.version != 7
                || (self.tool == ACTIVE_AREA_EVENT
                    && self.phase == WorkflowPhase::Expansion
                    && self.outcome == ToolCallOutcome::Succeeded
                    && self.operation_id.is_none()
                    && self.area.is_some()
                    && self.result == self.area))
            && (self.tool != ACTIVE_AREA_EVENT || self.version == 7)
            && self.area.as_deref().is_none_or(|area| {
                self.phase == WorkflowPhase::Expansion
                    && !area.trim().is_empty()
                    && area.len() <= 160
                    && !area.chars().any(char::is_control)
            })
            && self
                .result
                .as_ref()
                .is_none_or(|text| text.len() <= 128 * 1024)
            && self
                .result_omitted
                .as_deref()
                .is_none_or(|reason| matches!(reason, "sensitive" | "too_large"))
            && self.result.is_some() != self.result_omitted.is_some()
    }

    fn valid_for(&self, project_id: Uuid, run: &RunRecord) -> bool {
        self.valid()
            && self.project_id == project_id.to_string()
            && self.run_id == run.id
            && self.repository_id == run.target_repository_id.as_deref().unwrap_or_default()
            && phase_rank(&self.phase) <= phase_rank(&run.phase)
    }
}

#[derive(Clone)]
pub(crate) struct ToolEventContext {
    project_id: Uuid,
    run_id: Uuid,
    repository_id: String,
    phase: WorkflowPhase,
    requested_model_id: Option<String>,
    requested_language_id: Option<String>,
    compare_language_id: Option<String>,
    review_detail_model_ids: Option<Vec<String>>,
    review_layout_mode: Option<String>,
    find_query: Option<String>,
    area: Option<String>,
    operation_id: Option<Uuid>,
    event_kind: Option<ToolEventKind>,
    creation_attempt: bool,
    verified_creation_operation_id: Option<Uuid>,
    phase_write_snapshot: Option<String>,
    check_scope_complete: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WorkflowCallBinding {
    run_id: String,
    revision: u64,
    phase: WorkflowPhase,
    status: WorkflowStatus,
    target_repository_id: Option<String>,
}

impl WorkflowCallBinding {
    fn session_binding(&self) -> crate::sessions::WorkflowSessionBinding {
        let phase = match self.phase {
            WorkflowPhase::G0 => "g0",
            WorkflowPhase::G1 => "g1",
            WorkflowPhase::Handoff => "handoff",
            WorkflowPhase::G2 => "g2",
            WorkflowPhase::Pilot => "pilot",
            WorkflowPhase::Expansion => "expansion",
            WorkflowPhase::L0 => "l0",
            WorkflowPhase::Consolidation => "consolidation",
            WorkflowPhase::Q4Q5 => "q4_q5",
            WorkflowPhase::Acceptance => "acceptance",
        };
        crate::sessions::WorkflowSessionBinding {
            run_id: self.run_id.clone(),
            phase: phase.into(),
        }
    }

    pub(crate) fn matches_session(
        &self,
        binding: &crate::sessions::WorkflowSessionBinding,
        repository_id: &str,
    ) -> bool {
        self.session_binding() == *binding
            && (self.status == WorkflowStatus::InProgress
                || (self.phase == WorkflowPhase::Acceptance
                    && self.status == WorkflowStatus::NeedsCorrection))
            && (phase_rank(&self.phase) < phase_rank(&WorkflowPhase::G2)
                || self.target_repository_id.as_deref() == Some(repository_id))
    }
}

pub(crate) fn workflow_call_binding(
    data: &std::path::Path,
    project_id: &str,
) -> Result<Option<WorkflowCallBinding>, String> {
    let project_id = canonical_uuid(project_id).ok_or("invalid IMS project ID")?;
    project_error(projects::lookup(data, project_id)).map_err(|_| "IMS project unavailable")?;
    Ok(disk::latest(data, project_id)
        .map_err(|_| "IMS run state unavailable")?
        .map(|run| WorkflowCallBinding {
            run_id: run.id,
            revision: run.revision,
            phase: run.phase,
            status: run.status,
            target_repository_id: run.target_repository_id,
        }))
}

pub(crate) fn workflow_session_binding(
    data: &std::path::Path,
    project_id: &str,
    run_id: &str,
) -> Result<Option<crate::sessions::WorkflowSessionBinding>, String> {
    if canonical_uuid(run_id).is_none() {
        return Err("invalid IMS run ID".into());
    }
    Ok(workflow_call_binding(data, project_id)?
        .filter(|binding| binding.run_id == run_id)
        .map(|binding| binding.session_binding()))
}

pub(crate) fn source_matches_workflow_baseline(
    data: &std::path::Path,
    project_id: Uuid,
    binding: &crate::sessions::WorkflowSessionBinding,
    source_id: &str,
    content: &str,
) -> Result<bool, String> {
    let Some(run_id) = canonical_uuid(&binding.run_id) else {
        return Ok(false);
    };
    let Some(run) = disk::get(data, project_id, run_id)
        .map_err(|_| "Workflow baseline storage unavailable".to_string())?
    else {
        return Ok(false);
    };
    let digest = projects::source_digest(content);
    Ok(std::iter::once(&run.plan)
        .chain(run.source_baseline.iter())
        .any(|source| source.source_id == source_id && source.sha256 == digest))
}

fn tool_model_id_field(tool: &str) -> Option<&'static str> {
    match tool {
        "get_process_overview"
        | "describe_process"
        | "describe_process_map"
        | "review_process_model"
        | "get_detail_process_scope"
        | "get_breakdowns" => Some("modelId"),
        "get_navigation_tree" | "verify_process_coverage" => Some("rootModelId"),
        _ => None,
    }
}

fn check_tool(tool: &str) -> bool {
    matches!(
        tool,
        "review_process_model"
            | "describe_role"
            | "verify_handoffs"
            | "verify_document_links"
            | "list_untranslated_symbols"
            | "get_breakdowns"
            | "get_navigation_tree"
            | "verify_process_coverage"
            | "list_orphan_symbols"
    )
}

impl ToolEventContext {
    pub(crate) fn with_tool_arguments(mut self, tool: &str, arguments: &serde_json::Value) -> Self {
        self.requested_model_id = tool_model_id_field(tool)
            .and_then(|field| arguments.get(field))
            .and_then(serde_json::Value::as_str)
            .filter(|id| canonical_uuid(id).is_some())
            .map(str::to_owned);
        self.requested_language_id = (tool == "list_untranslated_symbols")
            .then(|| {
                arguments
                    .get("languageId")
                    .and_then(serde_json::Value::as_str)
            })
            .flatten()
            .filter(|id| canonical_uuid(id).is_some())
            .map(str::to_owned);
        self.compare_language_id = (tool == "list_untranslated_symbols")
            .then(|| {
                arguments
                    .get("compareLanguageId")
                    .and_then(serde_json::Value::as_str)
            })
            .flatten()
            .filter(|id| canonical_uuid(id).is_some())
            .map(str::to_owned);
        let absent = |key| arguments.get(key).is_none_or(serde_json::Value::is_null);
        if tool == "find_models" {
            self.find_query = arguments
                .get("query")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|query| !query.is_empty() && query.len() <= 160)
                .map(str::to_owned);
        }
        if tool == "review_process_model" {
            self.review_detail_model_ids = arguments
                .get("detailModelIds")
                .and_then(serde_json::Value::as_array)
                .and_then(|ids| {
                    let mut ids = ids
                        .iter()
                        .map(|id| {
                            id.as_str()
                                .and_then(canonical_uuid)
                                .map(|id| id.to_string())
                        })
                        .collect::<Option<Vec<_>>>()?;
                    ids.sort_unstable();
                    ids.dedup();
                    (!ids.is_empty() && ids.len() <= 64).then_some(ids)
                });
            self.review_layout_mode = arguments
                .get("layoutMode")
                .and_then(serde_json::Value::as_str)
                .filter(|mode| {
                    matches!(
                        *mode,
                        "linear" | "parallelTracks" | "peerRows" | "threeBand" | "auto"
                    )
                })
                .map(str::to_owned);
        }
        self.check_scope_complete = match tool {
            "verify_document_links" => Some(
                absent("languageId")
                    && absent("documentIds")
                    && arguments
                        .get("requireRootsIfDocuments")
                        .and_then(serde_json::Value::as_bool)
                        != Some(false),
            ),
            "list_orphan_symbols" => Some(
                absent("titlePrefix")
                    && absent("objectType")
                    && arguments
                        .get("includeUsedOnCanvas")
                        .and_then(serde_json::Value::as_bool)
                        != Some(true),
            ),
            "list_untranslated_symbols" => Some(absent("objectType")),
            _ => None,
        };
        self.creation_attempt = tool == "create_process_model"
            || (matches!(tool, "apply_model_proposal" | "create_process_map")
                && !arguments.get("modelId").is_some_and(|id| !id.is_null()));
        self
    }

    pub(crate) fn with_verified_creation(mut self, operation_id: Uuid) -> Self {
        self.verified_creation_operation_id = Some(operation_id);
        self
    }

    pub(crate) fn with_phase_write_snapshot(mut self, snapshot: String) -> Self {
        self.phase_write_snapshot = Some(snapshot);
        self
    }

    /// Model writes in these phases must come from a registered modelM8 process.
    pub(crate) fn needs_registered_write_scope(&self, tool: &str) -> bool {
        tool != "lock_write_repository"
            && matches!(
                self.phase,
                WorkflowPhase::Pilot
                    | WorkflowPhase::Expansion
                    | WorkflowPhase::L0
                    | WorkflowPhase::Consolidation
            )
    }

    pub(crate) fn for_started_write(mut self, operation_id: Uuid) -> Self {
        self.operation_id = Some(operation_id);
        self.event_kind = Some(ToolEventKind::Started);
        self
    }

    pub(crate) fn for_finished_write(mut self, operation_id: Uuid) -> Self {
        self.operation_id = Some(operation_id);
        self.event_kind = Some(ToolEventKind::Finished);
        self
    }
}

/// The server event that records which Expansion area the following writes belong to.
const ACTIVE_AREA_EVENT: &str = "__ims_active_area";

/// The area named by the latest active-area event of an Expansion run.
fn active_area(events: &[ModelToolEvent]) -> Option<String> {
    events
        .iter()
        .filter(|event| event.tool == ACTIVE_AREA_EVENT && event.version == 7)
        .max_by_key(|event| event.recorded_at_ms)
        .and_then(|event| event.area.clone())
}

pub(crate) fn tool_event_context(
    data: &std::path::Path,
    project_id: &str,
    repository_id: &str,
) -> Result<Option<ToolEventContext>, String> {
    let project_id = canonical_uuid(project_id).ok_or("invalid IMS project ID")?;
    if canonical_uuid(repository_id).is_none() {
        return Err("invalid repository ID".into());
    }
    project_error(projects::lookup(data, project_id)).map_err(|_| "IMS project unavailable")?;
    let latest = disk::latest(data, project_id).map_err(|_| "IMS run state unavailable")?;
    let Some(run) = latest.filter(|run| {
        run.status == WorkflowStatus::InProgress
            && run.target_repository_id.as_deref() == Some(repository_id)
            && matches!(
                run.phase,
                WorkflowPhase::G2
                    | WorkflowPhase::Pilot
                    | WorkflowPhase::Expansion
                    | WorkflowPhase::L0
                    | WorkflowPhase::Consolidation
                    | WorkflowPhase::Q4Q5
            )
    }) else {
        return Ok(None);
    };
    let mut context = ToolEventContext {
        project_id,
        run_id: canonical_uuid(&run.id).ok_or("invalid IMS run ID")?,
        repository_id: repository_id.to_owned(),
        phase: run.phase,
        requested_model_id: None,
        requested_language_id: None,
        compare_language_id: None,
        review_detail_model_ids: None,
        review_layout_mode: None,
        find_query: None,
        area: None,
        operation_id: None,
        event_kind: None,
        creation_attempt: false,
        verified_creation_operation_id: None,
        phase_write_snapshot: None,
        check_scope_complete: None,
    };
    if context.phase == WorkflowPhase::Expansion {
        let texts = projects::list_run_tool_event_texts(data, project_id, context.run_id)?;
        context.area = active_area(&server_tool_events(texts, &context)?);
    }
    Ok(Some(context))
}

pub(crate) async fn store_model_tool_event(
    data: std::path::PathBuf,
    context: ToolEventContext,
    tool: &str,
    outcome: ToolCallOutcome,
    approval_id: Option<Uuid>,
    result: Option<String>,
    result_omitted: Option<&str>,
) -> Result<Uuid, String> {
    let recorded_at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| "system clock is before Unix epoch")?
        .as_millis()
        .try_into()
        .map_err(|_| "tool event timestamp overflow")?;
    let event = ModelToolEvent {
        version: if context.phase_write_snapshot.is_some() {
            5
        } else if context.creation_attempt || context.verified_creation_operation_id.is_some() {
            4
        } else if context.operation_id.is_some() {
            3
        } else {
            2
        },
        event_id: Uuid::new_v4().to_string(),
        project_id: context.project_id.to_string(),
        run_id: context.run_id.to_string(),
        repository_id: context.repository_id,
        phase: context.phase,
        tool: tool.to_owned(),
        outcome,
        recorded_at_ms,
        approval_id: approval_id.map(|id| id.to_string()),
        requested_model_id: context.requested_model_id,
        requested_language_id: context.requested_language_id,
        compare_language_id: context.compare_language_id,
        review_detail_model_ids: context.review_detail_model_ids,
        review_layout_mode: context.review_layout_mode,
        find_query: context.find_query,
        area: context.area,
        operation_id: context.operation_id.map(|id| id.to_string()),
        event_kind: context.event_kind,
        creation_attempt: context.creation_attempt.then_some(true),
        verified_creation_operation_id: context
            .verified_creation_operation_id
            .map(|id| id.to_string()),
        phase_write_snapshot: context.phase_write_snapshot,
        check_scope_complete: context.check_scope_complete,
        result,
        result_omitted: result_omitted.map(str::to_owned),
    };
    if !event.valid() {
        return Err("Model tool event did not pass validation".into());
    }
    let text = serde_json::to_string(&event).map_err(|_| "Could not serialize model tool event")?;
    let event_id = Uuid::parse_str(&event.event_id).map_err(|_| "invalid event ID")?;
    projects::store_run_tool_event(data, context.project_id, context.run_id, event_id, text)
        .await?;
    Ok(event_id)
}

pub(crate) fn unresolved_model_writes(
    data: &std::path::Path,
    context: &ToolEventContext,
) -> Result<bool, String> {
    let texts = projects::list_run_tool_event_texts(data, context.project_id, context.run_id)?;
    unresolved_model_write_events(texts, context)
}

fn unresolved_model_write_events(
    texts: Vec<(bool, String)>,
    context: &ToolEventContext,
) -> Result<bool, String> {
    let events = server_tool_events(texts, context)?;
    Ok(model_write_state(&events)?.0)
}

fn server_tool_events(
    texts: Vec<(bool, String)>,
    context: &ToolEventContext,
) -> Result<Vec<ModelToolEvent>, String> {
    let mut events = Vec::new();
    for (server_recorded, text) in texts {
        if !server_recorded {
            continue;
        }
        let event: ModelToolEvent =
            serde_json::from_str(&text).map_err(|_| "invalid server tool event")?;
        if !event.valid()
            || event.project_id != context.project_id.to_string()
            || event.run_id != context.run_id.to_string()
            || event.repository_id != context.repository_id
        {
            return Err("server tool event identity mismatch".into());
        }
        events.push(event);
    }
    Ok(events)
}

fn phase_write_snapshot(events: &[ModelToolEvent], phase: &WorkflowPhase) -> String {
    let mut ids = events
        .iter()
        .filter(|event| &event.phase == phase && event.operation_id.is_some())
        .map(|event| event.event_id.as_str())
        .collect::<Vec<_>>();
    ids.sort_unstable();
    let mut digest = Sha256::new();
    for id in ids {
        digest.update(id.as_bytes());
    }
    digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn write_snapshot(events: &[ModelToolEvent]) -> String {
    let mut ids = events
        .iter()
        .filter(|event| event.operation_id.is_some())
        .map(|event| event.event_id.as_str())
        .collect::<Vec<_>>();
    ids.sort_unstable();
    let mut digest = Sha256::new();
    for id in ids {
        digest.update(id.as_bytes());
    }
    digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RecoveryDecision {
    decision_run_revision: u64,
    source_run_id: String,
    source_revision: u64,
    source_write_snapshot: String,
    inspection_event_id: String,
    notes: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RecoveryRequest {
    expected_revision: u64,
    source_run_id: String,
    source_revision: u64,
    source_write_snapshot: String,
    inspection_event_id: String,
    notes: String,
    confirmed: bool,
}

pub(crate) fn snapshot_for_check(
    data: &std::path::Path,
    context: &ToolEventContext,
    tool: &str,
) -> Result<Option<String>, String> {
    if !check_tool(tool) {
        return Ok(None);
    }
    let texts = projects::list_run_tool_event_texts(data, context.project_id, context.run_id)?;
    let events = server_tool_events(texts, context)?;
    model_write_state(&events)?;
    Ok(Some(phase_write_snapshot(&events, &context.phase)))
}

/// The instance ID of a modelM8 3.0 or later `get_write_scope` answer that shows
/// direct writes, a required lock and a lock on `repository_id`.
pub(crate) fn write_scope_instance(result: &str, repository_id: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(result).ok()?;
    let scope = if value.get("config").is_some() {
        &value
    } else {
        &value["data"]
    };
    let major = scope["instance"]["modelm8Version"]
        .as_str()?
        .split('.')
        .next()?
        .parse::<u64>()
        .ok()?;
    (scope["config"]["writeMode"].as_str() == Some("direct")
        && scope["config"]["allowWrites"].as_bool() == Some(true)
        && scope["config"]["requireLockBeforeWrite"].as_bool() == Some(true)
        && scope["locked"].as_bool() == Some(true)
        && scope["repositoryId"].as_str() == Some(repository_id)
        && major >= 3)
        .then(|| scope["instance"]["instanceId"].as_str())
        .flatten()
        .and_then(canonical_uuid)
        .map(|id| id.to_string())
}

fn registered_write_instances(
    events: &[ModelToolEvent],
    repository_id: &str,
    phase: Option<&WorkflowPhase>,
) -> BTreeSet<String> {
    events
        .iter()
        .filter(|event| {
            event.tool == "get_write_scope"
                && event.outcome == ToolCallOutcome::Succeeded
                && event.operation_id.is_none()
                && phase.is_none_or(|phase| &event.phase == phase)
        })
        .filter_map(|event| write_scope_instance(event.result.as_deref()?, repository_id))
        .collect()
}

/// Whether the live `get_write_scope` answer belongs to a modelM8 process that this
/// run registered, so a restart with other settings cannot write unnoticed.
pub(crate) fn live_write_scope_registered(
    data: &std::path::Path,
    context: &ToolEventContext,
    live_result: &str,
) -> Result<bool, String> {
    let Some(instance) = write_scope_instance(live_result, &context.repository_id) else {
        return Ok(false);
    };
    let texts = projects::list_run_tool_event_texts(data, context.project_id, context.run_id)?;
    let events = server_tool_events(texts, context)?;
    Ok(registered_write_instances(&events, &context.repository_id, None).contains(&instance))
}

fn g2_write_scope_registered(
    data: &std::path::Path,
    project_id: Uuid,
    run: &RunRecord,
    repository_id: &str,
) -> Result<bool, String> {
    let context = ToolEventContext {
        project_id,
        run_id: canonical_uuid(&run.id).ok_or("invalid IMS run ID")?,
        repository_id: repository_id.to_owned(),
        phase: WorkflowPhase::G2,
        requested_model_id: None,
        requested_language_id: None,
        compare_language_id: None,
        review_detail_model_ids: None,
        review_layout_mode: None,
        find_query: None,
        area: None,
        operation_id: None,
        event_kind: None,
        creation_attempt: false,
        verified_creation_operation_id: None,
        phase_write_snapshot: None,
        check_scope_complete: None,
    };
    let texts = projects::list_run_tool_event_texts(data, project_id, context.run_id)?;
    let events = server_tool_events(texts, &context)?;
    let snapshot = phase_write_snapshot(&events, &WorkflowPhase::G2);
    let smoke_verified = events.iter().any(|event| {
        event.tool == "verify_document_links"
            && event.phase == WorkflowPhase::G2
            && event.outcome == ToolCallOutcome::Succeeded
            && event.check_scope_complete == Some(true)
            && event.phase_write_snapshot.as_deref() == Some(snapshot.as_str())
            && check_result_passes(event)
    });
    Ok(smoke_verified
        && !registered_write_instances(&events, repository_id, Some(&WorkflowPhase::G2)).is_empty())
}

fn created_model_id(event: &ModelToolEvent) -> Option<String> {
    let result: serde_json::Value = serde_json::from_str(event.result.as_deref()?).ok()?;
    let id = match event.tool.as_str() {
        "create_process_model" => {
            if result["writeMode"].as_str() != Some("direct") {
                return None;
            }
            let direct = result["data"]["uuid"].as_str();
            let nested = result["data"]["model"]["uuid"].as_str();
            if direct.is_some() && nested.is_some() && direct != nested {
                return None;
            }
            direct.or(nested)?
        }
        "apply_model_proposal" | "create_process_map" => result["data"]["modelId"].as_str()?,
        _ => return None,
    };
    canonical_uuid(id).map(|id| id.to_string())
}

fn overview_confirms_model(result: &str, model_id: &str) -> bool {
    let Ok(result) = serde_json::from_str::<serde_json::Value>(result) else {
        return false;
    };
    result["data"]["uuid"].as_str() == Some(model_id)
        && result["data"]["modelType"]
            .as_str()
            .is_some_and(|model_type| {
                matches!(
                    model_type.to_ascii_lowercase().as_str(),
                    "process" | "process_model" | "swimlane" | "swimlane_model"
                )
            })
}

struct CreatedModel {
    operation_id: Uuid,
    model_id: String,
    phase: WorkflowPhase,
    area: Option<String>,
    tool: String,
    verified: bool,
}

fn model_write_state(events: &[ModelToolEvent]) -> Result<(bool, Vec<CreatedModel>), String> {
    let mut operations = std::collections::BTreeMap::new();
    for event in events {
        if let (Some(id), Some(kind)) = (&event.operation_id, &event.event_kind) {
            let entry = operations.entry(id).or_insert_with(|| (None, None));
            let slot = match kind {
                ToolEventKind::Started => &mut entry.0,
                ToolEventKind::Finished => &mut entry.1,
            };
            if slot.replace(event).is_some() {
                return Err("duplicate tool operation event".into());
            }
        }
    }
    let mut unresolved = false;
    let mut created = Vec::new();
    for (id, (started, finished)) in operations {
        let Some(started) = started else {
            return Err("tool operation has no start event".into());
        };
        let Some(finished) = finished else {
            unresolved = true;
            continue;
        };
        if (
            started.tool.as_str(),
            &started.phase,
            &started.approval_id,
            started.creation_attempt,
        ) != (
            finished.tool.as_str(),
            &finished.phase,
            &finished.approval_id,
            finished.creation_attempt,
        ) {
            return Err("tool operation result does not match its start".into());
        }
        if !matches!(
            finished.outcome,
            ToolCallOutcome::Succeeded | ToolCallOutcome::NotExecuted
        ) {
            unresolved = true;
        } else if started.creation_attempt == Some(true)
            && finished.outcome == ToolCallOutcome::Succeeded
        {
            let Some(model_id) = created_model_id(finished) else {
                unresolved = true;
                continue;
            };
            let verified = events.iter().any(|event| {
                event.verified_creation_operation_id.as_ref() == Some(id)
                    && event.phase == started.phase
                    && event.requested_model_id.as_deref() == Some(model_id.as_str())
                    && event
                        .result
                        .as_deref()
                        .is_some_and(|result| overview_confirms_model(result, &model_id))
            });
            if created
                .iter()
                .any(|previous: &CreatedModel| previous.model_id == model_id)
            {
                return Err("multiple creation operations returned the same model ID".into());
            }
            unresolved |= !verified;
            created.push(CreatedModel {
                operation_id: canonical_uuid(id).ok_or("invalid operation ID")?,
                model_id,
                phase: started.phase.clone(),
                area: started.area.clone(),
                tool: started.tool.clone(),
                verified,
            });
        }
    }
    Ok((unresolved, created))
}

pub(crate) fn verified_creation_for_readback(
    data: &std::path::Path,
    context: &ToolEventContext,
    tool: &str,
    arguments: &serde_json::Value,
    result: &str,
) -> Result<Option<Uuid>, String> {
    if tool != "get_process_overview" {
        return Ok(None);
    }
    let Some(model_id) = arguments
        .get("modelId")
        .and_then(serde_json::Value::as_str)
        .filter(|id| canonical_uuid(id).is_some())
    else {
        return Ok(None);
    };
    if !overview_confirms_model(result, model_id) {
        return Ok(None);
    }
    let texts = projects::list_run_tool_event_texts(data, context.project_id, context.run_id)?;
    let events = server_tool_events(texts, context)?;
    let (_, created) = model_write_state(&events)?;
    let mut matches = created
        .into_iter()
        .filter(|item| item.model_id == model_id && !item.verified && item.phase == context.phase);
    let Some(item) = matches.next() else {
        return Ok(None);
    };
    if matches.next().is_some() {
        return Err("multiple creation operations returned the same model ID".into());
    }
    Ok(Some(item.operation_id))
}

fn pilot_models_verified(
    data: &std::path::Path,
    project_id: Uuid,
    run_id: Uuid,
    repository_id: &str,
    evidence: &PilotEvidence,
) -> Result<bool, String> {
    let created = recorded_created_models(data, project_id, run_id, repository_id)?;
    Ok(evidence
        .detail_model_ids
        .iter()
        .chain(evidence.overview_model_id.iter())
        .all(|model_id| {
            created.iter().any(|item| {
                item.phase == WorkflowPhase::Pilot && item.verified && &item.model_id == model_id
            })
        }))
}

fn recorded_created_models(
    data: &std::path::Path,
    project_id: Uuid,
    run_id: Uuid,
    repository_id: &str,
) -> Result<Vec<CreatedModel>, String> {
    let context = ToolEventContext {
        project_id,
        run_id,
        repository_id: repository_id.to_owned(),
        phase: WorkflowPhase::Pilot,
        requested_model_id: None,
        requested_language_id: None,
        compare_language_id: None,
        review_detail_model_ids: None,
        review_layout_mode: None,
        find_query: None,
        area: None,
        operation_id: None,
        event_kind: None,
        creation_attempt: false,
        verified_creation_operation_id: None,
        phase_write_snapshot: None,
        check_scope_complete: None,
    };
    let texts = projects::list_run_tool_event_texts(data, project_id, run_id)?;
    let events = server_tool_events(texts, &context)?;
    let (_, created) = model_write_state(&events)?;
    Ok(created)
}

struct CheckScopes<'a> {
    requested_models: &'a [(&'a str, Vec<&'a str>)],
    navigation_models: &'a [&'a str],
    navigation_edges: &'a [(&'a str, &'a str)],
    coverage_register: &'a [G1Process],
    compare_language: Option<&'a str>,
    overview_reviews: &'a [(&'a str, Vec<&'a str>, Option<&'a str>)],
    area: Option<&'a str>,
    handoff_rows: &'a [(String, &'a str, &'a str)],
    allow_unresolved: bool,
}

fn recorded_tool_checks_match<'a>(
    data: &std::path::Path,
    project_id: Uuid,
    run_id: Uuid,
    repository_id: &str,
    phase: WorkflowPhase,
    checks: impl IntoIterator<Item = &'a ToolCheckEvidence>,
    scopes: CheckScopes<'_>,
) -> Result<bool, String> {
    let context = ToolEventContext {
        project_id,
        run_id,
        repository_id: repository_id.to_owned(),
        phase: phase.clone(),
        requested_model_id: None,
        requested_language_id: None,
        compare_language_id: None,
        review_detail_model_ids: None,
        review_layout_mode: None,
        find_query: None,
        area: None,
        operation_id: None,
        event_kind: None,
        creation_attempt: false,
        verified_creation_operation_id: None,
        phase_write_snapshot: None,
        check_scope_complete: None,
    };
    let texts = projects::list_run_tool_event_texts(data, project_id, run_id)?;
    let events = server_tool_events(texts, &context)?;
    if model_write_state(&events)?.0 && !scopes.allow_unresolved {
        return Ok(false);
    }
    let snapshot = phase_write_snapshot(&events, &phase);
    Ok(checks.into_iter().all(|check| {
        check.event_id.as_ref().is_some_and(|id| {
            events.iter().any(|event| {
                &event.event_id == id
                    && event.phase == phase
                    && event.tool == check.tool
                    && (check.tool != "list_untranslated_symbols"
                        || event.requested_language_id == check.language_id)
                    && (check.tool != "list_untranslated_symbols"
                        || event.compare_language_id.as_deref() == scopes.compare_language)
                    && (check.tool != "review_process_model"
                        || review_arguments_match(event, scopes.overview_reviews))
                    && scopes
                        .area
                        .is_none_or(|area| event.area.as_deref() == Some(area))
                    && (!check.passed
                        || event.tool != "verify_handoffs"
                        || handoffs_cover_contract(event, scopes.handoff_rows))
                    && event.operation_id.is_none()
                    && event.result.is_some()
                    && event.phase_write_snapshot.as_deref() == Some(snapshot.as_str())
                    && scopes
                        .requested_models
                        .iter()
                        .find(|(tool, _)| *tool == check.tool)
                        .is_none_or(|(_, models)| {
                            event
                                .requested_model_id
                                .as_deref()
                                .is_some_and(|id| models.contains(&id))
                        })
                    && (event.outcome == ToolCallOutcome::Succeeded
                        || (!check.passed && event.outcome == ToolCallOutcome::Failed))
                    && (!check.passed || check_result_passes(event))
                    && (!check.passed
                        || event.tool != "get_navigation_tree"
                        || navigation_covers_models(
                            event,
                            scopes.navigation_models,
                            scopes.navigation_edges,
                        ))
                    && (!check.passed
                        || event.tool != "verify_process_coverage"
                        || coverage_matches_register(event, scopes.coverage_register))
            })
        })
    }))
}

/// An overview or L0 review must name its detail models, and L0 its band layout;
/// a review without them does not check the map's scope. An overview names all
/// of its area's details. L0 (`threeBand`) names the models on its core spine,
/// which must be a non-empty subset of the registered models.
fn review_arguments_match(
    event: &ModelToolEvent,
    overviews: &[(&str, Vec<&str>, Option<&str>)],
) -> bool {
    let Some((_, details, layout)) = overviews
        .iter()
        .find(|(model, _, _)| event.requested_model_id.as_deref() == Some(*model))
    else {
        return true;
    };
    let expected = details.iter().copied().collect::<BTreeSet<_>>();
    let observed = event
        .review_detail_model_ids
        .iter()
        .flatten()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    let scope_matches = if *layout == Some("threeBand") {
        !observed.is_empty() && observed.is_subset(&expected)
    } else {
        observed == expected
    };
    !expected.is_empty()
        && scope_matches
        && layout.is_none_or(|layout| event.review_layout_mode.as_deref() == Some(layout))
}

/// A passing `verify_handoffs` result must contain a passing row for each contract
/// row: the business object from the producer's to the consumer's detail model.
fn handoffs_cover_contract(event: &ModelToolEvent, rows: &[(String, &str, &str)]) -> bool {
    if rows.is_empty() {
        return true;
    }
    let Some(results) = event
        .result
        .as_deref()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .and_then(|result| result["data"]["results"].as_array().cloned())
    else {
        return false;
    };
    rows.iter().all(|(business_object, producer, consumer)| {
        results.iter().any(|row| {
            row["pass"].as_bool() == Some(true)
                && row["fromModelId"].as_str() == Some(*producer)
                && row["toModelId"].as_str() == Some(*consumer)
                && row["title"]
                    .as_str()
                    .is_some_and(|title| title.trim().to_lowercase() == *business_object)
        })
    })
}

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ProcessModel {
    process_title: String,
    model_id: String,
}

/// Template phase 6, after L0 and before the read-only Q4/Q5.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ConsolidationEvidenceArtifact {
    version: u8,
    project_id: String,
    run_id: String,
    target_repository_id: String,
    /// Which detail model realises each G1 register process named in the handoff contract.
    process_models: Vec<ProcessModel>,
    checks: Vec<ToolCheckEvidence>,
}

impl ConsolidationEvidenceArtifact {
    fn valid(&self) -> bool {
        // Only the processes named in the handoff contract need a model, so there may be none.
        self.version == 1
            && self.process_models.len() <= 256
            && self
                .process_models
                .iter()
                .all(|item| canonical_uuid(&item.model_id).is_some())
            && self
                .process_models
                .iter()
                .map(|item| &item.process_title)
                .collect::<BTreeSet<_>>()
                .len()
                == self.process_models.len()
            && self
                .process_models
                .iter()
                .map(|item| &item.model_id)
                .collect::<BTreeSet<_>>()
                .len()
                == self.process_models.len()
            && check_set_valid(
                &self.checks,
                &[
                    "verify_handoffs",
                    "list_orphan_symbols",
                    "list_untranslated_symbols",
                    "describe_role",
                    "verify_document_links",
                ],
            )
            && self.checks.iter().all(|check| check.event_id.is_some())
    }

    /// The contract rows with the business object lowercased and both processes
    /// replaced by their mapped detail models, or `None` if a process is unmapped.
    fn contract_models<'a>(
        &'a self,
        handoff: &HandoffArtifact,
    ) -> Option<Vec<(String, &'a str, &'a str)>> {
        let model = |title: &str| {
            self.process_models
                .iter()
                .find(|item| item.process_title == title)
                .map(|item| item.model_id.as_str())
        };
        handoff
            .contract_rows
            .iter()
            .map(|row| {
                Some((
                    row.business_object.trim().to_lowercase(),
                    model(&row.producer_process)?,
                    model(&row.consumer_process)?,
                ))
            })
            .collect()
    }
}

fn pilot_checks_verified(
    data: &std::path::Path,
    project_id: Uuid,
    run_id: Uuid,
    repository_id: &str,
    evidence: &PilotEvidence,
    setup: &G2Setup,
) -> Result<bool, String> {
    if !evidence.ready_for_review()
        || !translation_languages_complete(&evidence.checks, &setup.language_ids)
    {
        return Ok(false);
    }
    let pilot_overview = evidence
        .overview_model_id
        .as_deref()
        .map(|overview| {
            (
                overview,
                evidence
                    .detail_model_ids
                    .iter()
                    .map(String::as_str)
                    .collect(),
                None,
            )
        })
        .into_iter()
        .collect::<Vec<_>>();
    for review in &evidence.model_reviews {
        if !recorded_tool_checks_match(
            data,
            project_id,
            run_id,
            repository_id,
            WorkflowPhase::Pilot,
            [&review.check],
            CheckScopes {
                requested_models: &[("review_process_model", vec![&review.model_id])],
                navigation_models: &[],
                navigation_edges: &[],
                coverage_register: &[],
                compare_language: None,
                overview_reviews: &pilot_overview,
                area: None,
                handoff_rows: &[],
                allow_unresolved: true,
            },
        )? {
            return Ok(false);
        }
    }
    for item in &evidence.model_breakdowns {
        if !recorded_tool_checks_match(
            data,
            project_id,
            run_id,
            repository_id,
            WorkflowPhase::Pilot,
            [&item.check],
            CheckScopes {
                requested_models: &[("get_breakdowns", vec![&item.model_id])],
                navigation_models: &[],
                navigation_edges: &[],
                coverage_register: &[],
                compare_language: None,
                overview_reviews: &[],
                area: None,
                handoff_rows: &[],
                allow_unresolved: true,
            },
        )? {
            return Ok(false);
        }
    }
    recorded_tool_checks_match(
        data,
        project_id,
        run_id,
        repository_id,
        WorkflowPhase::Pilot,
        &evidence.checks,
        CheckScopes {
            requested_models: &[],
            navigation_models: &[],
            navigation_edges: &[],
            coverage_register: &[],
            compare_language: translation_compare_language(&setup.language_ids),
            overview_reviews: &[],
            area: None,
            handoff_rows: &[],
            allow_unresolved: true,
        },
    )
}

fn expansion_reviews_verified(
    data: &std::path::Path,
    project_id: Uuid,
    run_id: Uuid,
    repository_id: &str,
    artifact: &ExpansionEvidenceArtifact,
) -> Result<bool, String> {
    let area_overviews = artifact
        .areas
        .iter()
        .filter_map(|area| {
            Some((
                area.overview_model_id.as_deref()?,
                area.detail_model_ids.iter().map(String::as_str).collect(),
                None,
            ))
        })
        .collect::<Vec<_>>();
    for (area, review) in artifact
        .areas
        .iter()
        .flat_map(|area| area.model_reviews.iter().map(move |review| (area, review)))
    {
        if !recorded_tool_checks_match(
            data,
            project_id,
            run_id,
            repository_id,
            WorkflowPhase::Expansion,
            [&review.check],
            CheckScopes {
                requested_models: &[("review_process_model", vec![&review.model_id])],
                navigation_models: &[],
                navigation_edges: &[],
                coverage_register: &[],
                compare_language: None,
                overview_reviews: &area_overviews,
                area: Some(&area.name),
                handoff_rows: &[],
                allow_unresolved: false,
            },
        )? {
            return Ok(false);
        }
    }
    for (area, item) in artifact
        .areas
        .iter()
        .flat_map(|area| area.model_breakdowns.iter().map(move |item| (area, item)))
    {
        if !recorded_tool_checks_match(
            data,
            project_id,
            run_id,
            repository_id,
            WorkflowPhase::Expansion,
            [&item.check],
            CheckScopes {
                requested_models: &[("get_breakdowns", vec![&item.model_id])],
                navigation_models: &[],
                navigation_edges: &[],
                coverage_register: &[],
                compare_language: None,
                overview_reviews: &[],
                area: Some(&area.name),
                handoff_rows: &[],
                allow_unresolved: false,
            },
        )? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn coverage_matches_register(event: &ModelToolEvent, register: &[G1Process]) -> bool {
    let Some(rows) = event
        .result
        .as_deref()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .and_then(|result| result["data"]["rows"].as_array().cloned())
    else {
        return false;
    };
    if register.is_empty() || rows.len() != register.len() {
        return false;
    }
    let expected = register
        .iter()
        .map(|process| process.title.as_str())
        .collect::<BTreeSet<_>>();
    let actual = rows
        .iter()
        .filter_map(|row| {
            let object = row["expected"].as_object()?;
            (object.len() == 1)
                .then(|| object.get("title")?.as_str())
                .flatten()
        })
        .collect::<BTreeSet<_>>();
    actual.len() == rows.len() && actual == expected
}

fn navigation_covers_models(
    event: &ModelToolEvent,
    expected: &[&str],
    expected_edges: &[(&str, &str)],
) -> bool {
    fn collect<'a>(
        node: &'a serde_json::Value,
        models: &mut BTreeSet<&'a str>,
        edges: &mut BTreeSet<(&'a str, &'a str)>,
    ) -> bool {
        let Some(model_id) = node["modelId"]
            .as_str()
            .filter(|id| canonical_uuid(id).is_some())
        else {
            return false;
        };
        let Some(children) = node["children"].as_array() else {
            return false;
        };
        models.insert(model_id);
        children.iter().all(|child| {
            if let Some(child_id) = child["modelId"].as_str() {
                edges.insert((model_id, child_id));
            }
            collect(child, models, edges)
        })
    }

    let Some(result) = event
        .result
        .as_deref()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
    else {
        return false;
    };
    let Some(roots) = result["data"]["roots"].as_array() else {
        return false;
    };
    let mut models = BTreeSet::new();
    let mut edges = BTreeSet::new();
    roots.len() == 1
        && roots[0]["modelId"].as_str() == event.requested_model_id.as_deref()
        && collect(&roots[0], &mut models, &mut edges)
        && expected.iter().all(|model| models.contains(model))
        && expected_edges.iter().all(|edge| edges.contains(edge))
}

fn check_result_passes(event: &ModelToolEvent) -> bool {
    if matches!(
        event.tool.as_str(),
        "verify_document_links" | "list_orphan_symbols" | "list_untranslated_symbols"
    ) && event.check_scope_complete != Some(true)
    {
        return false;
    }
    let Some(result) = event
        .result
        .as_deref()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
    else {
        return !matches!(
            event.tool.as_str(),
            "review_process_model"
                | "get_breakdowns"
                | "get_navigation_tree"
                | "verify_process_coverage"
                | "verify_handoffs"
                | "verify_document_links"
                | "list_orphan_symbols"
                | "list_untranslated_symbols"
        );
    };
    let data = &result["data"];
    match event.tool.as_str() {
        "get_breakdowns" => result["breakdowns"].as_array().is_some_and(|links| {
            !links.is_empty()
                && links.iter().any(|link| {
                    link["symbol"]
                        .as_str()
                        .or_else(|| link["symbol"]["uuid"].as_str())
                        .is_some_and(|id| canonical_uuid(id).is_some())
                })
        }),
        "review_process_model" => {
            result["modelId"].as_str() == event.requested_model_id.as_deref()
                && event.requested_model_id.is_some()
                && result["ok"].as_bool() == Some(true)
                && result["summary"]["ok"].as_bool() == Some(true)
                && result["summary"]["errorCount"].as_u64() == Some(0)
                && result["findings"].as_array().is_some_and(|findings| {
                    findings.iter().all(|finding| {
                        matches!(finding["severity"].as_str(), Some("warning" | "info"))
                    })
                })
        }
        "get_navigation_tree" => {
            data["missingUpwardLinks"]
                .as_array()
                .is_some_and(Vec::is_empty)
                && data["roots"].as_array().is_some_and(|roots| {
                    roots
                        .iter()
                        .any(|root| root["modelId"].as_str() == event.requested_model_id.as_deref())
                })
        }
        "verify_process_coverage" => {
            data["allPass"].as_bool() == Some(true)
                && data["rows"].as_array().is_some_and(|rows| {
                    !rows.is_empty()
                        && data["total"].as_u64() == Some(rows.len() as u64)
                        && data["passCount"].as_u64() == Some(rows.len() as u64)
                        && rows.iter().all(|row| {
                            row["pass"].as_bool() == Some(true)
                                && row["covered"].as_bool() == Some(true)
                                && row["reachableFromRoot"].as_bool() == Some(true)
                                && row["matches"].as_array().is_some_and(|matches| {
                                    !matches.is_empty()
                                        && matches.iter().all(|item| {
                                            item["modelId"]
                                                .as_str()
                                                .is_some_and(|id| canonical_uuid(id).is_some())
                                        })
                                })
                        })
                })
        }
        "verify_handoffs" => {
            data["allPass"].as_bool() == Some(true)
                && data["results"].as_array().is_some_and(|rows| {
                    !rows.is_empty()
                        && data["total"].as_u64() == Some(rows.len() as u64)
                        && rows.iter().all(|row| {
                            row["pass"].as_bool() == Some(true) && row.get("ioCheckError").is_none()
                        })
                })
        }
        "verify_document_links" => {
            data["allPass"].as_bool() == Some(true) && data["truncated"].as_bool() == Some(false)
        }
        "list_orphan_symbols" => {
            data["orphanCount"].as_u64() == Some(0) && data["truncated"].as_bool() == Some(false)
        }
        "list_untranslated_symbols" => {
            data["total"].as_u64() == Some(0)
                && data["languageId"]
                    .as_str()
                    .is_some_and(|id| event.requested_language_id.as_deref() == Some(id))
        }
        _ => true,
    }
}

pub(crate) fn ensure_model_write_event_capacity(
    data: &std::path::Path,
    context: &ToolEventContext,
) -> Result<(), String> {
    projects::ensure_tool_write_event_capacity(data, context.project_id, context.run_id)
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
enum WorkflowGate {
    G0,
    G1,
    Handoff,
    G2,
    G3,
    Expansion,
    L0,
    Consolidation,
    Q4,
    Q5,
    Delivery,
}

fn gate_allowed_in_phase(gate: &WorkflowGate, phase: &WorkflowPhase) -> bool {
    match gate {
        WorkflowGate::G0 => true,
        WorkflowGate::G1 => !matches!(phase, WorkflowPhase::G0),
        WorkflowGate::Handoff => phase_rank(phase) >= phase_rank(&WorkflowPhase::G2),
        WorkflowGate::G2 => phase_rank(phase) >= phase_rank(&WorkflowPhase::G2),
        WorkflowGate::G3 => phase_rank(phase) >= phase_rank(&WorkflowPhase::Pilot),
        WorkflowGate::Expansion => phase_rank(phase) >= phase_rank(&WorkflowPhase::Expansion),
        WorkflowGate::L0 => phase_rank(phase) >= phase_rank(&WorkflowPhase::L0),
        WorkflowGate::Consolidation => {
            phase_rank(phase) >= phase_rank(&WorkflowPhase::Consolidation)
        }
        WorkflowGate::Q4 | WorkflowGate::Q5 => {
            matches!(phase, WorkflowPhase::Q4Q5 | WorkflowPhase::Acceptance)
        }
        WorkflowGate::Delivery => matches!(phase, WorkflowPhase::Acceptance),
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum DecisionActor {
    Consultant,
    BusinessSpecialist,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum DecisionOutcome {
    Accepted,
    Rejected,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct GateEvidenceRef {
    gate: WorkflowGate,
    artifact_name: String,
    artifact_revision: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct GateDecision {
    id: String,
    gate: WorkflowGate,
    actor: DecisionActor,
    outcome: DecisionOutcome,
    decided_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    artifact_revision: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct GeneratedModelRef {
    repository_id: String,
    model_id: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SourceSnapshot {
    source_id: String,
    sha256: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct G2Setup {
    repository_confirmed: bool,
    empty_repository_confirmed: bool,
    language_ids: Vec<String>,
    document_root_key: String,
    document_root_value: String,
    smoke_symbol_id: Option<String>,
    smoke_link_verified: bool,
    all_languages_verified: bool,
    fixture_removed: bool,
    write_scope_locked: bool,
    write_scope_repository_id: Option<String>,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct G2EvidenceArtifact {
    version: u8,
    project_id: String,
    run_id: String,
    target_repository_id: String,
    setup: G2Setup,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct HandoffArtifact {
    version: u8,
    project_id: String,
    run_id: String,
    target_repository_id: String,
    g1_design_revision: String,
    handoff_contract: String,
    /// Version 3: one row per shared business object, naming G1 register processes.
    #[serde(default)]
    contract_rows: Vec<HandoffRow>,
    reviewed: bool,
    setup: G2Setup,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct HandoffRow {
    business_object: String,
    producer_process: String,
    consumer_process: String,
}

impl HandoffArtifact {
    /// Version 3 rows must name distinct register processes and be unique.
    fn rows_match_register(&self, register: &[G1Process]) -> bool {
        let titles = register
            .iter()
            .map(|process| process.title.as_str())
            .collect::<BTreeSet<_>>();
        let valid_name = |name: &str| {
            !name.trim().is_empty()
                && name.trim() == name
                && name.len() <= 160
                && !name.chars().any(char::is_control)
        };
        // A run without handovers saves version 2 and no rows; that is a complete contract too.
        ((self.version == 3 && !self.contract_rows.is_empty())
            || (self.version == 2 && self.contract_rows.is_empty()))
            && self.contract_rows.len() <= 256
            && self.contract_rows.iter().all(|row| {
                valid_name(&row.business_object)
                    && titles.contains(row.producer_process.as_str())
                    && titles.contains(row.consumer_process.as_str())
                    && row.producer_process != row.consumer_process
            })
            && self
                .contract_rows
                .iter()
                .map(|row| {
                    (
                        row.business_object.to_lowercase(),
                        &row.producer_process,
                        &row.consumer_process,
                    )
                })
                .collect::<BTreeSet<_>>()
                .len()
                == self.contract_rows.len()
    }
}

impl HandoffArtifact {
    fn valid_for(
        &self,
        project_id: Uuid,
        run: &RunRecord,
        evidence: &[GateEvidenceRef],
        target: Option<&str>,
        setup: Option<&G2Setup>,
    ) -> bool {
        let g1_revision = evidence
            .iter()
            .rev()
            .find(|item| item.gate == WorkflowGate::G1 && item.artifact_name == "G1-DESIGN.md")
            .map(|item| item.artifact_revision.as_str());
        let setup_matches = setup.is_some_and(|setup| {
            setup.language_ids == self.setup.language_ids
                && setup.document_root_key == self.setup.document_root_key
                && setup.document_root_value == self.setup.document_root_value
        });
        ((self.version == 2 && self.contract_rows.is_empty())
            || (self.version == 3 && !self.contract_rows.is_empty()))
            && self.project_id == project_id.to_string()
            && artifact_run_matches(run, &self.run_id)
            && self.target_repository_id == target.unwrap_or_default()
            && g1_revision == Some(self.g1_design_revision.as_str())
            && self.reviewed
            && self.handoff_contract.trim().len() >= 20
            && self.handoff_contract.len() <= 16_384
            && !self
                .handoff_contract
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
            && self.setup.valid()
            && self.setup.repository_confirmed
            && self.setup.empty_repository_confirmed
            && self.setup.write_scope_repository_id.as_deref()
                == Some(self.target_repository_id.as_str())
            && setup_matches
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct G1Scope {
    version: u8,
    project_id: String,
    run_id: String,
    pilot_area: String,
    pilot_process: String,
    planned_areas: Vec<String>,
    #[serde(default)]
    process_register: Vec<G1Process>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct G1Process {
    title: String,
    source_id: String,
}

impl G1Scope {
    fn valid_for(&self, project_id: Uuid, run: &RunRecord) -> bool {
        let valid_name = |name: &str| {
            !name.trim().is_empty()
                && name.trim() == name
                && name.len() <= 160
                && !name.chars().any(char::is_control)
        };
        let valid_register = match self.version {
            1 => self.process_register.is_empty(),
            2 => {
                !self.process_register.is_empty()
                    && self.process_register.len() <= 256
                    && self.process_register.iter().all(|process| {
                        valid_name(&process.title)
                            && std::iter::once(&run.plan)
                                .chain(run.source_baseline.iter())
                                .any(|source| source.source_id == process.source_id)
                    })
                    && self
                        .process_register
                        .iter()
                        .map(|process| process.title.to_lowercase())
                        .collect::<BTreeSet<_>>()
                        .len()
                        == self.process_register.len()
                    && self
                        .process_register
                        .iter()
                        .any(|process| process.title == self.pilot_process)
            }
            _ => false,
        };
        valid_register
            && self.project_id == project_id.to_string()
            && artifact_run_matches(run, &self.run_id)
            && valid_name(&self.pilot_area)
            && valid_name(&self.pilot_process)
            && !self.planned_areas.is_empty()
            && self.planned_areas.len() <= 32
            && self.planned_areas.iter().all(|area| valid_name(area))
            && self.planned_areas.iter().collect::<BTreeSet<_>>().len() == self.planned_areas.len()
            && self.planned_areas.contains(&self.pilot_area)
    }
}

fn g1_scope_from_design(text: &str) -> Option<G1Scope> {
    let rest = text.strip_prefix("<!-- IMS-G1-SCOPE\n")?;
    let (scope, narrative) = rest.split_once("\n-->\n")?;
    if narrative.trim().len() < 40 {
        return None;
    }
    serde_json::from_str(scope).ok()
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct PilotEvidence {
    pilot_area: String,
    detail_model_ids: Vec<String>,
    overview_model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    model_reviews: Vec<PilotModelReview>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    model_breakdowns: Vec<PilotModelReview>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    checks: Vec<ToolCheckEvidence>,
    models_reviewed: bool,
    findings_resolved: bool,
    breakdowns_linked: bool,
    translations_verified: bool,
    documents_verified: bool,
    handoffs_verified: bool,
    client_reviewed: bool,
    source_fidelity_reviewed: bool,
    review_notes: String,
}

fn same_pilot_review_basis(left: &PilotEvidence, right: &PilotEvidence) -> bool {
    let mut left = left.clone();
    let mut right = right.clone();
    for evidence in [&mut left, &mut right] {
        evidence.client_reviewed = false;
        evidence.source_fidelity_reviewed = false;
        evidence.review_notes.clear();
    }
    left == right
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct PilotEvidenceArtifact {
    version: u8,
    project_id: String,
    run_id: String,
    target_repository_id: String,
    evidence: PilotEvidence,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct PilotModelReview {
    model_id: String,
    check: ToolCheckEvidence,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ToolCheckEvidence {
    tool: String,
    passed: bool,
    result: String,
    exception: Option<String>,
    #[serde(default)]
    event_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    language_id: Option<String>,
}

impl ToolCheckEvidence {
    fn valid(&self, allowed_tools: &[&str]) -> bool {
        allowed_tools.contains(&self.tool.as_str())
            && if self.tool == "list_untranslated_symbols" {
                self.language_id
                    .as_deref()
                    .is_some_and(|id| canonical_uuid(id).is_some())
            } else {
                self.language_id.is_none()
            }
            && self
                .event_id
                .as_deref()
                .is_none_or(|id| canonical_uuid(id).is_some())
            && !self.result.trim().is_empty()
            && self.result.len() <= 8192
            && !self
                .result
                .chars()
                .any(|character| character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
            && self.exception.as_ref().is_none_or(|exception| {
                exception.len() <= 4096
                    && !exception.chars().any(|character| {
                        character.is_control() && !matches!(character, '\n' | '\r' | '\t')
                    })
                    && (!self.passed || exception.trim().is_empty())
                    && (self.passed || !exception.trim().is_empty())
            })
            && (self.passed
                || self
                    .exception
                    .as_ref()
                    .is_some_and(|text| !text.trim().is_empty()))
    }
}

fn check_set_valid(checks: &[ToolCheckEvidence], required: &[&str]) -> bool {
    checks.len() >= required.len()
        && checks.len() <= required.len() + 15
        && checks.iter().all(|check| check.valid(required))
        && checks
            .iter()
            .map(|check| (check.tool.as_str(), check.language_id.as_deref()))
            .collect::<BTreeSet<_>>()
            .len()
            == checks.len()
        && required
            .iter()
            .all(|tool| checks.iter().any(|check| check.tool == *tool))
}

/// The languages whose translation is checked: each secondary language against the
/// primary (the first G2 language), or the only language of a one-language repository.
fn translation_languages(languages: &[String]) -> &[String] {
    if languages.len() > 1 {
        &languages[1..]
    } else {
        languages
    }
}

/// The `compareLanguageId` a translation check must use.
fn translation_compare_language(languages: &[String]) -> Option<&str> {
    (languages.len() > 1).then(|| languages[0].as_str())
}

fn translation_languages_complete(checks: &[ToolCheckEvidence], languages: &[String]) -> bool {
    let languages = translation_languages(languages);
    let observed = checks
        .iter()
        .filter(|check| check.tool == "list_untranslated_symbols")
        .filter_map(|check| check.language_id.as_deref())
        .collect::<BTreeSet<_>>();
    !languages.is_empty()
        && observed
            == languages
                .iter()
                .map(String::as_str)
                .collect::<BTreeSet<_>>()
}

fn navigation_model_ids<'a>(
    expansion: &'a ExpansionEvidenceArtifact,
    pilot: Option<&'a PilotEvidence>,
) -> Vec<&'a str> {
    let mut ids = expansion
        .areas
        .iter()
        .flat_map(|area| {
            area.detail_model_ids
                .iter()
                .map(String::as_str)
                .chain(area.overview_model_id.as_deref())
        })
        .collect::<Vec<_>>();
    if let Some(pilot) = pilot {
        ids.extend(pilot.detail_model_ids.iter().map(String::as_str));
        ids.extend(pilot.overview_model_id.as_deref());
    }
    ids
}

fn navigation_area_edges<'a>(
    expansion: &'a ExpansionEvidenceArtifact,
    pilot: Option<&'a PilotEvidence>,
) -> Vec<(&'a str, &'a str)> {
    let mut edges = expansion
        .areas
        .iter()
        .flat_map(|area| {
            area.overview_model_id.iter().flat_map(|overview| {
                area.detail_model_ids
                    .iter()
                    .map(move |detail| (overview.as_str(), detail.as_str()))
            })
        })
        .collect::<Vec<_>>();
    if let Some(pilot) = pilot
        && let Some(overview) = pilot.overview_model_id.as_deref()
    {
        edges.extend(
            pilot
                .detail_model_ids
                .iter()
                .map(|detail| (overview, detail.as_str())),
        );
    }
    edges
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
enum AreaDisposition {
    Completed,
    OutOfScope,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ExpansionAreaEvidence {
    name: String,
    disposition: AreaDisposition,
    detail_model_ids: Vec<String>,
    overview_model_id: Option<String>,
    #[serde(default)]
    model_reviews: Vec<PilotModelReview>,
    #[serde(default)]
    model_breakdowns: Vec<PilotModelReview>,
    checks: Vec<ToolCheckEvidence>,
    reason: String,
}

impl ExpansionAreaEvidence {
    fn valid(&self) -> bool {
        !self.name.trim().is_empty()
            && self.name.len() <= 160
            && !self.name.chars().any(char::is_control)
            && self.detail_model_ids.len() <= 32
            && self
                .detail_model_ids
                .iter()
                .all(|id| canonical_uuid(id).is_some())
            && self.detail_model_ids.iter().collect::<BTreeSet<_>>().len()
                == self.detail_model_ids.len()
            && self.overview_model_id.as_deref().is_none_or(|id| {
                canonical_uuid(id).is_some()
                    && !self.detail_model_ids.iter().any(|detail| detail == id)
            })
            && match self.disposition {
                AreaDisposition::Completed => {
                    !self.detail_model_ids.is_empty()
                        && ((self.detail_model_ids.len() == 1 && self.overview_model_id.is_none())
                            || (self.detail_model_ids.len() > 1
                                && self.overview_model_id.is_some()))
                        && self.reason.trim().is_empty()
                        && self.model_reviews.len()
                            == self.detail_model_ids.len()
                                + usize::from(self.overview_model_id.is_some())
                        && self.model_reviews.iter().all(|review| {
                            (self.detail_model_ids.contains(&review.model_id)
                                || self.overview_model_id.as_ref() == Some(&review.model_id))
                                && review.check.valid(&["review_process_model"])
                                && review.check.event_id.is_some()
                        })
                        && self
                            .model_reviews
                            .iter()
                            .map(|review| &review.model_id)
                            .collect::<BTreeSet<_>>()
                            .len()
                            == self.model_reviews.len()
                        && self.model_breakdowns.len() == self.detail_model_ids.len()
                        && self.model_breakdowns.iter().all(|item| {
                            self.detail_model_ids.contains(&item.model_id)
                                && item.check.tool == "get_breakdowns"
                                && item.check.valid(&["get_breakdowns"])
                                && item.check.event_id.is_some()
                        })
                        && self
                            .model_breakdowns
                            .iter()
                            .map(|item| &item.model_id)
                            .collect::<BTreeSet<_>>()
                            .len()
                            == self.model_breakdowns.len()
                        && check_set_valid(
                            &self.checks,
                            &[
                                "verify_handoffs",
                                "verify_document_links",
                                "list_untranslated_symbols",
                            ],
                        )
                }
                AreaDisposition::OutOfScope => {
                    !self.reason.trim().is_empty()
                        && self.reason.len() <= 4096
                        && self.detail_model_ids.is_empty()
                        && self.overview_model_id.is_none()
                        && self.model_reviews.is_empty()
                        && self.checks.is_empty()
                        && self.model_breakdowns.is_empty()
                }
            }
    }
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ExpansionEvidenceArtifact {
    version: u8,
    project_id: String,
    run_id: String,
    target_repository_id: String,
    planned_areas: Vec<String>,
    areas: Vec<ExpansionAreaEvidence>,
}

impl ExpansionEvidenceArtifact {
    fn valid(&self) -> bool {
        !self.planned_areas.is_empty()
            && self.planned_areas.len() <= 32
            && self.planned_areas.iter().all(|area| {
                !area.trim().is_empty() && area.len() <= 160 && !area.chars().any(char::is_control)
            })
            && self.planned_areas.iter().collect::<BTreeSet<_>>().len() == self.planned_areas.len()
            && self.areas.len() <= self.planned_areas.len()
            && self.areas.iter().all(ExpansionAreaEvidence::valid)
            && self
                .areas
                .iter()
                .map(|area| area.name.as_str())
                .collect::<BTreeSet<_>>()
                .len()
                == self.areas.len()
            && self
                .areas
                .iter()
                .all(|area| self.planned_areas.iter().any(|name| name == &area.name))
    }

    fn complete(&self) -> bool {
        self.valid() && self.areas.len() == self.planned_areas.len()
    }
}

fn expansion_models_verified(
    data: &std::path::Path,
    project_id: Uuid,
    run: &RunRecord,
    artifact: &ExpansionEvidenceArtifact,
) -> Result<bool, String> {
    let source_run_id = canonical_uuid(&artifact.run_id).ok_or("invalid expansion run ID")?;
    let created = recorded_created_models(
        data,
        project_id,
        source_run_id,
        &artifact.target_repository_id,
    )?;
    Ok(artifact.areas.iter().all(|area| {
        area.detail_model_ids
            .iter()
            .chain(area.overview_model_id.iter())
            .all(|id| {
                created.iter().any(|item| {
                    item.phase == WorkflowPhase::Expansion
                        && item.verified
                        && &item.model_id == id
                        && item.area.as_deref() == Some(area.name.as_str())
                }) || run.pilot_evidence.as_ref().is_some_and(|pilot| {
                    pilot.detail_model_ids.contains(id)
                        || pilot.overview_model_id.as_ref() == Some(id)
                })
            })
    }))
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct L0EvidenceArtifact {
    version: u8,
    project_id: String,
    run_id: String,
    target_repository_id: String,
    model_id: String,
    /// Version 1 only. Breakdowns live on the detail models, so `get_breakdowns(L0)`
    /// proves nothing about L0; version 2 reviews L0 instead.
    #[serde(default)]
    breakdowns: Option<ToolCheckEvidence>,
    #[serde(default)]
    review: Option<ToolCheckEvidence>,
    navigation: ToolCheckEvidence,
}

impl L0EvidenceArtifact {
    fn valid(&self) -> bool {
        let shape = match self.version {
            1 => {
                self.review.is_none()
                    && self.breakdowns.as_ref().is_some_and(|check| {
                        check.tool == "get_breakdowns" && check.valid(&["get_breakdowns"])
                    })
            }
            2 => {
                self.breakdowns.is_none()
                    && self.review.as_ref().is_some_and(|check| {
                        check.tool == "review_process_model"
                            && check.valid(&["review_process_model"])
                            && check.event_id.is_some()
                    })
            }
            _ => false,
        };
        shape
            && canonical_uuid(&self.model_id).is_some()
            && self.navigation.tool == "get_navigation_tree"
            && self.navigation.valid(&["get_navigation_tree"])
    }
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Q4EvidenceArtifact {
    version: u8,
    project_id: String,
    run_id: String,
    target_repository_id: String,
    checks: Vec<ToolCheckEvidence>,
}

impl Q4EvidenceArtifact {
    fn valid(&self) -> bool {
        let required = [
            "get_navigation_tree",
            "verify_process_coverage",
            "verify_handoffs",
            "verify_document_links",
            "list_orphan_symbols",
            "list_untranslated_symbols",
        ];
        check_set_valid(&self.checks, &required)
    }
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Q5EvidenceArtifact {
    version: u8,
    project_id: String,
    run_id: String,
    target_repository_id: String,
    mapped_source_ids: Vec<String>,
    source_map: String,
    #[serde(default)]
    source_links: Vec<Q5SourceLink>,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Q5SourceLink {
    source_id: String,
    model_ids: Vec<String>,
    note: String,
    exception: bool,
}

impl Q5EvidenceArtifact {
    fn valid_for(&self, run: &RunRecord, model_ids: &[&str]) -> bool {
        let expected = std::iter::once(&run.plan)
            .chain(run.source_baseline.iter())
            .map(|source| source.source_id.as_str())
            .collect::<BTreeSet<_>>();
        let mapped = self
            .mapped_source_ids
            .iter()
            .map(String::as_str)
            .collect::<BTreeSet<_>>();
        !self.source_map.trim().is_empty()
            && self.source_map.len() <= 512 * 1024
            && !self.source_map.contains("{{")
            && !self.source_map.contains("}}")
            && !self.source_map.contains("[TODO]")
            && self.mapped_source_ids.len() == expected.len()
            && self
                .mapped_source_ids
                .iter()
                .all(|id| canonical_uuid(id).is_some())
            && mapped == expected
            && expected
                .iter()
                .all(|source_id| self.source_map.contains(source_id))
            && self.source_links.len() == expected.len()
            && self
                .source_links
                .iter()
                .map(|link| link.source_id.as_str())
                .collect::<BTreeSet<_>>()
                == expected
            && self.source_links.iter().all(|link| {
                !link.note.trim().is_empty()
                    && link.note.len() <= 4096
                    && !link.note.contains("{{")
                    && !link.note.contains("}}")
                    && !link.note.contains("[TODO]")
                    && !link
                        .note
                        .chars()
                        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
                    && link.model_ids.len() <= 32
                    && link.model_ids.iter().collect::<BTreeSet<_>>().len() == link.model_ids.len()
                    && link
                        .model_ids
                        .iter()
                        .all(|id| model_ids.contains(&id.as_str()))
                    && if link.exception {
                        link.model_ids.is_empty()
                    } else {
                        !link.model_ids.is_empty()
                    }
            })
    }
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct DeliveryEvidenceArtifact {
    version: u8,
    project_id: String,
    run_id: String,
    target_repository_id: String,
    summary: String,
    human_tasks: String,
    review_notes: String,
    #[serde(default)]
    evidence: Vec<GateEvidenceRef>,
}

impl DeliveryEvidenceArtifact {
    fn valid(&self, references: &[GateEvidenceRef]) -> bool {
        let gates = [
            WorkflowGate::G3,
            WorkflowGate::Expansion,
            WorkflowGate::L0,
            WorkflowGate::Consolidation,
            WorkflowGate::Q4,
            WorkflowGate::Q5,
        ];
        !self.summary.trim().is_empty()
            && self.summary.len() <= 16_384
            && !self.human_tasks.trim().is_empty()
            && self.human_tasks.len() <= 16_384
            && self.review_notes.len() <= 16_384
            && self.evidence.len() == gates.len()
            && gates.iter().all(|gate| {
                let expected = references
                    .iter()
                    .rev()
                    .find(|reference| reference.gate == *gate);
                expected.is_some_and(|expected| {
                    self.evidence
                        .iter()
                        .filter(|item| *item == expected)
                        .count()
                        == 1
                })
            })
    }
}

impl PilotEvidence {
    fn valid(&self) -> bool {
        !self.pilot_area.trim().is_empty()
            && self.pilot_area.len() <= 160
            && !self.pilot_area.chars().any(char::is_control)
            && self.detail_model_ids.len() <= 32
            && self
                .detail_model_ids
                .iter()
                .all(|id| canonical_uuid(id).is_some())
            && self.detail_model_ids.iter().collect::<BTreeSet<_>>().len()
                == self.detail_model_ids.len()
            && self.overview_model_id.as_deref().is_none_or(|id| {
                canonical_uuid(id).is_some() && !self.detail_model_ids.contains(&id.to_string())
            })
            && self.model_reviews.len() <= 33
            && self.model_reviews.iter().all(|review| {
                (self.detail_model_ids.contains(&review.model_id)
                    || self.overview_model_id.as_ref() == Some(&review.model_id))
                    && review.check.valid(&["review_process_model"])
            })
            && self
                .model_reviews
                .iter()
                .map(|review| &review.model_id)
                .collect::<BTreeSet<_>>()
                .len()
                == self.model_reviews.len()
            && self.model_breakdowns.len() <= 32
            && self.model_breakdowns.iter().all(|item| {
                self.detail_model_ids.contains(&item.model_id)
                    && item.check.valid(&["get_breakdowns"])
            })
            && self
                .model_breakdowns
                .iter()
                .map(|item| &item.model_id)
                .collect::<BTreeSet<_>>()
                .len()
                == self.model_breakdowns.len()
            && self.checks.len() <= 18
            && self.checks.iter().all(|check| {
                check.valid(&[
                    "verify_handoffs",
                    "verify_document_links",
                    "list_untranslated_symbols",
                ])
            })
            && self.review_notes.len() <= 16_384
    }

    fn ready_for_review(&self) -> bool {
        self.valid()
            && !self.detail_model_ids.is_empty()
            && ((self.detail_model_ids.len() == 1 && self.overview_model_id.is_none())
                || (self.detail_model_ids.len() > 1 && self.overview_model_id.is_some()))
            && self.model_reviews.len()
                == self.detail_model_ids.len() + usize::from(self.overview_model_id.is_some())
            && self
                .model_reviews
                .iter()
                .all(|review| review.check.event_id.is_some())
            && self.model_breakdowns.len() == self.detail_model_ids.len()
            && self
                .model_breakdowns
                .iter()
                .all(|item| item.check.event_id.is_some())
            && check_set_valid(
                &self.checks,
                &[
                    "verify_handoffs",
                    "verify_document_links",
                    "list_untranslated_symbols",
                ],
            )
            && self.checks.iter().all(|check| check.event_id.is_some())
            && self.models_reviewed
            && self.findings_resolved
            && self.breakdowns_linked
            && self.translations_verified
            && self.documents_verified
            && self.handoffs_verified
    }

    fn complete(&self) -> bool {
        self.ready_for_review() && self.client_reviewed && self.source_fidelity_reviewed
    }
}

impl G2Setup {
    fn valid(&self) -> bool {
        !self.language_ids.is_empty()
            && self.language_ids.len() <= 16
            && self
                .language_ids
                .iter()
                .all(|id| canonical_uuid(id).is_some())
            && self.language_ids.iter().collect::<BTreeSet<_>>().len() == self.language_ids.len()
            && !self.document_root_key.is_empty()
            && self.document_root_key.len() <= 64
            && self
                .document_root_key
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
            && self
                .document_root_key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
            && !self.document_root_value.is_empty()
            && self.document_root_value.len() <= 2048
            && (self.document_root_value.starts_with("https://")
                || self.document_root_value.starts_with("file:///"))
            && self
                .smoke_symbol_id
                .as_deref()
                .is_none_or(|id| canonical_uuid(id).is_some())
            && self
                .write_scope_repository_id
                .as_deref()
                .is_none_or(|id| canonical_uuid(id).is_some())
    }

    fn complete_for(&self, repository_id: &str) -> bool {
        self.valid()
            && self.repository_confirmed
            && self.empty_repository_confirmed
            && self.smoke_symbol_id.is_some()
            && self.smoke_link_verified
            && self.all_languages_verified
            && self.fixture_removed
            && self.write_scope_locked
            && self.write_scope_repository_id.as_deref() == Some(repository_id)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RunRecord {
    version: u8,
    #[serde(default = "initial_revision")]
    revision: u64,
    id: String,
    project_id: String,
    created_at_ms: u64,
    plan: SourceSnapshot,
    source_baseline: Vec<SourceSnapshot>,
    baseline_sha256: String,
    target_repository_id: Option<String>,
    phase: WorkflowPhase,
    status: WorkflowStatus,
    gate_evidence: Vec<GateEvidenceRef>,
    decisions: Vec<GateDecision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    g2_setup: Option<G2Setup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pilot_evidence: Option<PilotEvidence>,
    generated_models: Vec<GeneratedModelRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    forked_from_run_id: Option<String>,
    #[serde(default)]
    inherited_run_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rerun_review: Option<RerunReview>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RerunReview {
    source_changes: String,
    expected_changes: String,
    observed_current_state: String,
}

impl RerunReview {
    fn valid(&self) -> bool {
        !self.source_changes.trim().is_empty()
            && self.source_changes.len() <= 16_384
            && !self
                .source_changes
                .chars()
                .any(|character| character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
            && !self.expected_changes.trim().is_empty()
            && self.expected_changes.len() <= 16_384
            && !self
                .expected_changes
                .chars()
                .any(|character| character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
            && !self.observed_current_state.trim().is_empty()
            && self.observed_current_state.len() <= 16_384
            && !self
                .observed_current_state
                .chars()
                .any(|character| character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
    }
}

fn initial_revision() -> u64 {
    1
}

impl RunRecord {
    fn new(
        project_id: Uuid,
        run_id: Uuid,
        plan: SourceSnapshot,
        mut source_baseline: Vec<SourceSnapshot>,
        target_repository_id: Option<String>,
    ) -> Result<Self, RunError> {
        source_baseline.sort_by(|left, right| left.source_id.cmp(&right.source_id));
        let baseline_sha256 = baseline_digest(&plan, &source_baseline)?;
        let created_at_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| RunError::Storage)?
            .as_millis()
            .try_into()
            .map_err(|_| RunError::Storage)?;
        Ok(Self {
            version: 1,
            revision: 1,
            id: run_id.to_string(),
            project_id: project_id.to_string(),
            created_at_ms,
            plan,
            source_baseline,
            baseline_sha256,
            target_repository_id,
            phase: WorkflowPhase::G0,
            status: WorkflowStatus::InProgress,
            gate_evidence: Vec::new(),
            decisions: Vec::new(),
            g2_setup: None,
            pilot_evidence: None,
            generated_models: Vec::new(),
            forked_from_run_id: None,
            inherited_run_ids: Vec::new(),
            rerun_review: None,
        })
    }

    fn fork(
        &self,
        run_id: Uuid,
        plan: SourceSnapshot,
        source_baseline: Vec<SourceSnapshot>,
        target_repository_id: Option<String>,
        start_phase: WorkflowPhase,
        rerun_review: RerunReview,
    ) -> Result<Self, RunError> {
        if !rerun_review.valid()
            || phase_rank(&self.phase) < phase_rank(&start_phase)
            || matches!(
                self.status,
                WorkflowStatus::Blocked | WorkflowStatus::NeedsCorrection
            )
        {
            return Err(RunError::Conflict);
        }
        let mut run = Self::new(
            Uuid::parse_str(&self.project_id).map_err(|_| RunError::Storage)?,
            run_id,
            plan,
            source_baseline,
            target_repository_id,
        )?;
        run.forked_from_run_id = Some(self.id.clone());
        run.rerun_review = Some(rerun_review);
        if start_phase != WorkflowPhase::G0 {
            if run.plan != self.plan
                || run.source_baseline != self.source_baseline
                || run.target_repository_id != self.target_repository_id
            {
                return Err(RunError::Conflict);
            }
            let required_gates = gates_before_phase(&start_phase);
            for gate in &required_gates {
                let accepted =
                    latest_decision(&self.decisions, gate.clone()).is_some_and(|decision| {
                        decision.outcome == DecisionOutcome::Accepted
                            && match gate {
                                WorkflowGate::G1 | WorkflowGate::G3 => {
                                    decision.actor == DecisionActor::BusinessSpecialist
                                }
                                WorkflowGate::G0
                                | WorkflowGate::Handoff
                                | WorkflowGate::G2
                                | WorkflowGate::Expansion
                                | WorkflowGate::L0
                                | WorkflowGate::Consolidation
                                | WorkflowGate::Q4
                                | WorkflowGate::Q5 => decision.actor == DecisionActor::Consultant,
                                WorkflowGate::Delivery => {
                                    decision.actor == DecisionActor::BusinessSpecialist
                                }
                            }
                    });
                if !accepted
                    || (*gate == WorkflowGate::G1
                        && !g1_decision_matches_evidence(&self.decisions, &self.gate_evidence))
                    || !self
                        .gate_evidence
                        .iter()
                        .any(|evidence| &evidence.gate == gate)
                {
                    return Err(RunError::Conflict);
                }
            }
            run.inherited_run_ids = self.inherited_run_ids.clone();
            run.inherited_run_ids.push(self.id.clone());
            run.phase = start_phase.clone();
            run.gate_evidence = self
                .gate_evidence
                .iter()
                .filter(|evidence| {
                    required_gates.contains(&evidence.gate)
                        || (evidence.gate == WorkflowGate::Handoff
                            && phase_rank(&start_phase) >= phase_rank(&WorkflowPhase::G2))
                })
                .cloned()
                .collect();
            run.decisions = self
                .decisions
                .iter()
                .filter(|decision| required_gates.contains(&decision.gate))
                .cloned()
                .collect();
            if phase_rank(&start_phase) >= phase_rank(&WorkflowPhase::G2) {
                run.g2_setup = self.g2_setup.clone();
            }
            if phase_rank(&start_phase) >= phase_rank(&WorkflowPhase::Pilot) {
                run.pilot_evidence = self.pilot_evidence.clone();
                run.generated_models = self.generated_models.clone();
            }
        }
        Ok(run)
    }

    fn valid(&self, project_id: Uuid, run_id: Uuid) -> bool {
        let mut ids = BTreeSet::new();
        let references_valid = self
            .source_baseline
            .iter()
            .all(|source| valid_source_snapshot(source) && ids.insert(source.source_id.clone()));
        self.version == 1
            && self.revision > 0
            && self.id == run_id.to_string()
            && self.project_id == project_id.to_string()
            && self.created_at_ms > 0
            && valid_source_snapshot(&self.plan)
            && ids.insert(self.plan.source_id.clone())
            && references_valid
            && self.source_baseline.len() <= MAX_SOURCE_REFS
            && self
                .source_baseline
                .windows(2)
                .all(|pair| pair[0].source_id < pair[1].source_id)
            && self
                .target_repository_id
                .as_deref()
                .is_none_or(|value| canonical_uuid(value).is_some())
            && self.gate_evidence.len() <= 64
            && self.gate_evidence.iter().collect::<BTreeSet<_>>().len() == self.gate_evidence.len()
            && self.gate_evidence.iter().all(|evidence| {
                valid_artifact_name(&evidence.artifact_name)
                    && canonical_uuid(&evidence.artifact_revision).is_some()
            })
            && self.decisions.len() <= 64
            && self
                .decisions
                .iter()
                .map(|decision| &decision.id)
                .collect::<BTreeSet<_>>()
                .len()
                == self.decisions.len()
            && self.decisions.iter().all(|decision| {
                canonical_uuid(&decision.id).is_some()
                    && decision.decided_at_ms > 0
                    && decision
                        .artifact_revision
                        .as_deref()
                        .is_none_or(|revision| {
                            (decision.gate == WorkflowGate::G1
                                || (decision.gate == WorkflowGate::G3
                                    && decision.actor == DecisionActor::Consultant))
                                && canonical_uuid(revision).is_some()
                        })
            })
            && self
                .gate_evidence
                .iter()
                .all(|evidence| gate_allowed_in_phase(&evidence.gate, &self.phase))
            && self
                .decisions
                .iter()
                .all(|decision| gate_allowed_in_phase(&decision.gate, &self.phase))
            && (self.g2_setup.is_none()
                || matches!(
                    self.phase,
                    WorkflowPhase::Handoff
                        | WorkflowPhase::G2
                        | WorkflowPhase::Pilot
                        | WorkflowPhase::Expansion
                        | WorkflowPhase::L0
                        | WorkflowPhase::Consolidation
                        | WorkflowPhase::Q4Q5
                        | WorkflowPhase::Acceptance
                ))
            && self.g2_setup.as_ref().is_none_or(G2Setup::valid)
            && (self.pilot_evidence.is_none()
                || matches!(
                    self.phase,
                    WorkflowPhase::Pilot
                        | WorkflowPhase::Expansion
                        | WorkflowPhase::L0
                        | WorkflowPhase::Consolidation
                        | WorkflowPhase::Q4Q5
                        | WorkflowPhase::Acceptance
                ))
            && self
                .pilot_evidence
                .as_ref()
                .is_none_or(PilotEvidence::valid)
            && self.generated_models.len() <= 128
            && self
                .generated_models
                .iter()
                .map(|model| (&model.repository_id, &model.model_id))
                .collect::<BTreeSet<_>>()
                .len()
                == self.generated_models.len()
            && self.generated_models.iter().all(|model| {
                canonical_uuid(&model.repository_id).is_some()
                    && canonical_uuid(&model.model_id).is_some()
                    && self
                        .target_repository_id
                        .as_deref()
                        .is_none_or(|repository| repository == model.repository_id)
            })
            && self
                .forked_from_run_id
                .as_deref()
                .is_none_or(|id| canonical_uuid(id).is_some() && id != self.id)
            && self.inherited_run_ids.len() <= 100
            && self.inherited_run_ids.iter().collect::<BTreeSet<_>>().len()
                == self.inherited_run_ids.len()
            && self.inherited_run_ids.iter().all(|id| {
                canonical_uuid(id).is_some()
                    && id != &self.id
                    && self.forked_from_run_id.as_ref().is_some_and(|origin| {
                        id == origin || self.inherited_run_ids.contains(origin)
                    })
            })
            && self.rerun_review.as_ref().is_none_or(RerunReview::valid)
            && (self.forked_from_run_id.is_some() == self.rerun_review.is_some())
            && baseline_digest(&self.plan, &self.source_baseline)
                .is_ok_and(|digest| digest == self.baseline_sha256)
            && (self.status != WorkflowStatus::Complete || self.phase == WorkflowPhase::Acceptance)
    }

    fn same_request(&self, other: &Self) -> bool {
        self.id == other.id
            && self.project_id == other.project_id
            && self.plan == other.plan
            && self.source_baseline == other.source_baseline
            && self.baseline_sha256 == other.baseline_sha256
            && self.target_repository_id == other.target_repository_id
            && self.phase == other.phase
            && self.forked_from_run_id == other.forked_from_run_id
            && self.inherited_run_ids == other.inherited_run_ids
            && self.rerun_review == other.rerun_review
    }

    fn summary(&self) -> RunSummary {
        RunSummary {
            id: self.id.clone(),
            project_id: self.project_id.clone(),
            revision: self.revision,
            created_at_ms: self.created_at_ms,
            plan_source_id: self.plan.source_id.clone(),
            source_count: self.source_baseline.len(),
            baseline_sha256: self.baseline_sha256.clone(),
            target_repository_id: self.target_repository_id.clone(),
            phase: self.phase.clone(),
            status: self.status.clone(),
        }
    }
}

fn valid_source_snapshot(source: &SourceSnapshot) -> bool {
    canonical_uuid(&source.source_id).is_some()
        && source.sha256.len() == 64
        && source.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
        && source.sha256.bytes().all(|byte| !byte.is_ascii_uppercase())
}

fn baseline_digest(
    plan: &SourceSnapshot,
    source_baseline: &[SourceSnapshot],
) -> Result<String, RunError> {
    let bytes = serde_json::to_vec(&(plan, source_baseline)).map_err(|_| RunError::Storage)?;
    let mut digest = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        use std::fmt::Write as _;
        write!(&mut digest, "{byte:02x}").map_err(|_| RunError::Storage)?;
    }
    Ok(digest)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct CreateRun {
    run_id: String,
    plan_source_id: String,
    #[serde(default)]
    source_ids: Vec<String>,
    target_repository_id: Option<String>,
    #[serde(default)]
    source_run_id: Option<String>,
    #[serde(default)]
    start_phase: Option<WorkflowPhase>,
    #[serde(default)]
    rerun_review: Option<RerunReview>,
}

impl CreateRun {
    fn valid(&self) -> bool {
        canonical_uuid(&self.run_id).is_some()
            && canonical_uuid(&self.plan_source_id).is_some()
            && self.source_ids.len() <= MAX_SOURCE_REFS
            && self
                .source_ids
                .iter()
                .all(|source_id| canonical_uuid(source_id).is_some())
            && self.source_ids.iter().collect::<BTreeSet<_>>().len() == self.source_ids.len()
            && !self.source_ids.contains(&self.plan_source_id)
            && self
                .target_repository_id
                .as_deref()
                .is_none_or(|id| canonical_uuid(id).is_some())
            && self
                .source_run_id
                .as_deref()
                .is_none_or(|id| canonical_uuid(id).is_some())
            && match (
                self.source_run_id.as_deref(),
                self.start_phase.as_ref(),
                self.rerun_review.as_ref(),
            ) {
                (None, None, None) => true,
                (Some(_), Some(_), Some(review)) => review.valid(),
                _ => false,
            }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RunPageQuery {
    after: Option<String>,
    limit: Option<usize>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RunSummary {
    id: String,
    project_id: String,
    revision: u64,
    created_at_ms: u64,
    plan_source_id: String,
    source_count: usize,
    baseline_sha256: String,
    target_repository_id: Option<String>,
    phase: WorkflowPhase,
    status: WorkflowStatus,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct CheckpointUpdate {
    expected_revision: u64,
    phase: WorkflowPhase,
    status: WorkflowStatus,
    target_repository_id: Option<String>,
    gate_evidence: Vec<GateEvidenceRef>,
    decisions: Vec<GateDecision>,
    #[serde(default)]
    g2_setup: Option<G2Setup>,
    #[serde(default)]
    pilot_evidence: Option<PilotEvidence>,
    #[serde(default)]
    generated_models: Vec<GeneratedModelRef>,
}

impl CheckpointUpdate {
    fn valid(&self) -> bool {
        self.expected_revision > 0
            && self
                .target_repository_id
                .as_deref()
                .is_none_or(|id| canonical_uuid(id).is_some())
            && self.gate_evidence.len() <= 64
            && self.gate_evidence.iter().all(|evidence| {
                valid_artifact_name(&evidence.artifact_name)
                    && canonical_uuid(&evidence.artifact_revision).is_some()
                    && gate_allowed_in_phase(&evidence.gate, &self.phase)
            })
            && self.gate_evidence.iter().collect::<BTreeSet<_>>().len() == self.gate_evidence.len()
            && self.decisions.len() <= 64
            && self.decisions.iter().all(|decision| {
                canonical_uuid(&decision.id).is_some()
                    && decision.decided_at_ms > 0
                    && decision
                        .artifact_revision
                        .as_deref()
                        .is_none_or(|revision| {
                            (decision.gate == WorkflowGate::G1
                                || (decision.gate == WorkflowGate::G3
                                    && decision.actor == DecisionActor::Consultant))
                                && canonical_uuid(revision).is_some()
                        })
                    && gate_allowed_in_phase(&decision.gate, &self.phase)
            })
            && self
                .decisions
                .iter()
                .map(|decision| &decision.id)
                .collect::<BTreeSet<_>>()
                .len()
                == self.decisions.len()
            && (self.g2_setup.is_none()
                || matches!(
                    self.phase,
                    WorkflowPhase::Handoff
                        | WorkflowPhase::G2
                        | WorkflowPhase::Pilot
                        | WorkflowPhase::Expansion
                        | WorkflowPhase::L0
                        | WorkflowPhase::Consolidation
                        | WorkflowPhase::Q4Q5
                        | WorkflowPhase::Acceptance
                ))
            && (self.pilot_evidence.is_none()
                || matches!(
                    self.phase,
                    WorkflowPhase::Pilot
                        | WorkflowPhase::Expansion
                        | WorkflowPhase::L0
                        | WorkflowPhase::Consolidation
                        | WorkflowPhase::Q4Q5
                        | WorkflowPhase::Acceptance
                ))
            && self.g2_setup.as_ref().is_none_or(G2Setup::valid)
            && self
                .pilot_evidence
                .as_ref()
                .is_none_or(PilotEvidence::valid)
            && self.generated_models.len() <= 128
            && self
                .generated_models
                .iter()
                .map(|model| (&model.repository_id, &model.model_id))
                .collect::<BTreeSet<_>>()
                .len()
                == self.generated_models.len()
            && self.generated_models.iter().all(|model| {
                canonical_uuid(&model.repository_id).is_some()
                    && canonical_uuid(&model.model_id).is_some()
                    && self
                        .target_repository_id
                        .as_deref()
                        .is_none_or(|repository| repository == model.repository_id)
            })
            && (self.status != WorkflowStatus::Complete || self.phase == WorkflowPhase::Acceptance)
            && matches!(
                self.phase,
                WorkflowPhase::G0
                    | WorkflowPhase::G1
                    | WorkflowPhase::Handoff
                    | WorkflowPhase::G2
                    | WorkflowPhase::Pilot
                    | WorkflowPhase::Expansion
                    | WorkflowPhase::L0
                    | WorkflowPhase::Consolidation
                    | WorkflowPhase::Q4Q5
                    | WorkflowPhase::Acceptance
            )
    }
}

impl RunRecord {
    fn with_checkpoint(&self, update: CheckpointUpdate) -> Result<Self, RunError> {
        if !update.valid()
            || update.expected_revision != self.revision
            || !self
                .gate_evidence
                .iter()
                .all(|evidence| update.gate_evidence.contains(evidence))
            || !update.decisions.starts_with(&self.decisions)
            || !update.generated_models.starts_with(&self.generated_models)
            || (self.target_repository_id.is_some()
                && update.target_repository_id != self.target_repository_id)
        {
            return Err(RunError::Conflict);
        }

        let allowed_phase = update.phase == self.phase
            || matches!(
                (&self.phase, &update.phase),
                (WorkflowPhase::G0, WorkflowPhase::G1)
                    | (WorkflowPhase::G1, WorkflowPhase::Handoff)
                    | (WorkflowPhase::Handoff, WorkflowPhase::G2)
                    | (WorkflowPhase::G2, WorkflowPhase::Pilot)
                    | (WorkflowPhase::Pilot, WorkflowPhase::Expansion)
                    | (WorkflowPhase::Expansion, WorkflowPhase::L0)
                    | (WorkflowPhase::L0, WorkflowPhase::Consolidation)
                    | (WorkflowPhase::Consolidation, WorkflowPhase::Q4Q5)
                    | (WorkflowPhase::Q4Q5, WorkflowPhase::Acceptance)
            );
        if !allowed_phase {
            return Err(RunError::Conflict);
        }
        if phase_rank(&update.phase) >= phase_rank(&WorkflowPhase::Handoff)
            && !g1_decision_matches_evidence(&update.decisions, &update.gate_evidence)
        {
            return Err(RunError::Conflict);
        }

        if self.phase == WorkflowPhase::G0 && update.phase == WorkflowPhase::G1 {
            let has_state = update.gate_evidence.iter().any(|evidence| {
                evidence.gate == WorkflowGate::G0 && evidence.artifact_name == "STATE.md"
            });
            let accepted =
                latest_decision(&update.decisions, WorkflowGate::G0).is_some_and(|decision| {
                    decision.actor == DecisionActor::Consultant
                        && decision.outcome == DecisionOutcome::Accepted
                });
            if !has_state || !accepted {
                return Err(RunError::Conflict);
            }
        }

        if self.phase == WorkflowPhase::G1 && update.phase == WorkflowPhase::Handoff {
            let evidence_complete = update.gate_evidence.iter().any(|evidence| {
                evidence.gate == WorkflowGate::G1 && evidence.artifact_name == "G1-DESIGN.md"
            });
            let accepted =
                latest_decision(&update.decisions, WorkflowGate::G1).is_some_and(|decision| {
                    decision.actor == DecisionActor::BusinessSpecialist
                        && decision.outcome == DecisionOutcome::Accepted
                });
            if !evidence_complete || !accepted || update.status != WorkflowStatus::InProgress {
                return Err(RunError::Conflict);
            }
        }

        if self.phase == WorkflowPhase::Handoff && update.phase == WorkflowPhase::G2 {
            let accepted =
                latest_decision(&update.decisions, WorkflowGate::G1).is_some_and(|decision| {
                    decision.actor == DecisionActor::BusinessSpecialist
                        && decision.outcome == DecisionOutcome::Accepted
                });
            if !accepted
                || update.target_repository_id.is_none()
                || !update.g2_setup.as_ref().is_some_and(|setup| {
                    setup.repository_confirmed
                        && setup.empty_repository_confirmed
                        && setup.write_scope_repository_id.as_deref()
                            == update.target_repository_id.as_deref()
                })
                || update.status != WorkflowStatus::InProgress
            {
                return Err(RunError::Conflict);
            }
        }

        if self.phase == WorkflowPhase::G2 && update.phase == WorkflowPhase::Pilot {
            let Some(repository_id) = update.target_repository_id.as_deref() else {
                return Err(RunError::Conflict);
            };
            let has_evidence = update.gate_evidence.iter().any(|evidence| {
                evidence.gate == WorkflowGate::G2 && evidence.artifact_name == "G2-REPOSITORY.json"
            });
            let accepted =
                latest_decision(&update.decisions, WorkflowGate::G2).is_some_and(|decision| {
                    decision.actor == DecisionActor::Consultant
                        && decision.outcome == DecisionOutcome::Accepted
                });
            if !has_evidence
                || !accepted
                || update.status != WorkflowStatus::InProgress
                || !update
                    .g2_setup
                    .as_ref()
                    .is_some_and(|setup| setup.complete_for(repository_id))
            {
                return Err(RunError::Conflict);
            }
        }

        if self.phase == WorkflowPhase::Pilot && update.phase == WorkflowPhase::Pilot {
            let added_g3 = update.decisions[self.decisions.len()..]
                .iter()
                .filter(|decision| decision.gate == WorkflowGate::G3)
                .collect::<Vec<_>>();
            if added_g3.len() > 1 {
                return Err(RunError::Conflict);
            }
            let added_g3_decision = added_g3.first().copied();
            let latest_g3_revision = update
                .gate_evidence
                .iter()
                .rev()
                .find(|evidence| {
                    evidence.gate == WorkflowGate::G3
                        && evidence.artifact_name == "PILOT-DELIVERY.json"
                })
                .map(|evidence| evidence.artifact_revision.as_str());
            if update.status == WorkflowStatus::WaitingForUser
                && (self.status != WorkflowStatus::InProgress
                    || !update
                        .pilot_evidence
                        .as_ref()
                        .is_some_and(PilotEvidence::ready_for_review)
                    || !added_g3_decision.is_some_and(|decision| {
                        decision.actor == DecisionActor::Consultant
                            && decision.outcome == DecisionOutcome::Accepted
                            && decision.artifact_revision.as_deref() == latest_g3_revision
                            && latest_g3_revision.is_some()
                    }))
            {
                return Err(RunError::Conflict);
            }
            if update.status == WorkflowStatus::NeedsCorrection
                && !added_g3_decision.is_some_and(|decision| {
                    decision.gate == WorkflowGate::G3
                        && decision.outcome == DecisionOutcome::Rejected
                })
            {
                return Err(RunError::Conflict);
            }
            if let Some(decision) = added_g3_decision {
                let Some(evidence) = update.pilot_evidence.as_ref() else {
                    return Err(RunError::Conflict);
                };
                let submission = decision.actor == DecisionActor::Consultant
                    && decision.outcome == DecisionOutcome::Accepted
                    && self.status == WorkflowStatus::InProgress
                    && update.status == WorkflowStatus::WaitingForUser;
                let rejection = decision.actor == DecisionActor::BusinessSpecialist
                    && decision.outcome == DecisionOutcome::Rejected
                    && self.status == WorkflowStatus::WaitingForUser
                    && update.status == WorkflowStatus::NeedsCorrection
                    && evidence.valid()
                    && evidence.client_reviewed
                    && !evidence.review_notes.trim().is_empty()
                    && self
                        .pilot_evidence
                        .as_ref()
                        .is_some_and(|old| same_pilot_review_basis(old, evidence));
                if !submission && !rejection {
                    return Err(RunError::Conflict);
                }
            }
        }

        if self.phase == WorkflowPhase::Pilot && update.phase == WorkflowPhase::Expansion {
            let has_evidence = update.gate_evidence.iter().any(|evidence| {
                evidence.gate == WorkflowGate::G3 && evidence.artifact_name == "PILOT-DELIVERY.json"
            });
            let accepted =
                latest_decision(&update.decisions, WorkflowGate::G3).is_some_and(|decision| {
                    decision.actor == DecisionActor::BusinessSpecialist
                        && decision.outcome == DecisionOutcome::Accepted
                });
            if !has_evidence
                || !accepted
                || self.status != WorkflowStatus::WaitingForUser
                || !self
                    .decisions
                    .iter()
                    .rev()
                    .find(|decision| {
                        decision.gate == WorkflowGate::G3
                            && decision.actor == DecisionActor::Consultant
                    })
                    .is_some_and(|decision| {
                        decision.outcome == DecisionOutcome::Accepted
                            && decision.artifact_revision.as_deref()
                                == self
                                    .gate_evidence
                                    .iter()
                                    .rev()
                                    .find(|evidence| evidence.gate == WorkflowGate::G3)
                                    .map(|evidence| evidence.artifact_revision.as_str())
                            && decision.artifact_revision.is_some()
                    })
                || !self
                    .pilot_evidence
                    .as_ref()
                    .zip(update.pilot_evidence.as_ref())
                    .is_some_and(|(old, new)| same_pilot_review_basis(old, new))
                || update.status != WorkflowStatus::InProgress
                || !update
                    .pilot_evidence
                    .as_ref()
                    .is_some_and(PilotEvidence::complete)
            {
                return Err(RunError::Conflict);
            }
        }

        if self.phase == WorkflowPhase::Expansion && update.phase == WorkflowPhase::L0 {
            let has_evidence = update.gate_evidence.iter().any(|evidence| {
                evidence.gate == WorkflowGate::Expansion
                    && evidence.artifact_name == "IMS-EXPANSION.json"
            });
            let accepted = latest_decision(&update.decisions, WorkflowGate::Expansion).is_some_and(
                |decision| {
                    decision.actor == DecisionActor::Consultant
                        && decision.outcome == DecisionOutcome::Accepted
                },
            );
            if !has_evidence || !accepted || update.status != WorkflowStatus::InProgress {
                return Err(RunError::Conflict);
            }
        }

        if self.phase == WorkflowPhase::L0 && update.phase == WorkflowPhase::Consolidation {
            let has_evidence = update.gate_evidence.iter().any(|evidence| {
                evidence.gate == WorkflowGate::L0 && evidence.artifact_name == "L0-DELIVERY.json"
            });
            let accepted =
                latest_decision(&update.decisions, WorkflowGate::L0).is_some_and(|decision| {
                    decision.actor == DecisionActor::Consultant
                        && decision.outcome == DecisionOutcome::Accepted
                });
            if !has_evidence || !accepted || update.status != WorkflowStatus::InProgress {
                return Err(RunError::Conflict);
            }
        }

        if self.phase == WorkflowPhase::Consolidation && update.phase == WorkflowPhase::Q4Q5 {
            let has_evidence = update.gate_evidence.iter().any(|evidence| {
                evidence.gate == WorkflowGate::Consolidation
                    && evidence.artifact_name == "CONSOLIDATION.json"
            });
            let accepted = latest_decision(&update.decisions, WorkflowGate::Consolidation)
                .is_some_and(|decision| {
                    decision.actor == DecisionActor::Consultant
                        && decision.outcome == DecisionOutcome::Accepted
                });
            if !has_evidence || !accepted || update.status != WorkflowStatus::InProgress {
                return Err(RunError::Conflict);
            }
        }

        if self.phase == WorkflowPhase::Q4Q5 && update.phase == WorkflowPhase::Acceptance {
            let q4_evidence = update.gate_evidence.iter().any(|evidence| {
                evidence.gate == WorkflowGate::Q4 && evidence.artifact_name == "Q4-VALIDATION.json"
            });
            let q5_evidence = update.gate_evidence.iter().any(|evidence| {
                evidence.gate == WorkflowGate::Q5 && evidence.artifact_name == "Q5-SOURCE-MAP.json"
            });
            let q4_accepted =
                latest_decision(&update.decisions, WorkflowGate::Q4).is_some_and(|decision| {
                    decision.actor == DecisionActor::Consultant
                        && decision.outcome == DecisionOutcome::Accepted
                });
            let q5_accepted =
                latest_decision(&update.decisions, WorkflowGate::Q5).is_some_and(|decision| {
                    decision.actor == DecisionActor::Consultant
                        && decision.outcome == DecisionOutcome::Accepted
                });
            if !q4_evidence
                || !q5_evidence
                || !q4_accepted
                || !q5_accepted
                || update.status != WorkflowStatus::InProgress
            {
                return Err(RunError::Conflict);
            }
        }

        if self.phase == WorkflowPhase::Acceptance && update.phase == WorkflowPhase::Acceptance {
            let has_delivery = update.gate_evidence.iter().any(|evidence| {
                evidence.gate == WorkflowGate::Delivery
                    && evidence.artifact_name == "IMS-DELIVERY.json"
            });
            let added_delivery_decision =
                update
                    .decisions
                    .get(self.decisions.len()..)
                    .and_then(|decisions| {
                        decisions
                            .iter()
                            .rev()
                            .find(|decision| decision.gate == WorkflowGate::Delivery)
                    });
            match update.status {
                WorkflowStatus::WaitingForUser => {
                    if !has_delivery
                        || !matches!(
                            self.status,
                            WorkflowStatus::InProgress | WorkflowStatus::NeedsCorrection
                        )
                    {
                        return Err(RunError::Conflict);
                    }
                }
                WorkflowStatus::NeedsCorrection => {
                    if self.status != WorkflowStatus::WaitingForUser
                        || !has_delivery
                        || !added_delivery_decision.is_some_and(|decision| {
                            decision.actor == DecisionActor::BusinessSpecialist
                                && decision.outcome == DecisionOutcome::Rejected
                        })
                    {
                        return Err(RunError::Conflict);
                    }
                }
                WorkflowStatus::Complete => {
                    if self.status != WorkflowStatus::WaitingForUser
                        || !has_delivery
                        || !latest_decision(&update.decisions, WorkflowGate::Delivery).is_some_and(
                            |decision| {
                                decision.actor == DecisionActor::BusinessSpecialist
                                    && decision.outcome == DecisionOutcome::Accepted
                            },
                        )
                    {
                        return Err(RunError::Conflict);
                    }
                }
                _ => return Err(RunError::Conflict),
            }
            if let Some(decision) = added_delivery_decision
                && (decision.actor != DecisionActor::BusinessSpecialist
                    || (decision.outcome == DecisionOutcome::Accepted
                        && update.status != WorkflowStatus::Complete)
                    || (decision.outcome == DecisionOutcome::Rejected
                        && update.status != WorkflowStatus::NeedsCorrection))
            {
                return Err(RunError::Conflict);
            }
        }

        let revision = self.revision.checked_add(1).ok_or(RunError::Storage)?;
        let mut updated = self.clone();
        updated.revision = revision;
        updated.phase = update.phase;
        updated.status = update.status;
        updated.target_repository_id = update.target_repository_id;
        updated.gate_evidence = update.gate_evidence;
        updated.decisions = update.decisions;
        updated.g2_setup = update.g2_setup.or_else(|| self.g2_setup.clone());
        updated.pilot_evidence = update
            .pilot_evidence
            .or_else(|| self.pilot_evidence.clone());
        updated.generated_models = update.generated_models;
        if !updated.valid(
            Uuid::parse_str(&updated.project_id).map_err(|_| RunError::Corrupt)?,
            Uuid::parse_str(&updated.id).map_err(|_| RunError::Corrupt)?,
        ) {
            return Err(RunError::Conflict);
        }
        Ok(updated)
    }
}

fn latest_decision(decisions: &[GateDecision], gate: WorkflowGate) -> Option<&GateDecision> {
    decisions
        .iter()
        .rev()
        .find(|decision| decision.gate == gate)
}

fn g1_decision_matches_evidence(decisions: &[GateDecision], evidence: &[GateEvidenceRef]) -> bool {
    let decision = latest_decision(decisions, WorkflowGate::G1);
    let revision = evidence
        .iter()
        .rev()
        .find(|item| item.gate == WorkflowGate::G1 && item.artifact_name == "G1-DESIGN.md")
        .map(|item| item.artifact_revision.as_str());
    decision.is_some_and(|decision| {
        decision.actor == DecisionActor::BusinessSpecialist
            && decision.outcome == DecisionOutcome::Accepted
            && revision.is_some()
            && decision.artifact_revision.as_deref() == revision
    })
}

fn artifact_run_matches(run: &RunRecord, artifact_run_id: &str) -> bool {
    artifact_run_id == run.id || run.inherited_run_ids.iter().any(|id| id == artifact_run_id)
}

fn read_g1_scope(
    data: &std::path::Path,
    project_id: Uuid,
    run: &RunRecord,
    evidence: &[GateEvidenceRef],
) -> Result<G1Scope, RunError> {
    let reference = evidence
        .iter()
        .rev()
        .find(|item| item.gate == WorkflowGate::G1 && item.artifact_name == "G1-DESIGN.md")
        .ok_or(RunError::Conflict)?;
    let text = projects::artifact_revision_text(
        data,
        project_id,
        &reference.artifact_name,
        &reference.artifact_revision,
    )
    .map_err(|_| RunError::Storage)?
    .ok_or(RunError::Conflict)?;
    let scope = g1_scope_from_design(&text).ok_or(RunError::InvalidG1Design)?;
    if !scope.valid_for(project_id, run) {
        return Err(RunError::InvalidG1Design);
    }
    Ok(scope)
}

fn read_handoff(
    data: &std::path::Path,
    project_id: Uuid,
    evidence: &[GateEvidenceRef],
) -> Result<HandoffArtifact, RunError> {
    let reference = evidence
        .iter()
        .rev()
        .find(|item| item.gate == WorkflowGate::Handoff)
        .ok_or(RunError::InvalidHandoff)?;
    let text = projects::artifact_revision_text(
        data,
        project_id,
        &reference.artifact_name,
        &reference.artifact_revision,
    )
    .map_err(|_| RunError::Storage)?
    .ok_or(RunError::InvalidHandoff)?;
    let artifact =
        serde_json::from_str::<HandoffArtifact>(&text).map_err(|_| RunError::InvalidHandoff)?;
    if reference.artifact_name != format!("HANDOFF-{}.json", artifact.run_id) {
        return Err(RunError::InvalidHandoff);
    }
    Ok(artifact)
}

fn read_gate_artifact<T: for<'de> Deserialize<'de>>(
    data: &std::path::Path,
    project_id: Uuid,
    evidence: &[GateEvidenceRef],
    gate: WorkflowGate,
    artifact_name: &str,
) -> Result<Option<T>, RunError> {
    let Some(reference) = evidence.iter().rev().find(|item| item.gate == gate) else {
        return Ok(None);
    };
    if reference.artifact_name != artifact_name {
        return Err(RunError::Conflict);
    }
    let Some(text) = projects::artifact_revision_text(
        data,
        project_id,
        &reference.artifact_name,
        &reference.artifact_revision,
    )
    .map_err(|_| RunError::Storage)?
    else {
        return Err(RunError::Conflict);
    };
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|_| RunError::Conflict)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RunPage {
    runs: Vec<RunSummary>,
    next_cursor: Option<String>,
}

#[derive(Debug)]
enum RunError {
    ProjectNotFound,
    RunNotFound,
    SourceNotFound,
    Conflict,
    InvalidG1Design,
    LegacyG1Register,
    InvalidHandoff,
    UnresolvedWrite,
    UnverifiedPilot,
    UnverifiedChecks,
    UnverifiedModels,
    UnverifiedWriteScope,
    Limit,
    Corrupt,
    Storage,
}

fn canonical_uuid(value: &str) -> Option<Uuid> {
    Uuid::parse_str(value)
        .ok()
        .filter(|id| id.to_string() == value)
}

fn authorized(headers: &HeaderMap, state: &AppState) -> bool {
    auth_ok(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok()),
        &state.config.agent_token,
    )
}

fn response(status: StatusCode, value: serde_json::Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(value)).into_response()
}

fn project_error(project: projects::ProjectLookup) -> Result<(), RunError> {
    match project {
        projects::ProjectLookup::Found => Ok(()),
        projects::ProjectLookup::NotFound => Err(RunError::ProjectNotFound),
        projects::ProjectLookup::Corrupt => Err(RunError::Corrupt),
        projects::ProjectLookup::Unavailable => Err(RunError::Storage),
    }
}

fn run_error(error: RunError) -> Response {
    match error {
        RunError::ProjectNotFound => {
            response(StatusCode::NOT_FOUND, json!({"error": "Project not found"}))
        }
        RunError::RunNotFound => response(StatusCode::NOT_FOUND, json!({"error": "Run not found"})),
        RunError::SourceNotFound => response(
            StatusCode::NOT_FOUND,
            json!({"error": "Run baseline contains a missing source"}),
        ),
        RunError::Conflict => response(
            StatusCode::CONFLICT,
            json!({"error": "Run ID already exists with a different baseline"}),
        ),
        RunError::InvalidG1Design => response(
            StatusCode::CONFLICT,
            json!({"error": "A structured G1 design with pilot and planned areas is required. Restart at G1 and approve the design."}),
        ),
        RunError::LegacyG1Register => response(
            StatusCode::CONFLICT,
            json!({"error": "A G1 version 2 process register is required. Start a new run at G1 and review the register."}),
        ),
        RunError::InvalidHandoff => response(
            StatusCode::CONFLICT,
            json!({"error": "A reviewed handoff bound to this G1 revision, repository and G2 setup is required. Restart at Handoff to revise it."}),
        ),
        RunError::UnresolvedWrite => response(
            StatusCode::CONFLICT,
            json!({"error": "A model write has an unknown outcome or a created model awaits readback. Inspect the target repository before continuing."}),
        ),
        RunError::UnverifiedPilot => response(
            StatusCode::CONFLICT,
            json!({"error": "Pilot model IDs must come from successful creation and matching modelM8 readback in this run and repository."}),
        ),
        RunError::UnverifiedChecks => response(
            StatusCode::CONFLICT,
            json!({"error": "A required check has no matching recorded modelM8 result, has failing or incomplete findings without an exception, or became stale after a later write in this phase."}),
        ),
        RunError::UnverifiedModels => response(
            StatusCode::CONFLICT,
            json!({"error": "A model in the evidence lacks a matching creation and readback in the required phase."}),
        ),
        RunError::UnverifiedWriteScope => response(
            StatusCode::CONFLICT,
            json!({"error": "G2 needs, after its last write, a recorded unfiltered verify_document_links result that passes, and a recorded get_write_scope result from modelM8 3.0 or later showing direct writes, a required lock and a lock on the target repository."}),
        ),
        RunError::Limit => response(
            StatusCode::CONFLICT,
            json!({"error": "Project run limit reached"}),
        ),
        RunError::Corrupt => response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Run or project data is corrupt"}),
        ),
        RunError::Storage => response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Run storage failed; write outcome may be unknown"}),
        ),
    }
}

pub async fn create_run(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath(project_id): ApiPath<String>,
    body: Bytes,
) -> Response {
    if !authorized(&headers, &state) {
        return response(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let Some(project_id) = canonical_uuid(&project_id) else {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid project ID"}),
        );
    };
    let body: CreateRun = match serde_json::from_slice::<CreateRun>(&body) {
        Ok(body) if body.valid() => body,
        _ => return response(StatusCode::BAD_REQUEST, json!({"error": "Invalid run"})),
    };
    let Some(data) = state.project_data.clone() else {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage unavailable"}),
        );
    };
    let _operation_lock = match lock_workflow_operation(data.clone(), &project_id.to_string()).await
    {
        Ok(lock) => lock,
        Err(_) => return run_error(RunError::Storage),
    };
    let outcome = tokio::task::spawn_blocking(move || {
        project_error(projects::lookup(&data, project_id))?;
        let plan_id = canonical_uuid(&body.plan_source_id).ok_or(RunError::Storage)?;
        let plan_hash = projects::source_digest_for_run(&data, project_id, plan_id)
            .map_err(source_error)?
            .ok_or(RunError::SourceNotFound)?;
        let plan = SourceSnapshot {
            source_id: plan_id.to_string(),
            sha256: plan_hash,
        };
        let mut source_baseline = Vec::with_capacity(body.source_ids.len());
        for source_id in &body.source_ids {
            let source_id = canonical_uuid(source_id).ok_or(RunError::Storage)?;
            let sha256 = projects::source_digest_for_run(&data, project_id, source_id)
                .map_err(source_error)?
                .ok_or(RunError::SourceNotFound)?;
            source_baseline.push(SourceSnapshot {
                source_id: source_id.to_string(),
                sha256,
            });
        }
        let run_id = canonical_uuid(&body.run_id).ok_or(RunError::Storage)?;
        let run = if let Some(source_run_id) = body.source_run_id.as_deref() {
            let source_run_id = canonical_uuid(source_run_id).ok_or(RunError::Conflict)?;
            let source_run =
                disk::get(&data, project_id, source_run_id)?.ok_or(RunError::RunNotFound)?;
            source_run.fork(
                run_id,
                plan,
                source_baseline,
                body.target_repository_id,
                body.start_phase.ok_or(RunError::Conflict)?,
                body.rerun_review.ok_or(RunError::Conflict)?,
            )?
        } else {
            RunRecord::new(
                project_id,
                run_id,
                plan,
                source_baseline,
                body.target_repository_id,
            )?
        };
        disk::create(&data, project_id, run)
    })
    .await;
    match outcome {
        Ok(Ok((run, created))) => response(
            if created {
                StatusCode::CREATED
            } else {
                StatusCode::OK
            },
            json!(run),
        ),
        Ok(Err(error)) => run_error(error),
        Err(_) => run_error(RunError::Storage),
    }
}

fn source_error(error: projects::SourceDigestError) -> RunError {
    match error {
        projects::SourceDigestError::ProjectNotFound => RunError::ProjectNotFound,
        projects::SourceDigestError::Corrupt => RunError::Corrupt,
        projects::SourceDigestError::Storage => RunError::Storage,
    }
}

pub async fn list_runs(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath(project_id): ApiPath<String>,
    query: Result<Query<RunPageQuery>, QueryRejection>,
) -> Response {
    if !authorized(&headers, &state) {
        return response(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let Some(project_id) = canonical_uuid(&project_id) else {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid project ID"}),
        );
    };
    let Ok(Query(query)) = query else {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid run page query"}),
        );
    };
    let limit = query.limit.unwrap_or(50);
    if limit == 0
        || limit > MAX_RUN_PAGE
        || query
            .after
            .as_deref()
            .is_some_and(|id| canonical_uuid(id).is_none())
    {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid run page query"}),
        );
    }
    let Some(data) = state.project_data.clone() else {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage unavailable"}),
        );
    };
    let outcome = tokio::task::spawn_blocking(move || {
        project_error(projects::lookup(&data, project_id))?;
        disk::list(&data, project_id, query.after.as_deref(), limit)
    })
    .await;
    match outcome {
        Ok(Ok(page)) => response(StatusCode::OK, json!(page)),
        Ok(Err(error)) => run_error(error),
        Err(_) => run_error(RunError::Storage),
    }
}

pub async fn get_run(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath((project_id, run_id)): ApiPath<(String, String)>,
) -> Response {
    if !authorized(&headers, &state) {
        return response(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let (Some(project_id), Some(run_id)) = (canonical_uuid(&project_id), canonical_uuid(&run_id))
    else {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid project or run ID"}),
        );
    };
    let Some(data) = state.project_data.clone() else {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage unavailable"}),
        );
    };
    let outcome = tokio::task::spawn_blocking(move || {
        project_error(projects::lookup(&data, project_id))?;
        disk::get(&data, project_id, run_id)
    })
    .await;
    match outcome {
        Ok(Ok(Some(run))) => response(StatusCode::OK, json!(run)),
        Ok(Ok(None)) => response(StatusCode::NOT_FOUND, json!({"error": "Run not found"})),
        Ok(Err(error)) => run_error(error),
        Err(_) => run_error(RunError::Storage),
    }
}

pub async fn list_tool_events(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath((project_id, run_id)): ApiPath<(String, String)>,
) -> Response {
    if !authorized(&headers, &state) {
        return response(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let (Some(project_id), Some(run_id)) = (canonical_uuid(&project_id), canonical_uuid(&run_id))
    else {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid project or run ID"}),
        );
    };
    let Some(data) = state.project_data.clone() else {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage unavailable"}),
        );
    };
    let outcome = tokio::task::spawn_blocking(move || {
        project_error(projects::lookup(&data, project_id))?;
        let run = disk::get(&data, project_id, run_id)?.ok_or(RunError::RunNotFound)?;
        let texts = projects::list_run_tool_event_texts(&data, project_id, run_id)
            .map_err(|_| RunError::Storage)?;
        let mut events = texts
            .into_iter()
            .map(|(server_recorded, text)| {
                let event: ModelToolEvent =
                    serde_json::from_str(&text).map_err(|_| RunError::Corrupt)?;
                if !event.valid_for(project_id, &run) {
                    return Err(RunError::Corrupt);
                }
                Ok((server_recorded, event))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let server_events = events
            .iter()
            .filter(|(server_recorded, _)| *server_recorded)
            .map(|(_, event)| event.clone())
            .collect::<Vec<_>>();
        let (unresolved, created) =
            model_write_state(&server_events).map_err(|_| RunError::Corrupt)?;
        let created_models = created
            .into_iter()
            .map(|model| {
                json!({
                    "modelId": model.model_id,
                    "phase": model.phase,
                    "verified": model.verified,
                    "operationId": model.operation_id.to_string()
                })
            })
            .collect::<Vec<_>>();
        events.sort_by_key(|(_, event)| event.recorded_at_ms);
        let events = events
            .into_iter()
            .map(|(server_recorded, event)| {
                let mut value = serde_json::to_value(event).map_err(|_| RunError::Storage)?;
                value["storageOrigin"] = json!(if server_recorded { "server" } else { "legacy" });
                Ok(value)
            })
            .collect::<Result<Vec<_>, RunError>>()?;
        Ok(json!({
            "events": events,
            "unresolvedWrites": unresolved,
            "createdModels": created_models,
            "writeSnapshot": write_snapshot(&server_events)
        }))
    })
    .await;
    match outcome {
        Ok(Ok(result)) => response(StatusCode::OK, result),
        Ok(Err(error)) => run_error(error),
        Err(_) => run_error(RunError::Storage),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ActiveAreaRequest {
    area: String,
}

/// Records the Expansion area that the following writes and checks belong to.
pub async fn set_active_area(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath((project_id, run_id)): ApiPath<(String, String)>,
    body: Bytes,
) -> Response {
    if !authorized(&headers, &state) {
        return response(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let (Some(project_id), Some(run_id)) = (canonical_uuid(&project_id), canonical_uuid(&run_id))
    else {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid project or run ID"}),
        );
    };
    let Ok(body) = serde_json::from_slice::<ActiveAreaRequest>(&body) else {
        return response(StatusCode::BAD_REQUEST, json!({"error": "Invalid area"}));
    };
    let Some(data) = state.project_data.clone() else {
        return run_error(RunError::Storage);
    };
    let _operation_lock = match lock_workflow_operation(data.clone(), &project_id.to_string()).await
    {
        Ok(lock) => lock,
        Err(_) => return run_error(RunError::Storage),
    };
    let run = match disk::latest(&data, project_id) {
        Ok(Some(run))
            if run.id == run_id.to_string()
                && run.phase == WorkflowPhase::Expansion
                && run.status == WorkflowStatus::InProgress =>
        {
            run
        }
        Ok(_) => return run_error(RunError::Conflict),
        Err(error) => return run_error(error),
    };
    let Ok(scope) = read_g1_scope(&data, project_id, &run, &run.gate_evidence) else {
        return run_error(RunError::InvalidG1Design);
    };
    if !scope.planned_areas.contains(&body.area) {
        return response(
            StatusCode::CONFLICT,
            json!({"error": "The area is not in the approved G1 design"}),
        );
    }
    let Some(context) = (match tool_event_context(
        &data,
        &project_id.to_string(),
        run.target_repository_id.as_deref().unwrap_or_default(),
    ) {
        Ok(context) => context,
        Err(_) => return run_error(RunError::Storage),
    }) else {
        return run_error(RunError::Conflict);
    };
    match unresolved_model_writes(&data, &context) {
        Ok(false) => {}
        Ok(true) => return run_error(RunError::UnresolvedWrite),
        Err(_) => return run_error(RunError::Storage),
    }
    let recorded_at_ms = match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(time) => match u64::try_from(time.as_millis()) {
            Ok(value) if value > 0 => value,
            _ => return run_error(RunError::Storage),
        },
        Err(_) => return run_error(RunError::Storage),
    };
    let event_id = Uuid::new_v4();
    let event = ModelToolEvent {
        version: 7,
        event_id: event_id.to_string(),
        project_id: project_id.to_string(),
        run_id: run_id.to_string(),
        repository_id: context.repository_id.clone(),
        phase: WorkflowPhase::Expansion,
        tool: ACTIVE_AREA_EVENT.into(),
        outcome: ToolCallOutcome::Succeeded,
        recorded_at_ms,
        approval_id: None,
        requested_model_id: None,
        requested_language_id: None,
        compare_language_id: None,
        review_detail_model_ids: None,
        review_layout_mode: None,
        find_query: None,
        area: Some(body.area.clone()),
        operation_id: None,
        event_kind: None,
        creation_attempt: None,
        verified_creation_operation_id: None,
        phase_write_snapshot: None,
        check_scope_complete: None,
        result: Some(body.area),
        result_omitted: None,
    };
    if !event.valid() {
        return run_error(RunError::Conflict);
    }
    let Ok(text) = serde_json::to_string(&event) else {
        return run_error(RunError::Storage);
    };
    match projects::store_run_tool_event(data, project_id, run_id, event_id, text).await {
        Ok(()) => response(
            StatusCode::CREATED,
            json!({"eventId": event_id.to_string(), "area": event.area}),
        ),
        Err(_) => run_error(RunError::Storage),
    }
}

pub async fn record_recovery_decision(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath((project_id, run_id)): ApiPath<(String, String)>,
    body: Bytes,
) -> Response {
    if !authorized(&headers, &state) {
        return response(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let (Some(project_id), Some(run_id)) = (canonical_uuid(&project_id), canonical_uuid(&run_id))
    else {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid project or run ID"}),
        );
    };
    let Ok(body) = serde_json::from_slice::<RecoveryRequest>(&body) else {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid recovery decision"}),
        );
    };
    if !body.confirmed
        || body.notes.trim().is_empty()
        || body.notes.len() > 16_384
        || body
            .notes
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        || canonical_uuid(&body.source_run_id).is_none()
        || canonical_uuid(&body.inspection_event_id).is_none()
    {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid recovery decision"}),
        );
    }
    let Some(data) = state.project_data.clone() else {
        return run_error(RunError::Storage);
    };
    let _operation_lock = match lock_workflow_operation(data.clone(), &project_id.to_string()).await
    {
        Ok(lock) => lock,
        Err(_) => return run_error(RunError::Storage),
    };
    let current = match disk::latest(&data, project_id) {
        Ok(Some(run))
            if run.id == run_id.to_string()
                && run.revision == body.expected_revision
                && run.status == WorkflowStatus::InProgress =>
        {
            run
        }
        Ok(_) => return run_error(RunError::Conflict),
        Err(error) => return run_error(error),
    };
    let Some(repository_id) = current.target_repository_id.as_ref() else {
        return run_error(RunError::Conflict);
    };
    let source_id = canonical_uuid(&body.source_run_id).expect("validated source run");
    let source = match disk::get(&data, project_id, source_id) {
        Ok(Some(run))
            if run.id != current.id
                && run.revision == body.source_revision
                && run.target_repository_id.as_ref() == Some(repository_id) =>
        {
            run
        }
        Ok(_) => return run_error(RunError::Conflict),
        Err(error) => return run_error(error),
    };
    let context = |run: &RunRecord| ToolEventContext {
        project_id,
        run_id: canonical_uuid(&run.id).expect("validated run"),
        repository_id: repository_id.clone(),
        phase: run.phase.clone(),
        requested_model_id: None,
        requested_language_id: None,
        compare_language_id: None,
        review_detail_model_ids: None,
        review_layout_mode: None,
        find_query: None,
        area: None,
        operation_id: None,
        event_kind: None,
        creation_attempt: false,
        verified_creation_operation_id: None,
        phase_write_snapshot: None,
        check_scope_complete: None,
    };
    let load = |run: &RunRecord| -> Result<Vec<ModelToolEvent>, String> {
        server_tool_events(
            projects::list_run_tool_event_texts(
                &data,
                project_id,
                canonical_uuid(&run.id).ok_or("invalid run")?,
            )?,
            &context(run),
        )
    };
    let source_events = match load(&source) {
        Ok(events) => events,
        Err(_) => return run_error(RunError::Storage),
    };
    let (unresolved, created) = match model_write_state(&source_events) {
        Ok(state) => state,
        Err(_) => return run_error(RunError::Corrupt),
    };
    if !unresolved || write_snapshot(&source_events) != body.source_write_snapshot {
        return run_error(RunError::Conflict);
    }
    let current_events = match load(&current) {
        Ok(events) => events,
        Err(_) => return run_error(RunError::Storage),
    };
    if !current_events.iter().any(|event| {
        event.event_id == body.inspection_event_id
            && event.outcome == ToolCallOutcome::Succeeded
            && event.result.is_some()
            && matches!(
                event.tool.as_str(),
                "get_repository" | "find_models" | "get_process_overview" | "get_navigation_tree"
            )
    }) {
        return response(
            StatusCode::CONFLICT,
            json!({"error": "A successful repository inspection event in this run is required"}),
        );
    }
    if created.iter().filter(|model| !model.verified).any(|model| {
        !current_events.iter().any(|event| {
            event.tool == "get_process_overview"
                && event.outcome == ToolCallOutcome::Succeeded
                && event.requested_model_id.as_deref() == Some(model.model_id.as_str())
                && event
                    .result
                    .as_deref()
                    .is_some_and(|result| overview_confirms_model(result, &model.model_id))
        })
    }) {
        return response(
            StatusCode::CONFLICT,
            json!({"error": "Every known created model must be read back in this repository before recovery"}),
        );
    }
    let decision = RecoveryDecision {
        decision_run_revision: current.revision,
        source_run_id: body.source_run_id,
        source_revision: body.source_revision,
        source_write_snapshot: body.source_write_snapshot,
        inspection_event_id: body.inspection_event_id,
        notes: body.notes,
    };
    let recorded_at_ms = match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(time) => match u64::try_from(time.as_millis()) {
            Ok(value) if value > 0 => value,
            _ => return run_error(RunError::Storage),
        },
        Err(_) => return run_error(RunError::Storage),
    };
    let event_id = Uuid::new_v4();
    let event = ModelToolEvent {
        version: 6,
        event_id: event_id.to_string(),
        project_id: project_id.to_string(),
        run_id: run_id.to_string(),
        repository_id: repository_id.clone(),
        phase: current.phase,
        tool: "__ims_recovery_decision".into(),
        outcome: ToolCallOutcome::Succeeded,
        recorded_at_ms,
        approval_id: None,
        requested_model_id: None,
        requested_language_id: None,
        compare_language_id: None,
        review_detail_model_ids: None,
        review_layout_mode: None,
        find_query: None,
        area: None,
        operation_id: None,
        event_kind: None,
        creation_attempt: None,
        verified_creation_operation_id: None,
        phase_write_snapshot: None,
        check_scope_complete: None,
        result: Some(match serde_json::to_string(&decision) {
            Ok(value) => value,
            Err(_) => return run_error(RunError::Storage),
        }),
        result_omitted: None,
    };
    if !event.valid() {
        return run_error(RunError::Conflict);
    }
    let text = match serde_json::to_string(&event) {
        Ok(value) => value,
        Err(_) => return run_error(RunError::Storage),
    };
    match projects::store_run_tool_event(data, project_id, run_id, event_id, text).await {
        Ok(()) => response(
            StatusCode::CREATED,
            json!({"eventId": event_id.to_string()}),
        ),
        Err(_) => run_error(RunError::Storage),
    }
}

pub async fn update_checkpoint(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    ApiPath((project_id, run_id)): ApiPath<(String, String)>,
    body: Bytes,
) -> Response {
    if !authorized(&headers, &state) {
        return response(StatusCode::UNAUTHORIZED, json!({"error": "Unauthorized"}));
    }
    let (Some(project_id), Some(run_id)) = (canonical_uuid(&project_id), canonical_uuid(&run_id))
    else {
        return response(
            StatusCode::BAD_REQUEST,
            json!({"error": "Invalid project or run ID"}),
        );
    };
    let update = match serde_json::from_slice::<CheckpointUpdate>(&body) {
        Ok(update) if update.valid() => update,
        _ => {
            return response(
                StatusCode::BAD_REQUEST,
                json!({"error": "Invalid workflow checkpoint"}),
            );
        }
    };
    let Some(data) = state.project_data.clone() else {
        return response(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error": "Project storage unavailable"}),
        );
    };
    let _operation_lock = match lock_workflow_operation(data.clone(), &project_id.to_string()).await
    {
        Ok(lock) => lock,
        Err(_) => return run_error(RunError::Storage),
    };
    let outcome = tokio::task::spawn_blocking(move || {
        project_error(projects::lookup(&data, project_id))?;
        let current = disk::get(&data, project_id, run_id)?.ok_or(RunError::RunNotFound)?;
        if (phase_rank(&update.phase) > phase_rank(&current.phase)
            || matches!(
                update.status,
                WorkflowStatus::WaitingForUser | WorkflowStatus::Complete
            ))
            && let Some(repository_id) = current.target_repository_id.as_ref()
        {
            let context = ToolEventContext {
                project_id,
                run_id,
                repository_id: repository_id.clone(),
                phase: current.phase.clone(),
                requested_model_id: None,
                requested_language_id: None,
                compare_language_id: None,
                review_detail_model_ids: None,
                review_layout_mode: None,
                find_query: None,
                area: None,
                operation_id: None,
                event_kind: None,
                creation_attempt: false,
                verified_creation_operation_id: None,
                phase_write_snapshot: None,
                check_scope_complete: None,
            };
            if unresolved_model_writes(&data, &context).map_err(|_| RunError::Storage)? {
                return Err(RunError::UnresolvedWrite);
            }
            if phase_rank(&update.phase) > phase_rank(&WorkflowPhase::G2)
                && prior_unresolved_writes(&data, project_id, &current, repository_id)
                    .map_err(|_| RunError::Storage)?
            {
                return Err(RunError::UnresolvedWrite);
            }
        }
        if phase_rank(&current.phase) >= phase_rank(&WorkflowPhase::Expansion)
            && (phase_rank(&update.phase) > phase_rank(&current.phase)
                || matches!(
                    update.status,
                    WorkflowStatus::WaitingForUser | WorkflowStatus::Complete
                ))
            && !pilot_artifact_matches(&data, project_id, &current)
                .map_err(|_| RunError::Storage)?
        {
            return Err(RunError::UnverifiedPilot);
        }
        for evidence in &update.gate_evidence {
            if !projects::artifact_revision_exists(
                &data,
                project_id,
                &evidence.artifact_name,
                &evidence.artifact_revision,
            )
            .map_err(|_| RunError::Storage)?
            {
                return Err(RunError::Conflict);
            }
        }
        let g1_scope = if phase_rank(&update.phase) >= phase_rank(&WorkflowPhase::Handoff) {
            let scope = read_g1_scope(&data, project_id, &current, &update.gate_evidence)?;
            if current.phase == WorkflowPhase::G1
                && update.phase == WorkflowPhase::Handoff
                && scope.version != 2
            {
                return Err(RunError::LegacyG1Register);
            }
            if update
                .pilot_evidence
                .as_ref()
                .or(current.pilot_evidence.as_ref())
                .is_some_and(|pilot| pilot.pilot_area != scope.pilot_area)
            {
                return Err(RunError::Conflict);
            }
            Some(scope)
        } else {
            None
        };
        if phase_rank(&update.phase) >= phase_rank(&WorkflowPhase::G2) {
            let handoff = read_handoff(&data, project_id, &update.gate_evidence)?;
            if !handoff.valid_for(
                project_id,
                &current,
                &update.gate_evidence,
                update.target_repository_id.as_deref(),
                update.g2_setup.as_ref().or(current.g2_setup.as_ref()),
            ) {
                return Err(RunError::InvalidHandoff);
            }
            if current.phase == WorkflowPhase::Handoff
                && update.phase == WorkflowPhase::G2
                && !g1_scope
                    .as_ref()
                    .is_some_and(|scope| handoff.rows_match_register(&scope.process_register))
            {
                return Err(RunError::InvalidHandoff);
            }
        }
        if let Some(evidence) = update
            .gate_evidence
            .iter()
            .rev()
            .find(|evidence| evidence.gate == WorkflowGate::G2)
        {
            let Some(text) = projects::artifact_revision_text(
                &data,
                project_id,
                &evidence.artifact_name,
                &evidence.artifact_revision,
            )
            .map_err(|_| RunError::Storage)?
            else {
                return Err(RunError::Conflict);
            };
            let artifact = serde_json::from_str::<G2EvidenceArtifact>(&text)
                .map_err(|_| RunError::Conflict)?;
            let Some(setup) = update.g2_setup.as_ref() else {
                return Err(RunError::Conflict);
            };
            if evidence.artifact_name != "G2-REPOSITORY.json"
                || artifact.version != 1
                || artifact.project_id != project_id.to_string()
                || !artifact_run_matches(&current, &artifact.run_id)
                || artifact.target_repository_id
                    != update.target_repository_id.as_deref().unwrap_or_default()
                || &artifact.setup != setup
            {
                return Err(RunError::Conflict);
            }
            if current.phase == WorkflowPhase::G2
                && update.phase == WorkflowPhase::Pilot
                && !g2_write_scope_registered(
                    &data,
                    project_id,
                    &current,
                    &artifact.target_repository_id,
                )
                .map_err(|_| RunError::Storage)?
            {
                return Err(RunError::UnverifiedWriteScope);
            }
        }
        if let Some(evidence) = update
            .gate_evidence
            .iter()
            .rev()
            .find(|evidence| evidence.gate == WorkflowGate::G3)
        {
            if evidence.artifact_name != "PILOT-DELIVERY.json" {
                return Err(RunError::Conflict);
            }
            let Some(text) = projects::artifact_revision_text(
                &data,
                project_id,
                &evidence.artifact_name,
                &evidence.artifact_revision,
            )
            .map_err(|_| RunError::Storage)?
            else {
                return Err(RunError::Conflict);
            };
            let artifact = serde_json::from_str::<PilotEvidenceArtifact>(&text)
                .map_err(|_| RunError::Conflict)?;
            let Some(pilot_evidence) = update.pilot_evidence.as_ref() else {
                return Err(RunError::Conflict);
            };
            if artifact.version != 2
                || artifact.project_id != project_id.to_string()
                || !artifact_run_matches(&current, &artifact.run_id)
                || artifact.target_repository_id
                    != update.target_repository_id.as_deref().unwrap_or_default()
                || &artifact.evidence != pilot_evidence
            {
                return Err(RunError::Conflict);
            }
            if current.phase == WorkflowPhase::Pilot
                && (update.status == WorkflowStatus::WaitingForUser
                    || update.phase == WorkflowPhase::Expansion)
                && !pilot_models_verified(
                    &data,
                    project_id,
                    run_id,
                    &artifact.target_repository_id,
                    pilot_evidence,
                )
                .map_err(|_| RunError::Storage)?
            {
                return Err(RunError::UnverifiedPilot);
            }
            if current.phase == WorkflowPhase::Pilot
                && (update.status == WorkflowStatus::WaitingForUser
                    || update.phase == WorkflowPhase::Expansion)
                && !pilot_checks_verified(
                    &data,
                    project_id,
                    run_id,
                    &artifact.target_repository_id,
                    pilot_evidence,
                    update
                        .g2_setup
                        .as_ref()
                        .or(current.g2_setup.as_ref())
                        .ok_or(RunError::Conflict)?,
                )
                .map_err(|_| RunError::Storage)?
            {
                return Err(RunError::UnverifiedChecks);
            }
        }
        let target_repository_id = update.target_repository_id.as_deref().unwrap_or_default();
        if let Some(artifact) = read_gate_artifact::<ExpansionEvidenceArtifact>(
            &data,
            project_id,
            &update.gate_evidence,
            WorkflowGate::Expansion,
            "IMS-EXPANSION.json",
        )? {
            if artifact.version != 3
                || artifact.project_id != project_id.to_string()
                || !artifact_run_matches(&current, &artifact.run_id)
                || artifact.target_repository_id != target_repository_id
                || !artifact.valid()
                || g1_scope
                    .as_ref()
                    .is_none_or(|scope| artifact.planned_areas != scope.planned_areas)
                || update
                    .g2_setup
                    .as_ref()
                    .or(current.g2_setup.as_ref())
                    .is_none_or(|setup| {
                        artifact.areas.iter().any(|area| {
                            area.disposition == AreaDisposition::Completed
                                && !translation_languages_complete(
                                    &area.checks,
                                    &setup.language_ids,
                                )
                        })
                    })
                || (phase_rank(&update.phase) >= phase_rank(&WorkflowPhase::L0)
                    && !artifact.complete())
            {
                return Err(RunError::Conflict);
            }
            if phase_rank(&update.phase) >= phase_rank(&WorkflowPhase::L0)
                && !expansion_models_verified(&data, project_id, &current, &artifact)
                    .map_err(|_| RunError::Storage)?
            {
                return Err(RunError::UnverifiedModels);
            }
            if phase_rank(&update.phase) >= phase_rank(&WorkflowPhase::L0) {
                if !expansion_reviews_verified(
                    &data,
                    project_id,
                    canonical_uuid(&artifact.run_id).ok_or(RunError::Conflict)?,
                    target_repository_id,
                    &artifact,
                )
                .map_err(|_| RunError::Storage)?
                {
                    return Err(RunError::UnverifiedChecks);
                }
                for area in &artifact.areas {
                    if !recorded_tool_checks_match(
                        &data,
                        project_id,
                        canonical_uuid(&artifact.run_id).ok_or(RunError::Conflict)?,
                        target_repository_id,
                        WorkflowPhase::Expansion,
                        &area.checks,
                        CheckScopes {
                            requested_models: &[],
                            navigation_models: &[],
                            navigation_edges: &[],
                            coverage_register: &[],
                            compare_language: update
                                .g2_setup
                                .as_ref()
                                .or(current.g2_setup.as_ref())
                                .and_then(|setup| {
                                    translation_compare_language(&setup.language_ids)
                                }),
                            overview_reviews: &[],
                            area: Some(&area.name),
                            handoff_rows: &[],
                            allow_unresolved: false,
                        },
                    )
                    .map_err(|_| RunError::Storage)?
                    {
                        return Err(RunError::UnverifiedChecks);
                    }
                }
            }
        }
        if let Some(artifact) = read_gate_artifact::<L0EvidenceArtifact>(
            &data,
            project_id,
            &update.gate_evidence,
            WorkflowGate::L0,
            "L0-DELIVERY.json",
        )? {
            if artifact.version != 2
                || artifact.project_id != project_id.to_string()
                || !artifact_run_matches(&current, &artifact.run_id)
                || artifact.target_repository_id != target_repository_id
                || !artifact.valid()
            {
                return Err(RunError::Conflict);
            }
            let created = recorded_created_models(
                &data,
                project_id,
                canonical_uuid(&artifact.run_id).ok_or(RunError::Conflict)?,
                target_repository_id,
            )
            .map_err(|_| RunError::Storage)?;
            if !created.iter().any(|item| {
                item.phase == WorkflowPhase::L0
                    && item.tool == "create_process_map"
                    && item.verified
                    && item.model_id == artifact.model_id
            }) {
                return Err(RunError::UnverifiedModels);
            }
            let expansion = read_gate_artifact::<ExpansionEvidenceArtifact>(
                &data,
                project_id,
                &update.gate_evidence,
                WorkflowGate::Expansion,
                "IMS-EXPANSION.json",
            )?
            .ok_or(RunError::Conflict)?;
            let navigation_models = navigation_model_ids(
                &expansion,
                update
                    .pilot_evidence
                    .as_ref()
                    .or(current.pilot_evidence.as_ref()),
            );
            let review = artifact.review.as_ref().ok_or(RunError::Conflict)?;
            if !recorded_tool_checks_match(
                &data,
                project_id,
                canonical_uuid(&artifact.run_id).ok_or(RunError::Conflict)?,
                target_repository_id,
                WorkflowPhase::L0,
                [review, &artifact.navigation],
                CheckScopes {
                    requested_models: &[
                        ("review_process_model", vec![artifact.model_id.as_str()]),
                        ("get_navigation_tree", vec![artifact.model_id.as_str()]),
                    ],
                    navigation_models: &navigation_models,
                    navigation_edges: &navigation_area_edges(
                        &expansion,
                        update
                            .pilot_evidence
                            .as_ref()
                            .or(current.pilot_evidence.as_ref()),
                    ),
                    coverage_register: &[],
                    compare_language: None,
                    overview_reviews: &[(
                        artifact.model_id.as_str(),
                        navigation_models.clone(),
                        Some("threeBand"),
                    )],
                    area: None,
                    handoff_rows: &[],
                    allow_unresolved: false,
                },
            )
            .map_err(|_| RunError::Storage)?
            {
                return Err(RunError::UnverifiedChecks);
            }
        }
        let consolidation = read_gate_artifact::<ConsolidationEvidenceArtifact>(
            &data,
            project_id,
            &update.gate_evidence,
            WorkflowGate::Consolidation,
            "CONSOLIDATION.json",
        )?;
        let mut contract_rows = Vec::new();
        if let Some(artifact) = consolidation.as_ref() {
            let setup = update
                .g2_setup
                .as_ref()
                .or(current.g2_setup.as_ref())
                .ok_or(RunError::Conflict)?;
            let scope = g1_scope.as_ref().ok_or(RunError::Conflict)?;
            if artifact.project_id != project_id.to_string()
                || !artifact_run_matches(&current, &artifact.run_id)
                || artifact.target_repository_id != target_repository_id
                || !artifact.valid()
                || !translation_languages_complete(&artifact.checks, &setup.language_ids)
                || !artifact.process_models.iter().all(|item| {
                    scope
                        .process_register
                        .iter()
                        .any(|process| process.title == item.process_title)
                })
            {
                return Err(RunError::Conflict);
            }
            let handoff = read_handoff(&data, project_id, &update.gate_evidence)?;
            if !handoff.rows_match_register(&scope.process_register) {
                return Err(RunError::InvalidHandoff);
            }
            contract_rows = artifact
                .contract_models(&handoff)
                .ok_or(RunError::Conflict)?
                .into_iter()
                .map(|(business_object, producer, consumer)| {
                    (business_object, producer.to_owned(), consumer.to_owned())
                })
                .collect();
            let expansion = read_gate_artifact::<ExpansionEvidenceArtifact>(
                &data,
                project_id,
                &update.gate_evidence,
                WorkflowGate::Expansion,
                "IMS-EXPANSION.json",
            )?
            .ok_or(RunError::Conflict)?;
            let pilot = update
                .pilot_evidence
                .as_ref()
                .or(current.pilot_evidence.as_ref());
            let details = expansion
                .areas
                .iter()
                .flat_map(|area| area.detail_model_ids.iter())
                .chain(
                    pilot
                        .into_iter()
                        .flat_map(|pilot| pilot.detail_model_ids.iter()),
                )
                .map(String::as_str)
                .collect::<BTreeSet<_>>();
            if !artifact
                .process_models
                .iter()
                .all(|item| details.contains(item.model_id.as_str()))
            {
                return Err(RunError::UnverifiedModels);
            }
            let rows = contract_rows
                .iter()
                .map(|(business_object, producer, consumer)| {
                    (
                        business_object.clone(),
                        producer.as_str(),
                        consumer.as_str(),
                    )
                })
                .collect::<Vec<_>>();
            if !recorded_tool_checks_match(
                &data,
                project_id,
                canonical_uuid(&artifact.run_id).ok_or(RunError::Conflict)?,
                target_repository_id,
                WorkflowPhase::Consolidation,
                &artifact.checks,
                CheckScopes {
                    requested_models: &[],
                    navigation_models: &[],
                    navigation_edges: &[],
                    coverage_register: &[],
                    compare_language: translation_compare_language(&setup.language_ids),
                    overview_reviews: &[],
                    area: None,
                    handoff_rows: &rows,
                    allow_unresolved: false,
                },
            )
            .map_err(|_| RunError::Storage)?
            {
                return Err(RunError::UnverifiedChecks);
            }
        }
        let contract_refs = contract_rows
            .iter()
            .map(|(business_object, producer, consumer)| {
                (
                    business_object.clone(),
                    producer.as_str(),
                    consumer.as_str(),
                )
            })
            .collect::<Vec<_>>();
        if let Some(artifact) = read_gate_artifact::<Q4EvidenceArtifact>(
            &data,
            project_id,
            &update.gate_evidence,
            WorkflowGate::Q4,
            "Q4-VALIDATION.json",
        )? {
            if consolidation.is_none() {
                return Err(RunError::Conflict);
            }
            let scope = g1_scope
                .as_ref()
                .filter(|scope| scope.version == 2)
                .ok_or(RunError::LegacyG1Register)?;
            if artifact.version != 1
                || artifact.project_id != project_id.to_string()
                || !artifact_run_matches(&current, &artifact.run_id)
                || artifact.target_repository_id != target_repository_id
                || !artifact.valid()
                || update
                    .g2_setup
                    .as_ref()
                    .or(current.g2_setup.as_ref())
                    .is_none_or(|setup| {
                        !translation_languages_complete(&artifact.checks, &setup.language_ids)
                    })
            {
                return Err(RunError::Conflict);
            }
            let l0 = read_gate_artifact::<L0EvidenceArtifact>(
                &data,
                project_id,
                &update.gate_evidence,
                WorkflowGate::L0,
                "L0-DELIVERY.json",
            )?
            .ok_or(RunError::Conflict)?;
            let expansion = read_gate_artifact::<ExpansionEvidenceArtifact>(
                &data,
                project_id,
                &update.gate_evidence,
                WorkflowGate::Expansion,
                "IMS-EXPANSION.json",
            )?
            .ok_or(RunError::Conflict)?;
            if !recorded_tool_checks_match(
                &data,
                project_id,
                canonical_uuid(&artifact.run_id).ok_or(RunError::Conflict)?,
                target_repository_id,
                WorkflowPhase::Q4Q5,
                &artifact.checks,
                CheckScopes {
                    requested_models: &[
                        ("get_navigation_tree", vec![l0.model_id.as_str()]),
                        ("verify_process_coverage", vec![l0.model_id.as_str()]),
                    ],
                    navigation_models: &navigation_model_ids(
                        &expansion,
                        update
                            .pilot_evidence
                            .as_ref()
                            .or(current.pilot_evidence.as_ref()),
                    ),
                    navigation_edges: &navigation_area_edges(
                        &expansion,
                        update
                            .pilot_evidence
                            .as_ref()
                            .or(current.pilot_evidence.as_ref()),
                    ),
                    coverage_register: &scope.process_register,
                    compare_language: update
                        .g2_setup
                        .as_ref()
                        .or(current.g2_setup.as_ref())
                        .and_then(|setup| translation_compare_language(&setup.language_ids)),
                    overview_reviews: &[],
                    area: None,
                    handoff_rows: &contract_refs,
                    allow_unresolved: false,
                },
            )
            .map_err(|_| RunError::Storage)?
            {
                return Err(RunError::UnverifiedChecks);
            }
        }
        if let Some(artifact) = read_gate_artifact::<Q5EvidenceArtifact>(
            &data,
            project_id,
            &update.gate_evidence,
            WorkflowGate::Q5,
            "Q5-SOURCE-MAP.json",
        )? {
            let expansion = read_gate_artifact::<ExpansionEvidenceArtifact>(
                &data,
                project_id,
                &update.gate_evidence,
                WorkflowGate::Expansion,
                "IMS-EXPANSION.json",
            )?
            .ok_or(RunError::Conflict)?;
            let l0 = read_gate_artifact::<L0EvidenceArtifact>(
                &data,
                project_id,
                &update.gate_evidence,
                WorkflowGate::L0,
                "L0-DELIVERY.json",
            )?
            .ok_or(RunError::Conflict)?;
            let mut model_ids = navigation_model_ids(
                &expansion,
                update
                    .pilot_evidence
                    .as_ref()
                    .or(current.pilot_evidence.as_ref()),
            );
            model_ids.push(&l0.model_id);
            if artifact.version != 2
                || artifact.project_id != project_id.to_string()
                || !artifact_run_matches(&current, &artifact.run_id)
                || artifact.target_repository_id != target_repository_id
                || !artifact.valid_for(&current, &model_ids)
            {
                return Err(RunError::Conflict);
            }
        }
        if let Some(artifact) = read_gate_artifact::<DeliveryEvidenceArtifact>(
            &data,
            project_id,
            &update.gate_evidence,
            WorkflowGate::Delivery,
            "IMS-DELIVERY.json",
        )? && (artifact.version != 2
            || artifact.project_id != project_id.to_string()
            || !artifact_run_matches(&current, &artifact.run_id)
            || artifact.target_repository_id != target_repository_id
            || !artifact.valid(&update.gate_evidence))
        {
            return Err(RunError::Conflict);
        }
        disk::update(&data, project_id, run_id, update)
    })
    .await;
    match outcome {
        Ok(Ok(run)) => response(StatusCode::OK, json!(run)),
        Ok(Err(RunError::ProjectNotFound)) => run_error(RunError::ProjectNotFound),
        Ok(Err(RunError::RunNotFound)) => run_error(RunError::RunNotFound),
        Ok(Err(RunError::Conflict)) => response(
            StatusCode::CONFLICT,
            json!({"error": "Workflow checkpoint is stale or does not satisfy its gate"}),
        ),
        Ok(Err(error)) => run_error(error),
        Err(_) => run_error(RunError::Storage),
    }
}

/// Recipe 9.1/9.2 before a model is created: no model may already have the title
/// (a `find_models` after the latest write, whose query is part of the title, must
/// show none), and a new overview map needs `get_detail_process_scope` for each of
/// its detail models.
fn creation_precondition(
    data: &std::path::Path,
    project_id: Uuid,
    run: &RunRecord,
    repository_id: &str,
    name: &str,
    args: &serde_json::Map<String, serde_json::Value>,
) -> Result<(), String> {
    let creating = name == "create_process_model"
        || (matches!(name, "apply_model_proposal" | "create_process_map")
            && args.get("modelId").is_none_or(serde_json::Value::is_null));
    if !creating {
        return Ok(());
    }
    let title = args
        .get("title")
        .and_then(serde_json::Value::as_str)
        .or_else(|| args.get("proposal")?.get("title")?.as_str())
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .ok_or("A new model needs a title, so JAIne can check that no model already has it.")?;
    let context = ToolEventContext {
        project_id,
        run_id: canonical_uuid(&run.id).ok_or("invalid IMS run ID")?,
        repository_id: repository_id.to_owned(),
        phase: run.phase.clone(),
        requested_model_id: None,
        requested_language_id: None,
        compare_language_id: None,
        review_detail_model_ids: None,
        review_layout_mode: None,
        find_query: None,
        area: None,
        operation_id: None,
        event_kind: None,
        creation_attempt: false,
        verified_creation_operation_id: None,
        phase_write_snapshot: None,
        check_scope_complete: None,
    };
    let texts = projects::list_run_tool_event_texts(data, project_id, context.run_id)?;
    let events = server_tool_events(texts, &context)?;
    let last_write = events
        .iter()
        .filter(|event| event.operation_id.is_some())
        .map(|event| event.recorded_at_ms)
        .max()
        .unwrap_or(0);
    let wanted = title.to_lowercase();
    let models = events
        .iter()
        .rfind(|event| {
            event.tool == "find_models"
                && event.outcome == ToolCallOutcome::Succeeded
                && event.recorded_at_ms >= last_write
                && event
                    .find_query
                    .as_deref()
                    .is_some_and(|query| wanted.contains(&query.to_lowercase()))
        })
        .and_then(|event| serde_json::from_str::<serde_json::Value>(event.result.as_deref()?).ok())
        .and_then(|result| {
            result
                .get("models")
                .or_else(|| result.get("data")?.get("models"))?
                .as_array()
                .cloned()
        })
        .ok_or_else(|| {
            format!(
                "Before creating \"{title}\", call find_models with a query that is part of the title, after the latest write, so an existing model is repaired instead of duplicated."
            )
        })?;
    let same_title = |value: &serde_json::Value| {
        value
            .as_str()
            .or_else(|| value.get("title")?.as_str())
            .is_some_and(|other| other.trim().to_lowercase() == wanted)
    };
    if models.iter().any(|model| {
        same_title(&model["title"])
            || model["titles"]
                .as_object()
                .is_some_and(|titles| titles.values().any(same_title))
    }) {
        return Err(format!(
            "A model titled \"{title}\" already exists. Repair it instead of creating another one."
        ));
    }
    if name == "create_process_map" {
        let details = args
            .get("detailModelIds")
            .or_else(|| args.get("layout")?.get("coreDetailModelIds"))
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(serde_json::Value::as_str)
            .collect::<Vec<_>>();
        if let Some(missing) = details.iter().find(|id| {
            !events.iter().any(|event| {
                event.tool == "get_detail_process_scope"
                    && event.outcome == ToolCallOutcome::Succeeded
                    && event.requested_model_id.as_deref() == Some(**id)
            })
        }) {
            return Err(format!(
                "Read get_detail_process_scope for detail model {missing} before building an overview from it."
            ));
        }
    }
    Ok(())
}

pub(crate) fn model_tool_allowed(
    data: &std::path::Path,
    project_id: &str,
    repository_id: &str,
    name: &str,
    args: &serde_json::Map<String, serde_json::Value>,
) -> Result<bool, String> {
    let project_id = canonical_uuid(project_id).ok_or("invalid IMS project ID")?;
    if canonical_uuid(repository_id).is_none() {
        return Err("invalid repository ID".into());
    }
    project_error(projects::lookup(data, project_id)).map_err(|_| "IMS project unavailable")?;
    let latest = disk::latest(data, project_id).map_err(|_| "IMS run state unavailable")?;
    if let Some(run) = &latest
        && prior_unresolved_writes(data, project_id, run, repository_id)?
    {
        return Err(
            "An earlier run has an unresolved write in this repository. Do not retry; inspect the repository and record a recovery decision before continuing."
                .into(),
        );
    }
    if run_allows_model_writes(latest.as_ref(), repository_id) {
        let run = latest.as_ref().ok_or("IMS run state unavailable")?;
        let relock = name == "lock_write_repository";
        if relock
            && !(args.len() == 1
                && args.get("repositoryId").and_then(serde_json::Value::as_str)
                    == Some(repository_id))
        {
            return Ok(false);
        }
        if !relock && !stage_model_tool_allowed(&run.phase, name) {
            return Ok(false);
        }
        let scope = read_g1_scope(data, project_id, run, &run.gate_evidence).map_err(
            |_| "A structured, approved G1 design is required; restart at G1 and review it",
        )?;
        if run.phase == WorkflowPhase::Expansion
            && !relock
            && !tool_event_context(data, &project_id.to_string(), repository_id)?
                .and_then(|context| context.area)
                .is_some_and(|area| scope.planned_areas.contains(&area))
        {
            return Err(
                "Choose the active Expansion area in the workspace before writing; every Expansion write is recorded for that area."
                    .into(),
            );
        }
        if !current_handoff_matches(data, project_id, run)? {
            return Err(
                "The handoff does not match the approved design, repository or G2 setup".into(),
            );
        }
        if run
            .pilot_evidence
            .as_ref()
            .is_some_and(|pilot| pilot.pilot_area != scope.pilot_area)
        {
            return Err("The pilot area does not match the approved G1 design".into());
        }
        let stage_evidence_matches = match run.phase {
            WorkflowPhase::Pilot | WorkflowPhase::Expansion => true,
            WorkflowPhase::L0 => expansion_artifact_matches(data, project_id, run)?,
            WorkflowPhase::Consolidation => {
                expansion_artifact_matches(data, project_id, run)?
                    && run.gate_evidence.iter().any(|evidence| {
                        evidence.gate == WorkflowGate::L0
                            && evidence.artifact_name == "L0-DELIVERY.json"
                    })
                    && (name != "link_document"
                        || args
                            .get("documentRootKey")
                            .and_then(serde_json::Value::as_str)
                            == run
                                .g2_setup
                                .as_ref()
                                .map(|setup| setup.document_root_key.as_str()))
            }
            _ => false,
        };
        let allowed = g2_artifact_matches(data, project_id, run)?
            && (run.phase == WorkflowPhase::Pilot
                || pilot_artifact_matches(data, project_id, run)?)
            && stage_evidence_matches;
        if allowed {
            creation_precondition(data, project_id, run, repository_id, name, args)?;
        }
        return Ok(allowed);
    }
    if g2_tool_allowed(latest.as_ref(), repository_id, name, args) {
        let run = latest.as_ref().ok_or("IMS run state unavailable")?;
        read_g1_scope(data, project_id, run, &run.gate_evidence).map_err(
            |_| "A structured, approved G1 design is required; restart at G1 and review it",
        )?;
        if !current_handoff_matches(data, project_id, run)? {
            return Err(
                "The handoff does not match the approved design, repository or G2 setup".into(),
            );
        }
        return Ok(true);
    }
    Ok(false)
}

fn current_handoff_matches(
    data: &std::path::Path,
    project_id: Uuid,
    run: &RunRecord,
) -> Result<bool, String> {
    let handoff = read_handoff(data, project_id, &run.gate_evidence)
        .map_err(|_| "A reviewed, run-bound handoff is required")?;
    Ok(handoff.valid_for(
        project_id,
        run,
        &run.gate_evidence,
        run.target_repository_id.as_deref(),
        run.g2_setup.as_ref(),
    ))
}

fn prior_unresolved_writes(
    data: &std::path::Path,
    project_id: Uuid,
    current: &RunRecord,
    repository_id: &str,
) -> Result<bool, String> {
    let mut cursor = None;
    let mut unresolved = Vec::new();
    let mut decisions = Vec::new();
    loop {
        let page = disk::list(data, project_id, cursor.as_deref(), MAX_RUN_PAGE)
            .map_err(|_| "IMS run history unavailable")?;
        for summary in page.runs {
            if summary.target_repository_id.as_deref() != Some(repository_id) {
                continue;
            }
            let context = ToolEventContext {
                project_id,
                run_id: canonical_uuid(&summary.id).ok_or("invalid IMS run ID")?,
                repository_id: repository_id.to_owned(),
                phase: summary.phase,
                requested_model_id: None,
                requested_language_id: None,
                compare_language_id: None,
                review_detail_model_ids: None,
                review_layout_mode: None,
                find_query: None,
                area: None,
                operation_id: None,
                event_kind: None,
                creation_attempt: false,
                verified_creation_operation_id: None,
                phase_write_snapshot: None,
                check_scope_complete: None,
            };
            let events = server_tool_events(
                projects::list_run_tool_event_texts(data, project_id, context.run_id)?,
                &context,
            )?;
            if summary.id != current.id && model_write_state(&events)?.0 {
                unresolved.push((
                    summary.id.clone(),
                    summary.revision,
                    write_snapshot(&events),
                ));
            }
            for event in events.iter().filter(|event| event.version == 6) {
                let decision = serde_json::from_str::<RecoveryDecision>(
                    event.result.as_deref().ok_or("recovery decision missing")?,
                )
                .map_err(|_| "invalid recovery decision")?;
                decisions.push(decision);
            }
        }
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    Ok(unresolved.iter().any(|(id, revision, snapshot)| {
        !decisions.iter().any(|decision| {
            decision.source_run_id == *id
                && decision.source_revision == *revision
                && decision.source_write_snapshot == *snapshot
        })
    }))
}

fn run_allows_model_writes(run: Option<&RunRecord>, repository_id: &str) -> bool {
    run.is_some_and(|run| {
        run.target_repository_id.as_deref() == Some(repository_id)
            && run.status == WorkflowStatus::InProgress
            && g1_decision_matches_evidence(&run.decisions, &run.gate_evidence)
            && latest_decision(&run.decisions, WorkflowGate::G2).is_some_and(|decision| {
                decision.actor == DecisionActor::Consultant
                    && decision.outcome == DecisionOutcome::Accepted
            })
            && run
                .g2_setup
                .as_ref()
                .is_some_and(|setup| setup.complete_for(repository_id))
            && run.gate_evidence.iter().any(|evidence| {
                evidence.gate == WorkflowGate::G2 && evidence.artifact_name == "G2-REPOSITORY.json"
            })
            && (run.phase == WorkflowPhase::Pilot
                || (latest_decision(&run.decisions, WorkflowGate::G3).is_some_and(|decision| {
                    decision.actor == DecisionActor::BusinessSpecialist
                        && decision.outcome == DecisionOutcome::Accepted
                }) && run
                    .pilot_evidence
                    .as_ref()
                    .is_some_and(PilotEvidence::complete)
                    && run.gate_evidence.iter().any(|evidence| {
                        evidence.gate == WorkflowGate::G3
                            && evidence.artifact_name == "PILOT-DELIVERY.json"
                    })))
            && matches!(
                run.phase,
                WorkflowPhase::Pilot
                    | WorkflowPhase::Expansion
                    | WorkflowPhase::L0
                    | WorkflowPhase::Consolidation
            )
    })
}

const DETAIL_MODEL_WRITE_TOOLS: &[&str] = &[
    "add_process_step",
    "apply_model_proposal",
    "confirm_translations",
    "create_process_model",
    "link_breakdown",
    "link_document",
    "reuse_symbol",
    "set_activity_controls",
    "set_activity_performer",
    "set_activity_used_by",
    "set_step_io",
    "update_model_description",
    "update_symbol_description",
    "update_titles",
];

const PROCESS_MAP_WRITE_TOOLS: &[&str] = &[
    "create_canvas_edge",
    "create_process_map",
    "move_canvas_vertices",
    "place_in_swimlane",
    "retarget_vertex_symbol",
    "update_canvas_edges",
    "update_swimlane_settings",
];

#[cfg(test)]
pub(crate) fn pilot_model_write_tools() -> impl Iterator<Item = &'static str> {
    DETAIL_MODEL_WRITE_TOOLS
        .iter()
        .chain(PROCESS_MAP_WRITE_TOOLS)
        .copied()
}

fn stage_model_tool_allowed(phase: &WorkflowPhase, name: &str) -> bool {
    match phase {
        WorkflowPhase::Pilot | WorkflowPhase::Expansion => {
            DETAIL_MODEL_WRITE_TOOLS.contains(&name) || PROCESS_MAP_WRITE_TOOLS.contains(&name)
        }
        WorkflowPhase::L0 => {
            matches!(
                name,
                "confirm_translations"
                    | "create_process_map"
                    | "link_breakdown"
                    | "reuse_symbol"
                    | "update_model_description"
                    | "update_symbol_description"
                    | "update_titles"
            ) || PROCESS_MAP_WRITE_TOOLS.contains(&name)
        }
        // Template phase 6: fix symbols, translations, documents and descriptions;
        // no new models, maps or links between models.
        WorkflowPhase::Consolidation => matches!(
            name,
            "retarget_vertex_symbol"
                | "reuse_symbol"
                | "update_titles"
                | "confirm_translations"
                | "link_document"
                | "update_symbol_description"
                | "update_model_description"
                | "move_canvas_vertices"
                | "update_canvas_edges"
        ),
        _ => false,
    }
}

fn expansion_artifact_matches(
    data: &std::path::Path,
    project_id: Uuid,
    run: &RunRecord,
) -> Result<bool, String> {
    let Some(artifact) = read_gate_artifact::<ExpansionEvidenceArtifact>(
        data,
        project_id,
        &run.gate_evidence,
        WorkflowGate::Expansion,
        "IMS-EXPANSION.json",
    )
    .map_err(|_| "IMS expansion evidence unavailable")?
    else {
        return Ok(false);
    };
    let scope = read_g1_scope(data, project_id, run, &run.gate_evidence)
        .map_err(|_| "G1 design scope unavailable")?;
    let matches = artifact.version == 3
        && artifact.project_id == run.project_id
        && artifact_run_matches(run, &artifact.run_id)
        && artifact.target_repository_id == run.target_repository_id.as_deref().unwrap_or_default()
        && artifact.complete()
        && artifact.planned_areas == scope.planned_areas
        && run.g2_setup.as_ref().is_some_and(|setup| {
            artifact.areas.iter().all(|area| {
                area.disposition != AreaDisposition::Completed
                    || translation_languages_complete(&area.checks, &setup.language_ids)
            })
        });
    if !matches {
        return Ok(false);
    }
    let source_run_id = canonical_uuid(&artifact.run_id).ok_or("invalid expansion run ID")?;
    for area in &artifact.areas {
        if !recorded_tool_checks_match(
            data,
            project_id,
            source_run_id,
            &artifact.target_repository_id,
            WorkflowPhase::Expansion,
            &area.checks,
            CheckScopes {
                requested_models: &[],
                navigation_models: &[],
                navigation_edges: &[],
                coverage_register: &[],
                compare_language: run
                    .g2_setup
                    .as_ref()
                    .and_then(|setup| translation_compare_language(&setup.language_ids)),
                overview_reviews: &[],
                area: Some(&area.name),
                handoff_rows: &[],
                allow_unresolved: false,
            },
        )? {
            return Ok(false);
        }
    }
    Ok(expansion_reviews_verified(
        data,
        project_id,
        source_run_id,
        &artifact.target_repository_id,
        &artifact,
    )? && expansion_models_verified(data, project_id, run, &artifact)?)
}

fn g2_artifact_matches(
    data: &std::path::Path,
    project_id: Uuid,
    run: &RunRecord,
) -> Result<bool, String> {
    let Some(evidence) = run
        .gate_evidence
        .iter()
        .rev()
        .find(|evidence| evidence.gate == WorkflowGate::G2)
    else {
        return Ok(false);
    };
    if evidence.artifact_name != "G2-REPOSITORY.json" {
        return Ok(false);
    }
    let Some(text) = projects::artifact_revision_text(
        data,
        project_id,
        &evidence.artifact_name,
        &evidence.artifact_revision,
    )?
    else {
        return Ok(false);
    };
    let Ok(artifact) = serde_json::from_str::<G2EvidenceArtifact>(&text) else {
        return Ok(false);
    };
    Ok(artifact.version == 1
        && artifact.project_id == run.project_id
        && artifact_run_matches(run, &artifact.run_id)
        && artifact.target_repository_id == run.target_repository_id.as_deref().unwrap_or_default()
        && run.g2_setup.as_ref() == Some(&artifact.setup))
}

fn pilot_artifact_matches(
    data: &std::path::Path,
    project_id: Uuid,
    run: &RunRecord,
) -> Result<bool, String> {
    let Some(evidence) = run
        .gate_evidence
        .iter()
        .rev()
        .find(|evidence| evidence.gate == WorkflowGate::G3)
    else {
        return Ok(false);
    };
    if evidence.artifact_name != "PILOT-DELIVERY.json" {
        return Ok(false);
    }
    let Some(text) = projects::artifact_revision_text(
        data,
        project_id,
        &evidence.artifact_name,
        &evidence.artifact_revision,
    )?
    else {
        return Ok(false);
    };
    let Ok(artifact) = serde_json::from_str::<PilotEvidenceArtifact>(&text) else {
        return Ok(false);
    };
    let matches = artifact.version == 2
        && artifact.project_id == run.project_id
        && artifact_run_matches(run, &artifact.run_id)
        && artifact.target_repository_id == run.target_repository_id.as_deref().unwrap_or_default()
        && run.pilot_evidence.as_ref() == Some(&artifact.evidence);
    if !matches {
        return Ok(false);
    }
    let Some(business_index) = run.decisions.iter().rposition(|decision| {
        decision.gate == WorkflowGate::G3
            && decision.actor == DecisionActor::BusinessSpecialist
            && decision.outcome == DecisionOutcome::Accepted
    }) else {
        return Ok(false);
    };
    let Some(consultant) = run.decisions[..business_index]
        .iter()
        .rev()
        .find(|decision| {
            decision.gate == WorkflowGate::G3 && decision.actor == DecisionActor::Consultant
        })
    else {
        return Ok(false);
    };
    let Some(revision) = consultant.artifact_revision.as_deref() else {
        return Ok(false);
    };
    if consultant.outcome != DecisionOutcome::Accepted
        || !run.gate_evidence.iter().any(|evidence| {
            evidence.gate == WorkflowGate::G3
                && evidence.artifact_name == "PILOT-DELIVERY.json"
                && evidence.artifact_revision == revision
        })
    {
        return Ok(false);
    }
    let Some(consultant_text) =
        projects::artifact_revision_text(data, project_id, "PILOT-DELIVERY.json", revision)?
    else {
        return Ok(false);
    };
    let Ok(reviewed) = serde_json::from_str::<PilotEvidenceArtifact>(&consultant_text) else {
        return Ok(false);
    };
    if reviewed.version != 2
        || reviewed.project_id != artifact.project_id
        || reviewed.run_id != artifact.run_id
        || reviewed.target_repository_id != artifact.target_repository_id
        || !same_pilot_review_basis(&reviewed.evidence, &artifact.evidence)
    {
        return Ok(false);
    }
    let source_run_id = canonical_uuid(&artifact.run_id).ok_or("invalid pilot evidence run ID")?;
    let Some(setup) = run.g2_setup.as_ref() else {
        return Ok(false);
    };
    Ok(pilot_models_verified(
        data,
        project_id,
        source_run_id,
        &artifact.target_repository_id,
        &artifact.evidence,
    )? && pilot_checks_verified(
        data,
        project_id,
        source_run_id,
        &artifact.target_repository_id,
        &artifact.evidence,
        setup,
    )?)
}

fn g2_tool_allowed(
    run: Option<&RunRecord>,
    repository_id: &str,
    name: &str,
    args: &serde_json::Map<String, serde_json::Value>,
) -> bool {
    let Some(run) = run.filter(|run| {
        run.target_repository_id.as_deref() == Some(repository_id)
            && run.status == WorkflowStatus::InProgress
            && run.phase == WorkflowPhase::G2
            && g1_decision_matches_evidence(&run.decisions, &run.gate_evidence)
    }) else {
        return false;
    };
    let Some(setup) = run.g2_setup.as_ref() else {
        return false;
    };
    if !setup.valid() || !setup.repository_confirmed || !setup.empty_repository_confirmed {
        return false;
    }
    let scope_matches = setup.write_scope_repository_id.as_deref() == Some(repository_id);
    let exact_keys = |required: &[&str], optional: &[&str]| {
        required.iter().all(|key| args.contains_key(*key))
            && args
                .keys()
                .all(|key| required.contains(&key.as_str()) || optional.contains(&key.as_str()))
    };
    let repo_matches =
        args.get("repositoryId").and_then(serde_json::Value::as_str) == Some(repository_id);
    match name {
        "create_document_root" => {
            repo_matches
                && setup.write_scope_locked
                && scope_matches
                && exact_keys(&["repositoryId", "key", "value"], &[])
                && args.get("key").and_then(serde_json::Value::as_str)
                    == Some(setup.document_root_key.as_str())
                && args.get("value").and_then(serde_json::Value::as_str)
                    == Some(setup.document_root_value.as_str())
        }
        "lock_write_repository" => {
            repo_matches && scope_matches && exact_keys(&["repositoryId"], &[])
        }
        "create_document_type" | "create_description_type" => {
            let title = args.get("title").and_then(serde_json::Value::as_str);
            repo_matches
                && setup.write_scope_locked
                && scope_matches
                && exact_keys(&["repositoryId", "languageId", "title"], &[])
                && args.get("languageId").and_then(serde_json::Value::as_str)
                    == setup.language_ids.first().map(String::as_str)
                && title.is_some_and(|title| {
                    !title.trim().is_empty()
                        && title.trim() == title
                        && title.len() <= 160
                        && !title.chars().any(char::is_control)
                })
        }
        "link_document" => {
            let expected_path = format!("jaine-g2-smoke-{}.md", run.id);
            let expected_title = format!("JAIne G2 Smoke {}", run.id);
            let expected_titles = setup
                .language_ids
                .iter()
                .map(|language| {
                    (
                        language.clone(),
                        serde_json::Value::String(expected_title.clone()),
                    )
                })
                .collect::<serde_json::Map<_, _>>();
            let titles_match =
                args.get("titles").and_then(serde_json::Value::as_object) == Some(&expected_titles);
            repo_matches
                && setup.write_scope_locked
                && scope_matches
                && setup.smoke_symbol_id.as_deref().is_some_and(|symbol_id| {
                    args.get("symbolId").and_then(serde_json::Value::as_str) == Some(symbol_id)
                })
                && exact_keys(
                    &[
                        "repositoryId",
                        "symbolId",
                        "documentRootKey",
                        "relativePath",
                        "titles",
                    ],
                    &["type"],
                )
                && args
                    .get("documentRootKey")
                    .and_then(serde_json::Value::as_str)
                    == Some(setup.document_root_key.as_str())
                && args.get("relativePath").and_then(serde_json::Value::as_str)
                    == Some(expected_path.as_str())
                && titles_match
                && args
                    .get("type")
                    .is_none_or(|value| value.as_str() == Some("file"))
        }
        _ => false,
    }
}

mod disk {
    use super::*;
    use crate::platform::private_fs::{
        FileLock, LockMode, create_new_private, create_parents, existing_private_dir,
        file_identity, is_private_file, link_count, lock_exclusive, open_private, private_dir,
        rename_replace, sync_dir,
    };
    use std::{
        fs::{self, File},
        io::{Read, Write},
        path::{Path, PathBuf},
    };

    const MAX_RUN_BYTES: u64 = 64 * 1024;
    const MAX_RUNS_PER_PROJECT: usize = 1000;

    struct Store {
        dir: PathBuf,
        _lock: FileLock,
    }

    impl Store {
        fn open(data: &Path, project_id: Uuid, create: bool) -> Result<Option<Self>, RunError> {
            let root = data.join("ims-workflows");
            let dir = root.join(project_id.to_string());
            if create {
                create_parents(data.parent().ok_or(RunError::Storage)?)
                    .map_err(|_| RunError::Storage)?;
                private_dir(data).map_err(|_| RunError::Storage)?;
                private_dir(&root).map_err(|_| RunError::Storage)?;
                private_dir(&dir).map_err(|_| RunError::Storage)?;
            } else {
                for path in [data, root.as_path(), dir.as_path()] {
                    if !checked_private_dir(path)? {
                        return Ok(None);
                    }
                }
            }
            let lock = open_private(&dir.join("lock"), create).map_err(|_| RunError::Storage)?;
            let lock = lock_exclusive(lock, LockMode::Wait).map_err(|_| RunError::Storage)?;
            let store = Self { dir, _lock: lock };
            store.recover(project_id)?;
            Ok(Some(store))
        }

        fn recover(&self, project_id: Uuid) -> Result<(), RunError> {
            for entry in fs::read_dir(&self.dir).map_err(|_| RunError::Storage)? {
                let entry = entry.map_err(|_| RunError::Storage)?;
                let name = entry.file_name();
                let name = name.to_str().ok_or(RunError::Corrupt)?;
                if name == "lock" {
                    continue;
                }
                if let Some(raw_id) = name.strip_prefix('.').and_then(|s| s.strip_suffix(".new")) {
                    let Some(run_id) = canonical_uuid(raw_id) else {
                        return Err(RunError::Corrupt);
                    };
                    recover_temporary(&entry.path(), &self.dir.join(format!("{run_id}.json")))?;
                } else if let Some(raw_id) = name.strip_suffix(".json") {
                    let Some(run_id) = canonical_uuid(raw_id) else {
                        return Err(RunError::Corrupt);
                    };
                    read_run(&self.dir, project_id, run_id)?.ok_or(RunError::Corrupt)?;
                } else {
                    return Err(RunError::Corrupt);
                }
            }
            sync_dir(&self.dir).map_err(|_| RunError::Storage)
        }
    }

    fn checked_private_dir(path: &Path) -> Result<bool, RunError> {
        existing_private_dir(path).map_err(|_| RunError::Storage)
    }

    /// Opens a run file for recovery. A link count of 1 or 2 is expected because publication
    /// hard-links the temporary file; a file with one link must be private. The caller checks
    /// the privacy of a two-link file after the extra link is gone.
    fn recovery_file(path: &Path) -> Result<(File, u64), RunError> {
        if !fs::symlink_metadata(path)
            .map_err(|_| RunError::Storage)?
            .is_file()
        {
            return Err(RunError::Storage);
        }
        let file = File::open(path).map_err(|_| RunError::Storage)?;
        let links = link_count(&file).map_err(|_| RunError::Storage)?;
        if !(1..=2).contains(&links) || (links == 1 && !is_private_file(&file)) {
            return Err(RunError::Storage);
        }
        Ok((file, links))
    }

    fn recover_temporary(path: &Path, target: &Path) -> Result<(), RunError> {
        let (mut file, links) = recovery_file(path)?;
        if links == 2 {
            let (target_file, target_links) = recovery_file(target)?;
            if target_links != 2
                || file_identity(&target_file).map_err(|_| RunError::Storage)?
                    != file_identity(&file).map_err(|_| RunError::Storage)?
            {
                return Err(RunError::Storage);
            }
            let mut bytes = Vec::new();
            Read::by_ref(&mut file)
                .take(MAX_RUN_BYTES + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| RunError::Storage)?;
            if bytes.len() as u64 > MAX_RUN_BYTES {
                return Err(RunError::Corrupt);
            }
            serde_json::from_slice::<RunRecord>(&bytes).map_err(|_| RunError::Corrupt)?;
        }
        drop(file);
        fs::remove_file(path).map_err(|_| RunError::Storage)?;
        if links == 2 {
            // Now that the file has one link again the full privacy check applies.
            open_private(target, false).map_err(|_| RunError::Storage)?;
        }
        sync_dir(path.parent().ok_or(RunError::Storage)?).map_err(|_| RunError::Storage)
    }

    fn read_run(dir: &Path, project_id: Uuid, run_id: Uuid) -> Result<Option<RunRecord>, RunError> {
        let path = dir.join(format!("{run_id}.json"));
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(RunError::Storage),
            Ok(_) => {}
        }
        let mut file = open_private(&path, false).map_err(|_| RunError::Storage)?;
        if file.metadata().map_err(|_| RunError::Storage)?.len() > MAX_RUN_BYTES {
            return Err(RunError::Corrupt);
        }
        let mut bytes = Vec::new();
        Read::by_ref(&mut file)
            .take(MAX_RUN_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| RunError::Storage)?;
        if bytes.len() as u64 > MAX_RUN_BYTES {
            return Err(RunError::Corrupt);
        }
        let run: RunRecord = serde_json::from_slice(&bytes).map_err(|_| RunError::Corrupt)?;
        if !run.valid(project_id, run_id) {
            return Err(RunError::Corrupt);
        }
        Ok(Some(run))
    }

    pub(super) fn create(
        data: &Path,
        project_id: Uuid,
        run: RunRecord,
    ) -> Result<(RunRecord, bool), RunError> {
        let store = Store::open(data, project_id, true)?.ok_or(RunError::Storage)?;
        if let Some(existing) = read_run(
            &store.dir,
            project_id,
            Uuid::parse_str(&run.id).map_err(|_| RunError::Storage)?,
        )? {
            return if existing.same_request(&run) {
                Ok((existing, false))
            } else {
                Err(RunError::Conflict)
            };
        }
        let mut run_count = 0;
        for entry in fs::read_dir(&store.dir).map_err(|_| RunError::Storage)? {
            let entry = entry.map_err(|_| RunError::Storage)?;
            if entry.file_name() != "lock" {
                run_count += 1;
            }
        }
        if run_count >= MAX_RUNS_PER_PROJECT {
            return Err(RunError::Limit);
        }
        let bytes = serde_json::to_vec(&run).map_err(|_| RunError::Storage)?;
        if bytes.len() as u64 > MAX_RUN_BYTES {
            return Err(RunError::Limit);
        }
        let run_id = Uuid::parse_str(&run.id).map_err(|_| RunError::Storage)?;
        let temporary = store.dir.join(format!(".{run_id}.new"));
        let target = store.dir.join(format!("{run_id}.json"));
        let mut file = create_new_private(&temporary).map_err(|_| RunError::Storage)?;
        file.write_all(&bytes)
            .and_then(|_| file.sync_all())
            .map_err(|_| RunError::Storage)?;
        fs::hard_link(&temporary, &target).map_err(|_| RunError::Storage)?;
        fs::remove_file(&temporary).map_err(|_| RunError::Storage)?;
        sync_dir(&store.dir).map_err(|_| RunError::Storage)?;
        Ok((run, true))
    }

    pub(super) fn update(
        data: &Path,
        project_id: Uuid,
        run_id: Uuid,
        update: CheckpointUpdate,
    ) -> Result<RunRecord, RunError> {
        let Some(store) = Store::open(data, project_id, false)? else {
            return Err(RunError::RunNotFound);
        };
        let current = read_run(&store.dir, project_id, run_id)?.ok_or(RunError::RunNotFound)?;
        let updated = current.with_checkpoint(update)?;
        let bytes = serde_json::to_vec(&updated).map_err(|_| RunError::Storage)?;
        if bytes.len() as u64 > MAX_RUN_BYTES {
            return Err(RunError::Limit);
        }
        let temporary = store.dir.join(format!(".{run_id}.new"));
        let target = store.dir.join(format!("{run_id}.json"));
        let mut file = create_new_private(&temporary).map_err(|_| RunError::Storage)?;
        file.write_all(&bytes)
            .and_then(|_| file.sync_all())
            .map_err(|_| RunError::Storage)?;
        rename_replace(&temporary, &target).map_err(|_| RunError::Storage)?;
        sync_dir(&store.dir).map_err(|_| RunError::Storage)?;
        Ok(updated)
    }

    pub(super) fn list(
        data: &Path,
        project_id: Uuid,
        after: Option<&str>,
        limit: usize,
    ) -> Result<RunPage, RunError> {
        let Some(store) = Store::open(data, project_id, false)? else {
            return Ok(RunPage {
                runs: Vec::new(),
                next_cursor: None,
            });
        };
        let mut ids = BTreeSet::new();
        for entry in fs::read_dir(&store.dir).map_err(|_| RunError::Storage)? {
            let entry = entry.map_err(|_| RunError::Storage)?;
            let name = entry.file_name();
            let name = name.to_str().ok_or(RunError::Corrupt)?;
            if name == "lock" {
                continue;
            }
            let Some(raw_id) = name.strip_suffix(".json") else {
                return Err(RunError::Corrupt);
            };
            let Some(id) = canonical_uuid(raw_id) else {
                return Err(RunError::Corrupt);
            };
            if after.is_none_or(|cursor| id.to_string().as_str() > cursor) {
                ids.insert(id);
                if ids.len() > limit + 1 {
                    ids.pop_last();
                }
            }
        }
        let more = ids.len() > limit;
        if more {
            ids.pop_last();
        }
        let mut runs = Vec::with_capacity(ids.len());
        for id in ids {
            let run = read_run(&store.dir, project_id, id)?.ok_or(RunError::Corrupt)?;
            runs.push(run.summary());
        }
        let next_cursor = if more {
            runs.last().map(|run| run.id.clone())
        } else {
            None
        };
        Ok(RunPage { runs, next_cursor })
    }

    pub(super) fn get(
        data: &Path,
        project_id: Uuid,
        run_id: Uuid,
    ) -> Result<Option<RunRecord>, RunError> {
        let Some(store) = Store::open(data, project_id, false)? else {
            return Ok(None);
        };
        read_run(&store.dir, project_id, run_id)
    }

    pub(super) fn latest(data: &Path, project_id: Uuid) -> Result<Option<RunRecord>, RunError> {
        let Some(store) = Store::open(data, project_id, false)? else {
            return Ok(None);
        };
        let mut latest: Option<RunRecord> = None;
        for entry in fs::read_dir(&store.dir).map_err(|_| RunError::Storage)? {
            let entry = entry.map_err(|_| RunError::Storage)?;
            let name = entry.file_name();
            let name = name.to_str().ok_or(RunError::Corrupt)?;
            if name == "lock" {
                continue;
            }
            let Some(raw_id) = name.strip_suffix(".json") else {
                return Err(RunError::Corrupt);
            };
            let Some(run_id) = canonical_uuid(raw_id) else {
                return Err(RunError::Corrupt);
            };
            let run = read_run(&store.dir, project_id, run_id)?.ok_or(RunError::Corrupt)?;
            if latest.as_ref().is_none_or(|current| {
                (run.created_at_ms, &run.id) > (current.created_at_ms, &current.id)
            }) {
                latest = Some(run);
            }
        }
        Ok(latest)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{fs, path::PathBuf};

        #[test]
        fn g1_register_requires_baseline_sources_unique_titles_and_pilot() {
            let run = run(WorkflowPhase::G1, WorkflowStatus::InProgress, false);
            let project_id = Uuid::parse_str(&run.project_id).unwrap();
            let design = |register: serde_json::Value| {
                format!(
                    "<!-- IMS-G1-SCOPE\n{}\n-->\nA sufficiently long reviewed design narrative for this test.",
                    json!({"version": 2, "projectId": run.project_id, "runId": run.id,
                        "pilotArea": "Support", "pilotProcess": "Handle requests",
                        "plannedAreas": ["Support"], "processRegister": register})
                )
            };
            let entry = json!({"title": "Handle requests", "sourceId": run.plan.source_id});
            for (register, expected) in [
                (json!([entry]), true),
                (json!([]), false),
                (
                    json!([{"title":"Handle requests","sourceId":Uuid::new_v4().to_string()}]),
                    false,
                ),
                (
                    json!([{"title":"Other","sourceId":run.plan.source_id}]),
                    false,
                ),
                (
                    json!([entry, {"title":"HANDLE REQUESTS","sourceId":run.plan.source_id}]),
                    false,
                ),
            ] {
                assert_eq!(
                    g1_scope_from_design(&design(register))
                        .unwrap()
                        .valid_for(project_id, &run),
                    expected
                );
            }
        }

        #[test]
        fn handoff_contract_rows_name_register_processes_and_need_verified_coverage() {
            let register = ["Handle requests", "Resolve issue"]
                .into_iter()
                .map(|title| G1Process {
                    title: title.into(),
                    source_id: Uuid::new_v4().to_string(),
                })
                .collect::<Vec<_>>();
            let handoff = |rows: serde_json::Value| -> HandoffArtifact {
                serde_json::from_value(json!({
                    "version": 3, "projectId": Uuid::new_v4().to_string(),
                    "runId": Uuid::new_v4().to_string(),
                    "targetRepositoryId": Uuid::new_v4().to_string(),
                    "g1DesignRevision": Uuid::new_v4().to_string(),
                    "handoffContract": "Reviewed contract for the shared objects.",
                    "contractRows": rows, "reviewed": true,
                    "setup": {"repositoryConfirmed": true, "emptyRepositoryConfirmed": true,
                        "languageIds": [Uuid::new_v4().to_string()], "documentRootKey": "docs",
                        "documentRootValue": "https://example.test/", "smokeSymbolId": null,
                        "smokeLinkVerified": false, "allLanguagesVerified": false,
                        "fixtureRemoved": false, "writeScopeLocked": false,
                        "writeScopeRepositoryId": null},
                }))
                .unwrap()
            };
            let row = |object: &str, producer: &str, consumer: &str| {
                json!({"businessObject": object, "producerProcess": producer,
                    "consumerProcess": consumer})
            };
            let valid = handoff(json!([row("Request", "Handle requests", "Resolve issue")]));
            assert!(valid.rows_match_register(&register));
            for rows in [
                json!([]),
                json!([row("Request", "Handle requests", "Unknown")]),
                json!([row("Request", "Handle requests", "Handle requests")]),
                json!([
                    row("Request", "Handle requests", "Resolve issue"),
                    row("REQUEST", "Handle requests", "Resolve issue")
                ]),
            ] {
                assert!(!handoff(rows).rows_match_register(&register));
            }
            // A run without handovers is saved as version 2 with no rows, and that is complete.
            let mut none = handoff(json!([]));
            none.version = 2;
            assert!(none.rows_match_register(&register));
            none.version = 3;
            assert!(!none.rows_match_register(&register));

            let (producer, consumer) = (Uuid::new_v4().to_string(), Uuid::new_v4().to_string());
            let rows = vec![("request".to_owned(), producer.as_str(), consumer.as_str())];
            let mut event: ModelToolEvent = serde_json::from_value(json!({
                "version": 2, "eventId": Uuid::new_v4().to_string(),
                "projectId": Uuid::new_v4().to_string(), "runId": Uuid::new_v4().to_string(),
                "repositoryId": Uuid::new_v4().to_string(), "phase": "consolidation",
                "tool": "verify_handoffs", "outcome": "succeeded", "recordedAtMs": 1,
                "approvalId": null, "result": null, "resultOmitted": null
            }))
            .unwrap();
            for (results, expected) in [
                (
                    json!([{"fromModelId": producer, "toModelId": consumer, "title": "Request", "pass": true}]),
                    true,
                ),
                (
                    json!([{"fromModelId": consumer, "toModelId": producer, "title": "Request", "pass": true}]),
                    false,
                ),
                (
                    json!([{"fromModelId": producer, "toModelId": consumer, "title": "Order", "pass": true}]),
                    false,
                ),
                (
                    json!([{"fromModelId": producer, "toModelId": consumer, "title": "Request", "pass": false}]),
                    false,
                ),
            ] {
                event.result = Some(json!({"data": {"results": results}}).to_string());
                assert_eq!(handoffs_cover_contract(&event, &rows), expected);
            }
        }

        #[test]
        fn coverage_requires_exact_register_titles_without_weak_selectors() {
            let register = ["Handle requests", "Resolve issue"]
                .into_iter()
                .map(|title| G1Process {
                    title: title.into(),
                    source_id: Uuid::new_v4().to_string(),
                })
                .collect::<Vec<_>>();
            let mut event = ModelToolEvent {
                version: 1,
                event_id: Uuid::new_v4().to_string(),
                project_id: Uuid::new_v4().to_string(),
                run_id: Uuid::new_v4().to_string(),
                repository_id: Uuid::new_v4().to_string(),
                phase: WorkflowPhase::Q4Q5,
                tool: "verify_process_coverage".into(),
                outcome: ToolCallOutcome::Succeeded,
                recorded_at_ms: 1,
                approval_id: None,
                requested_model_id: None,
                requested_language_id: None,
                compare_language_id: None,
                review_detail_model_ids: None,
                review_layout_mode: None,
                find_query: None,
                area: None,
                operation_id: None,
                event_kind: None,
                creation_attempt: None,
                verified_creation_operation_id: None,
                phase_write_snapshot: None,
                check_scope_complete: None,
                result: None,
                result_omitted: None,
            };
            for (rows, expected) in [
                (
                    json!([{"expected":{"title":"Handle requests"}},{"expected":{"title":"Resolve issue"}}]),
                    true,
                ),
                (json!([{"expected":{"title":"Handle requests"}}]), false),
                (
                    json!([{"expected":{"title":"Handle requests"}},{"expected":{"title":"Other"}}]),
                    false,
                ),
                (
                    json!([{"expected":{"title":"Handle requests"}},{"expected":{"title":"Handle requests"}}]),
                    false,
                ),
                (
                    json!([{"expected":{"title":"Handle requests"}},{"expected":{"titleContains":"Resolve issue"}}]),
                    false,
                ),
                (
                    json!([{"expected":{"title":"Handle requests"}},{"expected":{"title":"Resolve issue","code":"X"}}]),
                    false,
                ),
            ] {
                event.result = Some(json!({"data":{"rows":rows}}).to_string());
                assert_eq!(coverage_matches_register(&event, &register), expected);
            }
        }

        fn run(phase: WorkflowPhase, status: WorkflowStatus, approved: bool) -> RunRecord {
            let project_id = Uuid::new_v4();
            let past_g2 = matches!(
                phase,
                WorkflowPhase::Pilot
                    | WorkflowPhase::Expansion
                    | WorkflowPhase::L0
                    | WorkflowPhase::Consolidation
                    | WorkflowPhase::Q4Q5
                    | WorkflowPhase::Acceptance
            );
            let mut run = RunRecord::new(
                project_id,
                Uuid::new_v4(),
                SourceSnapshot {
                    source_id: Uuid::new_v4().to_string(),
                    sha256: "a".repeat(64),
                },
                Vec::new(),
                Some("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa".into()),
            )
            .unwrap();
            run.phase = phase;
            run.status = status;
            if approved {
                let revision = Uuid::new_v4().to_string();
                run.decisions.push(GateDecision {
                    id: Uuid::new_v4().to_string(),
                    gate: WorkflowGate::G1,
                    actor: DecisionActor::BusinessSpecialist,
                    outcome: DecisionOutcome::Accepted,
                    decided_at_ms: 1,
                    artifact_revision: Some(revision.clone()),
                });
                run.gate_evidence.push(GateEvidenceRef {
                    gate: WorkflowGate::G1,
                    artifact_name: "G1-DESIGN.md".into(),
                    artifact_revision: revision,
                });
            }
            if approved && past_g2 {
                let repository_id = run.target_repository_id.clone().unwrap();
                run.decisions.push(GateDecision {
                    id: Uuid::new_v4().to_string(),
                    gate: WorkflowGate::G2,
                    actor: DecisionActor::Consultant,
                    outcome: DecisionOutcome::Accepted,
                    decided_at_ms: 2,
                    artifact_revision: None,
                });
                run.gate_evidence.push(GateEvidenceRef {
                    gate: WorkflowGate::G2,
                    artifact_name: "G2-REPOSITORY.json".into(),
                    artifact_revision: Uuid::new_v4().to_string(),
                });
                run.g2_setup = Some(G2Setup {
                    repository_confirmed: true,
                    empty_repository_confirmed: true,
                    language_ids: vec!["bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".into()],
                    document_root_key: "jaine-g2".into(),
                    document_root_value: "https://example.test/docs/".into(),
                    smoke_symbol_id: Some("cccccccc-cccc-4ccc-8ccc-cccccccccccc".into()),
                    smoke_link_verified: true,
                    all_languages_verified: true,
                    fixture_removed: true,
                    write_scope_locked: true,
                    write_scope_repository_id: Some(repository_id),
                });
            }
            run
        }

        #[test]
        fn model_writes_require_an_active_run_past_g2_for_the_target_repository() {
            let repository = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";

            assert!(!run_allows_model_writes(None, repository));
            for phase in [
                WorkflowPhase::G0,
                WorkflowPhase::G1,
                WorkflowPhase::Handoff,
                WorkflowPhase::G2,
            ] {
                assert!(!run_allows_model_writes(
                    Some(&run(phase, WorkflowStatus::InProgress, true)),
                    repository
                ));
            }
            assert!(run_allows_model_writes(
                Some(&run(WorkflowPhase::Pilot, WorkflowStatus::InProgress, true)),
                repository
            ));
            assert!(!run_allows_model_writes(
                Some(&run(
                    WorkflowPhase::Expansion,
                    WorkflowStatus::InProgress,
                    true
                )),
                repository
            ));
            assert!(!run_allows_model_writes(
                Some(&run(WorkflowPhase::Pilot, WorkflowStatus::Blocked, true)),
                repository
            ));
            assert!(!run_allows_model_writes(
                Some(&run(
                    WorkflowPhase::Pilot,
                    WorkflowStatus::InProgress,
                    false
                )),
                repository
            ));
            let mut revoked_g2 = run(WorkflowPhase::Pilot, WorkflowStatus::InProgress, true);
            revoked_g2.decisions.push(GateDecision {
                id: Uuid::new_v4().to_string(),
                gate: WorkflowGate::G2,
                actor: DecisionActor::Consultant,
                outcome: DecisionOutcome::Rejected,
                decided_at_ms: 3,
                artifact_revision: None,
            });
            assert!(!run_allows_model_writes(Some(&revoked_g2), repository));

            let mut mismatched = run(WorkflowPhase::Pilot, WorkflowStatus::InProgress, true);
            mismatched.target_repository_id = Some("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb".into());
            assert!(!run_allows_model_writes(Some(&mismatched), repository));

            let mut expansion = run(WorkflowPhase::Expansion, WorkflowStatus::InProgress, true);
            expansion.decisions.push(GateDecision {
                id: Uuid::new_v4().to_string(),
                gate: WorkflowGate::G3,
                actor: DecisionActor::BusinessSpecialist,
                outcome: DecisionOutcome::Accepted,
                decided_at_ms: 3,
                artifact_revision: None,
            });
            expansion.gate_evidence.push(GateEvidenceRef {
                gate: WorkflowGate::G3,
                artifact_name: "PILOT-DELIVERY.json".into(),
                artifact_revision: Uuid::new_v4().to_string(),
            });
            expansion.pilot_evidence = Some(PilotEvidence {
                pilot_area: "Core operations".into(),
                detail_model_ids: vec!["bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".into()],
                overview_model_id: None,
                model_reviews: vec![PilotModelReview {
                    model_id: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".into(),
                    check: ToolCheckEvidence {
                        tool: "review_process_model".into(),
                        passed: true,
                        result: "Reviewed".into(),
                        exception: None,
                        event_id: Some(Uuid::new_v4().to_string()),
                        language_id: None,
                    },
                }],
                model_breakdowns: vec![PilotModelReview {
                    model_id: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".into(),
                    check: ToolCheckEvidence {
                        tool: "get_breakdowns".into(),
                        passed: true,
                        result: "Reviewed".into(),
                        exception: None,
                        event_id: Some(Uuid::new_v4().to_string()),
                        language_id: None,
                    },
                }],
                checks: [
                    "verify_handoffs",
                    "verify_document_links",
                    "list_untranslated_symbols",
                ]
                .into_iter()
                .map(|tool| ToolCheckEvidence {
                    tool: tool.into(),
                    passed: true,
                    result: "Reviewed".into(),
                    exception: None,
                    event_id: Some(Uuid::new_v4().to_string()),
                    language_id: (tool == "list_untranslated_symbols")
                        .then(|| Uuid::new_v4().to_string()),
                })
                .collect(),
                models_reviewed: true,
                findings_resolved: true,
                breakdowns_linked: true,
                translations_verified: true,
                documents_verified: true,
                handoffs_verified: true,
                client_reviewed: true,
                source_fidelity_reviewed: true,
                review_notes: String::new(),
            });
            assert!(run_allows_model_writes(Some(&expansion), repository));
        }

        #[test]
        fn model_write_allowlists_are_stage_specific_and_fail_closed() {
            let allowed = super::super::stage_model_tool_allowed;
            assert!(allowed(&WorkflowPhase::Pilot, "create_process_model"));
            assert!(allowed(&WorkflowPhase::Pilot, "apply_model_proposal"));
            assert!(allowed(&WorkflowPhase::Expansion, "link_breakdown"));
            assert!(allowed(&WorkflowPhase::Expansion, "confirm_translations"));
            assert!(allowed(&WorkflowPhase::L0, "create_process_map"));
            assert!(allowed(&WorkflowPhase::L0, "confirm_translations"));
            assert!(allowed(&WorkflowPhase::L0, "update_canvas_edges"));
            assert!(!allowed(&WorkflowPhase::L0, "create_process_model"));

            for tool in [
                "delete_model",
                "delete_symbol",
                "delete_breakdown",
                "delete_canvas_edge",
                "delete_canvas_vertex",
                "delete_layer",
                "delete_mt_document",
                "create_repository",
                "accept_draft_model",
                "create_document_root",
                "create_document_type",
                "create_description_type",
                "create_layer",
                "create_model_version",
                "update_model_version",
                "lock_write_repository",
                "unlock_write_repository",
                "execute_relation",
            ] {
                for phase in [
                    WorkflowPhase::Pilot,
                    WorkflowPhase::Expansion,
                    WorkflowPhase::L0,
                ] {
                    assert!(
                        !allowed(&phase, tool),
                        "{tool} must not be allowed in {phase:?}"
                    );
                }
            }
        }

        #[test]
        fn model_tool_events_reject_mismatched_identity_and_ambiguous_results() {
            let repository_id = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
            let mut run = run(WorkflowPhase::Pilot, WorkflowStatus::InProgress, true);
            run.target_repository_id = Some(repository_id.into());
            let project_id = Uuid::parse_str(&run.project_id).unwrap();
            let event = || ModelToolEvent {
                version: 1,
                event_id: Uuid::new_v4().to_string(),
                project_id: project_id.to_string(),
                run_id: run.id.clone(),
                repository_id: repository_id.into(),
                phase: WorkflowPhase::Pilot,
                tool: "apply_model_proposal".into(),
                outcome: ToolCallOutcome::Succeeded,
                recorded_at_ms: 1,
                approval_id: None,
                requested_model_id: None,
                requested_language_id: None,
                compare_language_id: None,
                review_detail_model_ids: None,
                review_layout_mode: None,
                find_query: None,
                area: None,
                operation_id: None,
                event_kind: None,
                creation_attempt: None,
                verified_creation_operation_id: None,
                phase_write_snapshot: None,
                check_scope_complete: None,
                result: Some("created model".into()),
                result_omitted: None,
            };

            assert!(event().valid_for(project_id, &run));

            let mut wrong_repository = event();
            wrong_repository.repository_id = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".into();
            assert!(!wrong_repository.valid_for(project_id, &run));

            let mut wrong_run = event();
            wrong_run.run_id = Uuid::new_v4().to_string();
            assert!(!wrong_run.valid_for(project_id, &run));

            let mut ambiguous_result = event();
            ambiguous_result.result_omitted = Some("sensitive".into());
            assert!(!ambiguous_result.valid());

            let mut oversized_result = event();
            oversized_result.result = Some("x".repeat(128 * 1024 + 1));
            assert!(!oversized_result.valid());

            let mut readback = event();
            readback.version = 2;
            readback.tool = "get_process_overview".into();
            readback.requested_model_id = Some(Uuid::new_v4().to_string());
            assert!(readback.valid());
            readback.version = 1;
            assert!(!readback.valid());
            readback.version = 2;
            readback.tool = "apply_model_proposal".into();
            assert!(!readback.valid());
            readback.tool = "get_process_overview".into();
            readback.requested_model_id = Some("invalid".into());
            assert!(!readback.valid());

            let legacy = serde_json::to_string(&event()).unwrap();
            assert!(
                serde_json::from_str::<ModelToolEvent>(&legacy)
                    .unwrap()
                    .valid()
            );
            let context = ToolEventContext {
                project_id,
                run_id: Uuid::parse_str(&run.id).unwrap(),
                repository_id: repository_id.into(),
                phase: WorkflowPhase::Pilot,
                requested_model_id: None,
                requested_language_id: None,
                compare_language_id: None,
                review_detail_model_ids: None,
                review_layout_mode: None,
                find_query: None,
                area: None,
                operation_id: None,
                event_kind: None,
                creation_attempt: false,
                verified_creation_operation_id: None,
                phase_write_snapshot: None,
                check_scope_complete: None,
            };
            let model_id = Uuid::new_v4().to_string();
            let args = serde_json::json!({"modelId": model_id});
            assert_eq!(
                context
                    .clone()
                    .with_tool_arguments("describe_process", &args)
                    .requested_model_id,
                Some(model_id)
            );
            assert!(
                context
                    .clone()
                    .with_tool_arguments("apply_model_proposal", &args)
                    .requested_model_id
                    .is_none()
            );
            assert!(
                context
                    .with_tool_arguments(
                        "describe_process",
                        &serde_json::json!({"modelId": "invalid"})
                    )
                    .requested_model_id
                    .is_none()
            );
        }

        #[test]
        fn repository_wide_checks_reject_filtered_calls() {
            let context = ToolEventContext {
                project_id: Uuid::new_v4(),
                run_id: Uuid::new_v4(),
                repository_id: Uuid::new_v4().to_string(),
                phase: WorkflowPhase::Q4Q5,
                requested_model_id: None,
                requested_language_id: None,
                compare_language_id: None,
                review_detail_model_ids: None,
                review_layout_mode: None,
                find_query: None,
                area: None,
                operation_id: None,
                event_kind: None,
                creation_attempt: false,
                verified_creation_operation_id: None,
                phase_write_snapshot: None,
                check_scope_complete: None,
            };
            for (tool, filtered) in [
                (
                    "verify_document_links",
                    json!({"languageId": Uuid::new_v4().to_string()}),
                ),
                ("verify_document_links", json!({"documentIds": ["one"]})),
                (
                    "verify_document_links",
                    json!({"requireRootsIfDocuments": false}),
                ),
                ("list_orphan_symbols", json!({"titlePrefix": "ZZ_"})),
                ("list_orphan_symbols", json!({"objectType": "activity"})),
                ("list_orphan_symbols", json!({"includeUsedOnCanvas": true})),
                (
                    "list_untranslated_symbols",
                    json!({"objectType": "activity"}),
                ),
            ] {
                assert_eq!(
                    context
                        .clone()
                        .with_tool_arguments(tool, &filtered)
                        .check_scope_complete,
                    Some(false)
                );
                assert_eq!(
                    context
                        .clone()
                        .with_tool_arguments(tool, &json!({}))
                        .check_scope_complete,
                    Some(true)
                );
            }
        }

        #[test]
        fn translation_checks_require_exact_distinct_language_coverage() {
            let first = Uuid::new_v4().to_string();
            let second = Uuid::new_v4().to_string();
            let third = Uuid::new_v4().to_string();
            let check = |language: &str, passed: bool| -> ToolCheckEvidence {
                serde_json::from_value(json!({
                    "tool": "list_untranslated_symbols",
                    "languageId": language,
                    "eventId": Uuid::new_v4().to_string(),
                    "passed": passed,
                    "result": "Reviewed",
                    "exception": if passed { None } else { Some("Documented exception") },
                }))
                .unwrap()
            };
            let required = ["list_untranslated_symbols"];
            let languages = vec![Uuid::new_v4().to_string(), first.clone(), second.clone()];
            let checks = vec![check(&first, true), check(&second, false)];
            assert!(check_set_valid(&checks, &required));
            assert!(translation_languages_complete(&checks, &languages));
            assert!(!translation_languages_complete(&checks[..1], &languages));
            assert!(!check_set_valid(
                &[check(&first, true), check(&first, false)],
                &required
            ));
            assert!(!translation_languages_complete(
                &[check(&first, true), check(&third, true)],
                &languages
            ));
            let mut legacy = check(&first, true);
            legacy.language_id = None;
            assert!(!check_set_valid(&[legacy], &required));
            let mut no_exception = check(&second, false);
            no_exception.exception = None;
            assert!(!check_set_valid(&[no_exception], &required));
        }

        #[test]
        fn q5_requires_unique_baseline_links_and_verified_models_or_exceptions() {
            let run = run(WorkflowPhase::Q4Q5, WorkflowStatus::InProgress, true);
            let source = run.plan.source_id.clone();
            let model = Uuid::new_v4().to_string();
            let mut artifact = Q5EvidenceArtifact {
                version: 2,
                project_id: run.project_id.clone(),
                run_id: run.id.clone(),
                target_repository_id: run.target_repository_id.clone().unwrap(),
                mapped_source_ids: vec![source.clone()],
                source_map: format!("Plan {source}"),
                source_links: vec![Q5SourceLink {
                    source_id: source,
                    model_ids: vec![model.clone()],
                    note: "Plan supports this model".into(),
                    exception: false,
                }],
            };
            assert!(artifact.valid_for(&run, &[&model]));
            assert!(!artifact.valid_for(&run, &[]));
            artifact.source_links[0].model_ids.push(model.clone());
            assert!(!artifact.valid_for(&run, &[&model]));
            artifact.source_links[0].model_ids.clear();
            assert!(!artifact.valid_for(&run, &[&model]));
            artifact.source_links[0].exception = true;
            assert!(artifact.valid_for(&run, &[&model]));
            artifact.source_links[0].note = "[TODO]".into();
            assert!(!artifact.valid_for(&run, &[&model]));
            artifact.source_links[0].note = "Not mapped".into();
            artifact.source_links[0].source_id = Uuid::new_v4().to_string();
            assert!(!artifact.valid_for(&run, &[&model]));
        }

        #[test]
        fn expansion_requires_one_review_for_each_model() {
            let first = Uuid::new_v4().to_string();
            let second = Uuid::new_v4().to_string();
            let overview = Uuid::new_v4().to_string();
            let check = |tool: &str| {
                json!({
                    "tool": tool, "passed": true, "result": "Reviewed", "exception": null,
                    "eventId": Uuid::new_v4().to_string(),
                    "languageId": if tool == "list_untranslated_symbols" {
                        Some(Uuid::new_v4().to_string())
                    } else { None },
                })
            };
            let mut value = json!({
                "name": "Support", "disposition": "completed", "reason": "",
                "detailModelIds": [first, second], "overviewModelId": overview,
                "modelReviews": [
                    {"modelId": first, "check": check("review_process_model")},
                    {"modelId": second, "check": check("review_process_model")},
                    {"modelId": overview, "check": check("review_process_model")},
                ],
                "modelBreakdowns": [
                    {"modelId": first, "check": check("get_breakdowns")},
                    {"modelId": second, "check": check("get_breakdowns")},
                ],
                "checks": [check("verify_handoffs"), check("verify_document_links"),
                    check("list_untranslated_symbols")],
            });
            let valid = |value: &serde_json::Value| {
                serde_json::from_value::<ExpansionAreaEvidence>(value.clone())
                    .unwrap()
                    .valid()
            };
            assert!(valid(&value));
            let artifact = ExpansionEvidenceArtifact {
                version: 2,
                project_id: Uuid::new_v4().to_string(),
                run_id: Uuid::new_v4().to_string(),
                target_repository_id: Uuid::new_v4().to_string(),
                planned_areas: vec!["Support".into()],
                areas: vec![serde_json::from_value(value.clone()).unwrap()],
            };
            assert_eq!(
                navigation_area_edges(&artifact, None),
                vec![
                    (overview.as_str(), first.as_str()),
                    (overview.as_str(), second.as_str())
                ]
            );
            value["modelReviews"].as_array_mut().unwrap().pop();
            assert!(!valid(&value));
            value["modelReviews"].as_array_mut().unwrap().push(json!({
                "modelId": first, "check": check("review_process_model")
            }));
            assert!(!valid(&value));
            value["modelReviews"].as_array_mut().unwrap().pop();
            value["modelReviews"].as_array_mut().unwrap().push(json!({
                "modelId": overview, "check": check("review_process_model")
            }));
            assert!(valid(&value));
            value["modelBreakdowns"].as_array_mut().unwrap().pop();
            assert!(!valid(&value), "each detail model needs a breakdown check");
        }

        #[test]
        fn passing_checks_require_successful_findings_not_just_successful_calls() {
            let root = Uuid::new_v4().to_string();
            let mut event: ModelToolEvent = serde_json::from_value(json!({
                "version": 2, "eventId": Uuid::new_v4().to_string(), "projectId": Uuid::new_v4().to_string(),
                "runId": Uuid::new_v4().to_string(), "repositoryId": Uuid::new_v4().to_string(), "phase": "q4_q5",
                "tool": "get_navigation_tree", "outcome": "succeeded", "recordedAtMs": 1,
                "approvalId": null, "requestedModelId": root, "result": null, "resultOmitted": null
            }))
            .unwrap();
            event.result = Some(
                json!({"data": {
                    "roots": [{"modelId": root, "children": []}], "missingUpwardLinks": []
                }})
                .to_string(),
            );
            assert!(check_result_passes(&event));
            let detail = Uuid::new_v4().to_string();
            assert!(!navigation_covers_models(&event, &[&detail], &[]));
            event.result = Some(
                json!({"data": {
                    "roots": [{"modelId": root, "children": [{"modelId": detail, "children": []}]}],
                    "missingUpwardLinks": []
                }})
                .to_string(),
            );
            assert!(navigation_covers_models(
                &event,
                &[&detail],
                &[(&root, &detail)]
            ));
            assert!(!navigation_covers_models(
                &event,
                &[&detail],
                &[(&detail, &root)]
            ));
            event.result = Some(json!({"data": {
                "roots": [{"modelId": root}], "missingUpwardLinks": [{"modelId": Uuid::new_v4().to_string()}]
            }}).to_string());
            assert!(!check_result_passes(&event));
            event.tool = "verify_handoffs".into();
            event.result = Some(
                json!({"data": {
                    "allPass": true, "results": [{"pass": true, "ioCheckError": "read failed"}]
                }})
                .to_string(),
            );
            assert!(!check_result_passes(&event));
            event.result =
                Some(json!({"data": {"allPass": true, "total": 0, "results": []}}).to_string());
            assert!(!check_result_passes(&event));
            event.result = Some(
                json!({"data": {"allPass": true, "total": 1, "results": [{"pass": false}]}})
                    .to_string(),
            );
            assert!(!check_result_passes(&event));
            event.result = Some(
                json!({"data": {"allPass": true, "total": 1, "results": [{"pass": true}]}})
                    .to_string(),
            );
            assert!(check_result_passes(&event));
            event.tool = "verify_document_links".into();
            event.result =
                Some(json!({"data": {"allPass": false, "truncated": false}}).to_string());
            assert!(!check_result_passes(&event));
            event.tool = "verify_process_coverage".into();
            event.result = Some(json!({"data": {"allPass": true, "total": 0}}).to_string());
            assert!(!check_result_passes(&event));
            let coverage = |reachable: bool, model_id: &str| {
                json!({"data": {
                    "allPass": true, "total": 1, "passCount": 1,
                    "rows": [{"pass": true, "covered": true, "reachableFromRoot": reachable,
                        "matches": [{"modelId": model_id}]}]
                }})
                .to_string()
            };
            event.result = Some(coverage(true, &root));
            assert!(check_result_passes(&event));
            event.result = Some(coverage(false, &root));
            assert!(!check_result_passes(&event));
            event.result = Some(coverage(true, "invalid"));
            assert!(!check_result_passes(&event));
            event.result = Some("invalid JSON".into());
            assert!(!check_result_passes(&event));

            event.tool = "get_breakdowns".into();
            event.result = Some(json!({"breakdowns": []}).to_string());
            assert!(!check_result_passes(&event));
            event.result = Some(json!({"breakdowns": [{"symbol": "invalid"}]}).to_string());
            assert!(!check_result_passes(&event));
            event.result = Some(
                json!({"breakdowns": [{"symbol": {"uuid": Uuid::new_v4().to_string()}}]})
                    .to_string(),
            );
            assert!(check_result_passes(&event));
            event.result = Some("invalid JSON".into());
            assert!(!check_result_passes(&event));
            event.tool = "list_untranslated_symbols".into();
            let language = Uuid::new_v4().to_string();
            event.requested_language_id = Some(language.clone());
            event.result = Some(json!({"data": {"total": 0, "languageId": language}}).to_string());
            event.check_scope_complete = Some(false);
            assert!(!check_result_passes(&event));
            event.check_scope_complete = None;
            assert!(!check_result_passes(&event));
            event.check_scope_complete = Some(true);
            assert!(check_result_passes(&event));
            event.requested_language_id = Some(Uuid::new_v4().to_string());
            assert!(!check_result_passes(&event));
            event.result = Some(json!({"data": {"total": 0}}).to_string());
            assert!(!check_result_passes(&event));

            event.tool = "review_process_model".into();
            event.requested_model_id = Some(root.clone());
            event.result = Some(
                json!({
                    "modelId": root, "ok": true, "summary": {"ok": true, "errorCount": 0},
                    "findings": [{"severity": "warning"}]
                })
                .to_string(),
            );
            assert!(check_result_passes(&event));
            event.result = Some(
                json!({
                    "modelId": root, "ok": true, "summary": {"ok": true, "errorCount": 0},
                    "findings": [{"severity": "error"}]
                })
                .to_string(),
            );
            assert!(!check_result_passes(&event));
            event.result = Some(
                json!({
                    "modelId": Uuid::new_v4().to_string(), "ok": true,
                    "summary": {"ok": true, "errorCount": 0}, "findings": []
                })
                .to_string(),
            );
            assert!(!check_result_passes(&event));
            event.result = Some("invalid JSON".into());
            assert!(!check_result_passes(&event));
        }

        #[test]
        fn incomplete_or_mismatched_write_events_fail_closed() {
            let project_id = Uuid::new_v4();
            let run_id = Uuid::new_v4();
            let context = ToolEventContext {
                project_id,
                run_id,
                repository_id: Uuid::new_v4().to_string(),
                phase: WorkflowPhase::Pilot,
                requested_model_id: None,
                requested_language_id: None,
                compare_language_id: None,
                review_detail_model_ids: None,
                review_layout_mode: None,
                find_query: None,
                area: None,
                operation_id: None,
                event_kind: None,
                creation_attempt: false,
                verified_creation_operation_id: None,
                phase_write_snapshot: None,
                check_scope_complete: None,
            };
            let start = ModelToolEvent {
                version: 3,
                event_id: Uuid::new_v4().to_string(),
                project_id: project_id.to_string(),
                run_id: run_id.to_string(),
                repository_id: context.repository_id.clone(),
                phase: WorkflowPhase::Pilot,
                tool: "apply_model_proposal".into(),
                outcome: ToolCallOutcome::Unknown,
                recorded_at_ms: 1,
                approval_id: Some(Uuid::new_v4().to_string()),
                requested_model_id: None,
                requested_language_id: None,
                compare_language_id: None,
                review_detail_model_ids: None,
                review_layout_mode: None,
                find_query: None,
                area: None,
                operation_id: Some(Uuid::new_v4().to_string()),
                event_kind: Some(ToolEventKind::Started),
                creation_attempt: None,
                verified_creation_operation_id: None,
                phase_write_snapshot: None,
                check_scope_complete: None,
                result: Some("started".into()),
                result_omitted: None,
            };
            let record =
                |server, event: &ModelToolEvent| (server, serde_json::to_string(event).unwrap());
            let mut end = start.clone();
            end.event_id = Uuid::new_v4().to_string();
            end.event_kind = Some(ToolEventKind::Finished);
            assert!(unresolved_model_write_events(vec![record(true, &start)], &context).unwrap());
            assert!(
                unresolved_model_write_events(
                    vec![record(true, &start), record(false, &end)],
                    &context
                )
                .unwrap()
            );
            for outcome in [ToolCallOutcome::Unknown, ToolCallOutcome::Failed] {
                end.outcome = outcome;
                assert!(
                    unresolved_model_write_events(
                        vec![record(true, &start), record(true, &end)],
                        &context
                    )
                    .unwrap()
                );
            }
            for outcome in [ToolCallOutcome::Succeeded, ToolCallOutcome::NotExecuted] {
                end.outcome = outcome;
                assert!(
                    !unresolved_model_write_events(
                        vec![record(true, &start), record(true, &end)],
                        &context
                    )
                    .unwrap()
                );
            }
            end.tool = "create_process_model".into();
            assert!(
                unresolved_model_write_events(
                    vec![record(true, &start), record(true, &end)],
                    &context
                )
                .is_err()
            );
            assert!(unresolved_model_write_events(vec![record(true, &end)], &context).is_err());
            assert!(
                unresolved_model_write_events(
                    vec![record(true, &start), record(true, &start)],
                    &context
                )
                .is_err()
            );
        }

        #[test]
        fn creation_requires_returned_id_and_matching_later_readback() {
            let project_id = Uuid::new_v4();
            let run_id = Uuid::new_v4();
            let repository_id = Uuid::new_v4().to_string();
            let operation_id = Uuid::new_v4().to_string();
            let model_id = Uuid::new_v4().to_string();
            let context = ToolEventContext {
                project_id,
                run_id,
                repository_id: repository_id.clone(),
                phase: WorkflowPhase::Pilot,
                requested_model_id: None,
                requested_language_id: None,
                compare_language_id: None,
                review_detail_model_ids: None,
                review_layout_mode: None,
                find_query: None,
                area: None,
                operation_id: None,
                event_kind: None,
                creation_attempt: false,
                verified_creation_operation_id: None,
                phase_write_snapshot: None,
                check_scope_complete: None,
            };
            assert!(
                context
                    .clone()
                    .with_tool_arguments("apply_model_proposal", &json!({}))
                    .creation_attempt
            );
            assert!(
                !context
                    .with_tool_arguments("apply_model_proposal", &json!({"modelId": model_id}))
                    .creation_attempt
            );
            let start = ModelToolEvent {
                version: 4,
                event_id: Uuid::new_v4().to_string(),
                project_id: project_id.to_string(),
                run_id: run_id.to_string(),
                repository_id,
                phase: WorkflowPhase::Pilot,
                tool: "create_process_model".into(),
                outcome: ToolCallOutcome::Unknown,
                recorded_at_ms: 1,
                approval_id: Some(Uuid::new_v4().to_string()),
                requested_model_id: None,
                requested_language_id: None,
                compare_language_id: None,
                review_detail_model_ids: None,
                review_layout_mode: None,
                find_query: None,
                area: None,
                operation_id: Some(operation_id.clone()),
                event_kind: Some(ToolEventKind::Started),
                creation_attempt: Some(true),
                verified_creation_operation_id: None,
                phase_write_snapshot: None,
                check_scope_complete: None,
                result: Some("started".into()),
                result_omitted: None,
            };
            let mut end = start.clone();
            end.event_kind = Some(ToolEventKind::Finished);
            end.outcome = ToolCallOutcome::Succeeded;
            end.result = Some(
                json!({
                    "writeMode": "direct", "data": {"model": {"uuid": model_id}}
                })
                .to_string(),
            );
            assert_eq!(created_model_id(&end).as_deref(), Some(model_id.as_str()));
            let mut events = vec![start.clone(), end.clone()];
            assert!(model_write_state(&events).unwrap().0);
            end.result = Some(
                json!({
                    "writeMode": "direct",
                    "data": {"uuid": model_id, "model": {"uuid": Uuid::new_v4().to_string()}}
                })
                .to_string(),
            );
            assert!(created_model_id(&end).is_none());
            end.result = Some(json!({"data": {"uuid": model_id}}).to_string());
            assert!(created_model_id(&end).is_none());
            end.result =
                Some(json!({"writeMode": "draft", "data": {"uuid": model_id}}).to_string());
            assert!(created_model_id(&end).is_none());
            assert!(
                model_write_state(&[start.clone(), end.clone()]).unwrap().0,
                "a draft-mode creation is unresolved, never a created model"
            );
            end.tool = "apply_model_proposal".into();
            end.result = Some(json!({"data": {"modelId": model_id}}).to_string());
            assert_eq!(created_model_id(&end).as_deref(), Some(model_id.as_str()));

            let mut readback = start.clone();
            readback.event_id = Uuid::new_v4().to_string();
            readback.tool = "get_process_overview".into();
            readback.outcome = ToolCallOutcome::Succeeded;
            readback.approval_id = None;
            readback.operation_id = None;
            readback.event_kind = None;
            readback.creation_attempt = None;
            readback.verified_creation_operation_id = Some(operation_id);
            readback.requested_model_id = Some(model_id.clone());
            readback.result = Some(
                json!({"data": {
                    "uuid": model_id, "modelType": "general"
                }})
                .to_string(),
            );
            events.push(readback.clone());
            assert!(model_write_state(&events).unwrap().0);
            readback.result = Some(
                json!({"data": {
                    "uuid": model_id, "modelType": "PROCESS_MODEL"
                }})
                .to_string(),
            );
            events[2] = readback;
            assert!(!model_write_state(&events).unwrap().0);
        }

        #[test]
        fn g2_tool_policy_only_allows_the_configured_root_lock_and_smoke_link() {
            let repository = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
            let mut run = run(WorkflowPhase::G2, WorkflowStatus::InProgress, true);
            run.target_repository_id = Some(repository.into());
            run.g2_setup = Some(G2Setup {
                repository_confirmed: true,
                empty_repository_confirmed: true,
                language_ids: vec!["bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".into()],
                document_root_key: "jaine-g2".into(),
                document_root_value: "https://example.test/docs/".into(),
                smoke_symbol_id: Some("cccccccc-cccc-4ccc-8ccc-cccccccccccc".into()),
                smoke_link_verified: false,
                all_languages_verified: false,
                fixture_removed: false,
                write_scope_locked: true,
                write_scope_repository_id: Some(repository.into()),
            });

            let root = serde_json::from_value::<serde_json::Value>(serde_json::json!({
                "repositoryId": repository,
                "key": "jaine-g2",
                "value": "https://example.test/docs/"
            }))
            .unwrap();
            assert!(g2_tool_allowed(
                Some(&run),
                repository,
                "create_document_root",
                root.as_object().unwrap()
            ));

            let lock = serde_json::json!({"repositoryId": repository});
            assert!(g2_tool_allowed(
                Some(&run),
                repository,
                "lock_write_repository",
                lock.as_object().unwrap()
            ));

            let path = format!("jaine-g2-smoke-{}.md", run.id);
            let title = format!("JAIne G2 Smoke {}", run.id);
            let link = serde_json::json!({
                "repositoryId": repository,
                "symbolId": "cccccccc-cccc-4ccc-8ccc-cccccccccccc",
                "documentRootKey": "jaine-g2",
                "relativePath": path,
                "titles": {"bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb": title},
            });
            assert!(g2_tool_allowed(
                Some(&run),
                repository,
                "link_document",
                link.as_object().unwrap()
            ));
            assert!(!g2_tool_allowed(
                Some(&run),
                repository,
                "create_process_model",
                link.as_object().unwrap()
            ));
            let document_type = serde_json::json!({"repositoryId": repository,
                "languageId": "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb", "title": "Rutin"});
            for tool in ["create_document_type", "create_description_type"] {
                assert!(g2_tool_allowed(
                    Some(&run),
                    repository,
                    tool,
                    document_type.as_object().unwrap()
                ));
                let mut with_body = document_type.clone();
                with_body["body"] = serde_json::json!({"titles": {}});
                assert!(!g2_tool_allowed(
                    Some(&run),
                    repository,
                    tool,
                    with_body.as_object().unwrap()
                ));
                let mut other_language = document_type.clone();
                other_language["languageId"] =
                    serde_json::json!("dddddddd-dddd-4ddd-8ddd-dddddddddddd");
                assert!(!g2_tool_allowed(
                    Some(&run),
                    repository,
                    tool,
                    other_language.as_object().unwrap()
                ));
            }
            assert!(!g2_tool_allowed(
                Some(&run),
                repository,
                "create_repository",
                document_type.as_object().unwrap()
            ));

            let mut wrong_symbol = link.clone();
            wrong_symbol["symbolId"] = serde_json::json!("dddddddd-dddd-4ddd-8ddd-dddddddddddd");
            assert!(!g2_tool_allowed(
                Some(&run),
                repository,
                "link_document",
                wrong_symbol.as_object().unwrap()
            ));
            let mut wrong_path = link.clone();
            wrong_path["relativePath"] = serde_json::json!("customer-contract.md");
            assert!(!g2_tool_allowed(
                Some(&run),
                repository,
                "link_document",
                wrong_path.as_object().unwrap()
            ));

            run.g2_setup.as_mut().unwrap().write_scope_locked = false;
            assert!(!g2_tool_allowed(
                Some(&run),
                repository,
                "link_document",
                link.as_object().unwrap()
            ));
        }

        fn temp() -> (PathBuf, PathBuf, Uuid, RunRecord) {
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join(format!("ims-runs-{}", Uuid::new_v4()));
            fs::create_dir_all(&root).unwrap();
            let data = root.join("Data");
            let project_id = Uuid::new_v4();
            let plan = SourceSnapshot {
                source_id: Uuid::new_v4().to_string(),
                sha256: "a".repeat(64),
            };
            let run = RunRecord::new(project_id, Uuid::new_v4(), plan, Vec::new(), None).unwrap();
            (root, data, project_id, run)
        }

        #[test]
        fn run_identity_is_idempotent_and_read_only() {
            let (root, data, project_id, run) = temp();
            let run_id = Uuid::parse_str(&run.id).unwrap();
            let (created, first) = create(&data, project_id, run.clone()).unwrap();
            assert!(first);
            assert_eq!(created, run);
            let (existing, second) = create(&data, project_id, run.clone()).unwrap();
            assert!(!second);
            assert_eq!(existing, run);
            assert_eq!(get(&data, project_id, run_id).unwrap(), Some(run.clone()));
            assert_eq!(get(&data, project_id, run_id).unwrap(), Some(run));
            fs::remove_dir_all(root).unwrap();
        }

        #[test]
        fn checkpoints_use_revision_cas_and_require_gate_evidence_and_decisions() {
            let (root, data, project_id, run) = temp();
            let run_id = Uuid::parse_str(&run.id).unwrap();
            create(&data, project_id, run.clone()).unwrap();

            let state_revision = Uuid::new_v4().to_string();
            let g0_decision = GateDecision {
                id: Uuid::new_v4().to_string(),
                gate: WorkflowGate::G0,
                actor: DecisionActor::Consultant,
                outcome: DecisionOutcome::Accepted,
                decided_at_ms: 1,
                artifact_revision: None,
            };
            let g0 = CheckpointUpdate {
                expected_revision: 1,
                phase: WorkflowPhase::G1,
                status: WorkflowStatus::InProgress,
                target_repository_id: Some("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa".into()),
                gate_evidence: vec![GateEvidenceRef {
                    gate: WorkflowGate::G0,
                    artifact_name: "STATE.md".into(),
                    artifact_revision: state_revision,
                }],
                decisions: vec![g0_decision],
                g2_setup: None,
                pilot_evidence: None,
                generated_models: Vec::new(),
            };
            let updated = update(&data, project_id, run_id, g0.clone()).unwrap();
            assert_eq!(updated.phase, WorkflowPhase::G1);
            assert_eq!(updated.revision, 2);
            assert_eq!(get(&data, project_id, run_id).unwrap().unwrap(), updated);
            assert!(matches!(
                update(&data, project_id, run_id, g0),
                Err(RunError::Conflict)
            ));

            let mut incomplete = CheckpointUpdate {
                expected_revision: 2,
                phase: WorkflowPhase::Handoff,
                status: WorkflowStatus::InProgress,
                target_repository_id: updated.target_repository_id.clone(),
                gate_evidence: updated.gate_evidence.clone(),
                decisions: updated.decisions.clone(),
                g2_setup: None,
                pilot_evidence: None,
                generated_models: updated.generated_models.clone(),
            };
            assert!(matches!(
                update(&data, project_id, run_id, incomplete.clone()),
                Err(RunError::Conflict)
            ));

            let g1_revision = Uuid::new_v4().to_string();
            incomplete.gate_evidence.push(GateEvidenceRef {
                gate: WorkflowGate::G1,
                artifact_name: "G1-DESIGN.md".into(),
                artifact_revision: g1_revision.clone(),
            });
            incomplete.decisions.push(GateDecision {
                id: Uuid::new_v4().to_string(),
                gate: WorkflowGate::G1,
                actor: DecisionActor::BusinessSpecialist,
                outcome: DecisionOutcome::Accepted,
                decided_at_ms: 2,
                artifact_revision: None,
            });
            assert!(matches!(
                update(&data, project_id, run_id, incomplete.clone()),
                Err(RunError::Conflict)
            ));
            incomplete.decisions.last_mut().unwrap().artifact_revision = Some(g1_revision);
            let mut changed_design = incomplete.clone();
            changed_design.gate_evidence.push(GateEvidenceRef {
                gate: WorkflowGate::G1,
                artifact_name: "G1-DESIGN.md".into(),
                artifact_revision: Uuid::new_v4().to_string(),
            });
            assert!(matches!(
                update(&data, project_id, run_id, changed_design),
                Err(RunError::Conflict)
            ));
            let handoff = update(&data, project_id, run_id, incomplete).unwrap();
            assert_eq!(handoff.phase, WorkflowPhase::Handoff);
            assert_eq!(handoff.revision, 3);
            fs::remove_dir_all(root).unwrap();
        }

        #[test]
        fn corrupt_run_and_wrong_project_fail_closed() {
            let (root, data, project_id, run) = temp();
            let run_id = Uuid::parse_str(&run.id).unwrap();
            create(&data, project_id, run).unwrap();
            let wrong_project = Uuid::new_v4();
            assert_eq!(get(&data, wrong_project, run_id).unwrap(), None);
            fs::write(
                data.join("ims-workflows")
                    .join(project_id.to_string())
                    .join(format!("{run_id}.json")),
                b"not-json",
            )
            .unwrap();
            assert!(matches!(
                get(&data, project_id, run_id),
                Err(RunError::Corrupt)
            ));
            fs::remove_dir_all(root).unwrap();
        }

        #[test]
        fn latest_run_is_selected_by_creation_time() {
            let (root, data, project_id, mut older) = temp();
            older.created_at_ms = 1;
            let mut newer = RunRecord::new(
                project_id,
                Uuid::new_v4(),
                older.plan.clone(),
                Vec::new(),
                older.target_repository_id.clone(),
            )
            .unwrap();
            newer.created_at_ms = 2;
            create(&data, project_id, older).unwrap();
            create(&data, project_id, newer.clone()).unwrap();

            assert_eq!(latest(&data, project_id).unwrap(), Some(newer));
            fs::remove_dir_all(root).unwrap();
        }
    }
}
