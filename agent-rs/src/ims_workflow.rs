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
        WorkflowPhase::Q4Q5 => 7,
        WorkflowPhase::Acceptance => 8,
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
        WorkflowPhase::Q4Q5 => 6,
        WorkflowPhase::Acceptance => 8,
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

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
enum WorkflowGate {
    G0,
    G1,
    G2,
    G3,
    Expansion,
    L0,
    Q4,
    Q5,
    Delivery,
}

fn gate_allowed_in_phase(gate: &WorkflowGate, phase: &WorkflowPhase) -> bool {
    match gate {
        WorkflowGate::G0 => true,
        WorkflowGate::G1 => !matches!(phase, WorkflowPhase::G0),
        WorkflowGate::G2 => matches!(
            phase,
            WorkflowPhase::G2
                | WorkflowPhase::Pilot
                | WorkflowPhase::Expansion
                | WorkflowPhase::L0
                | WorkflowPhase::Q4Q5
                | WorkflowPhase::Acceptance
        ),
        WorkflowGate::G3 => matches!(
            phase,
            WorkflowPhase::Pilot
                | WorkflowPhase::Expansion
                | WorkflowPhase::L0
                | WorkflowPhase::Q4Q5
                | WorkflowPhase::Acceptance
        ),
        WorkflowGate::Expansion => matches!(
            phase,
            WorkflowPhase::Expansion
                | WorkflowPhase::L0
                | WorkflowPhase::Q4Q5
                | WorkflowPhase::Acceptance
        ),
        WorkflowGate::L0 => matches!(
            phase,
            WorkflowPhase::L0 | WorkflowPhase::Q4Q5 | WorkflowPhase::Acceptance
        ),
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

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct PilotEvidence {
    pilot_area: String,
    detail_model_ids: Vec<String>,
    overview_model_id: Option<String>,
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

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct PilotEvidenceArtifact {
    version: u8,
    project_id: String,
    run_id: String,
    target_repository_id: String,
    evidence: PilotEvidence,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ToolCheckEvidence {
    tool: String,
    passed: bool,
    result: String,
    exception: Option<String>,
}

impl ToolCheckEvidence {
    fn valid(&self, allowed_tools: &[&str]) -> bool {
        allowed_tools.contains(&self.tool.as_str())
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
                        && self.checks.len() == 4
                        && self
                            .checks
                            .iter()
                            .map(|check| check.tool.as_str())
                            .collect::<BTreeSet<_>>()
                            .len()
                            == 4
                        && self.checks.iter().all(|check| {
                            check.valid(&[
                                "review_process_model",
                                "verify_handoffs",
                                "verify_document_links",
                                "list_untranslated_symbols",
                            ])
                        })
                        && [
                            "review_process_model",
                            "verify_handoffs",
                            "verify_document_links",
                            "list_untranslated_symbols",
                        ]
                        .iter()
                        .all(|tool| self.checks.iter().any(|check| check.tool == *tool))
                }
                AreaDisposition::OutOfScope => {
                    !self.reason.trim().is_empty()
                        && self.reason.len() <= 4096
                        && self.detail_model_ids.is_empty()
                        && self.overview_model_id.is_none()
                        && self.checks.is_empty()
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

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct L0EvidenceArtifact {
    version: u8,
    project_id: String,
    run_id: String,
    target_repository_id: String,
    model_id: String,
    breakdowns: ToolCheckEvidence,
    navigation: ToolCheckEvidence,
}

impl L0EvidenceArtifact {
    fn valid(&self) -> bool {
        canonical_uuid(&self.model_id).is_some()
            && self.breakdowns.tool == "get_breakdowns"
            && self.breakdowns.valid(&["get_breakdowns"])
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
        self.checks.len() == required.len()
            && self
                .checks
                .iter()
                .map(|check| check.tool.as_str())
                .collect::<BTreeSet<_>>()
                .len()
                == required.len()
            && required
                .iter()
                .all(|tool| self.checks.iter().any(|check| check.tool == *tool))
            && self.checks.iter().all(|check| check.valid(&required))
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
}

impl Q5EvidenceArtifact {
    fn valid_for(&self, run: &RunRecord) -> bool {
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
}

impl DeliveryEvidenceArtifact {
    fn valid(&self) -> bool {
        !self.summary.trim().is_empty()
            && self.summary.len() <= 16_384
            && !self.human_tasks.trim().is_empty()
            && self.human_tasks.len() <= 16_384
            && self.review_notes.len() <= 16_384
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
            && self.review_notes.len() <= 16_384
    }

    fn ready_for_review(&self) -> bool {
        self.valid()
            && !self.detail_model_ids.is_empty()
            && ((self.detail_model_ids.len() == 1 && self.overview_model_id.is_none())
                || (self.detail_model_ids.len() > 1 && self.overview_model_id.is_some()))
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
                                | WorkflowGate::G2
                                | WorkflowGate::Expansion
                                | WorkflowGate::L0
                                | WorkflowGate::Q4
                                | WorkflowGate::Q5 => decision.actor == DecisionActor::Consultant,
                                WorkflowGate::Delivery => {
                                    decision.actor == DecisionActor::BusinessSpecialist
                                }
                            }
                    });
                if !accepted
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
                .filter(|evidence| required_gates.contains(&evidence.gate))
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
                canonical_uuid(&decision.id).is_some() && decision.decided_at_ms > 0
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
                        | WorkflowPhase::Q4Q5
                        | WorkflowPhase::Acceptance
                ))
            && (self.pilot_evidence.is_none()
                || matches!(
                    self.phase,
                    WorkflowPhase::Pilot
                        | WorkflowPhase::Expansion
                        | WorkflowPhase::L0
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
                    | (WorkflowPhase::L0, WorkflowPhase::Q4Q5)
                    | (WorkflowPhase::Q4Q5, WorkflowPhase::Acceptance)
            );
        if !allowed_phase {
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
            let added_g3_decision =
                update
                    .decisions
                    .get(self.decisions.len()..)
                    .and_then(|decisions| {
                        decisions
                            .iter()
                            .rev()
                            .find(|decision| decision.gate == WorkflowGate::G3)
                    });
            if update.status == WorkflowStatus::WaitingForUser
                && (self.status != WorkflowStatus::InProgress
                    || !update
                        .pilot_evidence
                        .as_ref()
                        .is_some_and(PilotEvidence::ready_for_review)
                    || !update.gate_evidence.iter().any(|evidence| {
                        evidence.gate == WorkflowGate::G3
                            && evidence.artifact_name == "PILOT-DELIVERY.json"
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
                if decision.actor != DecisionActor::BusinessSpecialist
                    || decision.outcome != DecisionOutcome::Rejected
                    || self.status != WorkflowStatus::WaitingForUser
                    || update.status != WorkflowStatus::NeedsCorrection
                    || !evidence.valid()
                    || !evidence.client_reviewed
                    || evidence.review_notes.trim().is_empty()
                {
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

        if self.phase == WorkflowPhase::L0 && update.phase == WorkflowPhase::Q4Q5 {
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

fn artifact_run_matches(run: &RunRecord, artifact_run_id: &str) -> bool {
    artifact_run_id == run.id || run.inherited_run_ids.iter().any(|id| id == artifact_run_id)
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
    let outcome = tokio::task::spawn_blocking(move || {
        project_error(projects::lookup(&data, project_id))?;
        let current = disk::get(&data, project_id, run_id)?.ok_or(RunError::RunNotFound)?;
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
            if artifact.version != 1
                || artifact.project_id != project_id.to_string()
                || !artifact_run_matches(&current, &artifact.run_id)
                || artifact.target_repository_id
                    != update.target_repository_id.as_deref().unwrap_or_default()
                || &artifact.evidence != pilot_evidence
            {
                return Err(RunError::Conflict);
            }
        }
        let target_repository_id = update.target_repository_id.as_deref().unwrap_or_default();
        if let Some(artifact) = read_gate_artifact::<ExpansionEvidenceArtifact>(
            &data,
            project_id,
            &update.gate_evidence,
            WorkflowGate::Expansion,
            "IMS-EXPANSION.json",
        )? && (artifact.version != 1
            || artifact.project_id != project_id.to_string()
            || !artifact_run_matches(&current, &artifact.run_id)
            || artifact.target_repository_id != target_repository_id
            || !artifact.valid()
            || (update.phase == WorkflowPhase::L0 && !artifact.complete()))
        {
            return Err(RunError::Conflict);
        }
        if let Some(artifact) = read_gate_artifact::<L0EvidenceArtifact>(
            &data,
            project_id,
            &update.gate_evidence,
            WorkflowGate::L0,
            "L0-DELIVERY.json",
        )? && (artifact.version != 1
            || artifact.project_id != project_id.to_string()
            || !artifact_run_matches(&current, &artifact.run_id)
            || artifact.target_repository_id != target_repository_id
            || !artifact.valid())
        {
            return Err(RunError::Conflict);
        }
        if let Some(artifact) = read_gate_artifact::<Q4EvidenceArtifact>(
            &data,
            project_id,
            &update.gate_evidence,
            WorkflowGate::Q4,
            "Q4-VALIDATION.json",
        )? && (artifact.version != 1
            || artifact.project_id != project_id.to_string()
            || !artifact_run_matches(&current, &artifact.run_id)
            || artifact.target_repository_id != target_repository_id
            || !artifact.valid())
        {
            return Err(RunError::Conflict);
        }
        if let Some(artifact) = read_gate_artifact::<Q5EvidenceArtifact>(
            &data,
            project_id,
            &update.gate_evidence,
            WorkflowGate::Q5,
            "Q5-SOURCE-MAP.json",
        )? && (artifact.version != 1
            || artifact.project_id != project_id.to_string()
            || !artifact_run_matches(&current, &artifact.run_id)
            || artifact.target_repository_id != target_repository_id
            || !artifact.valid_for(&current))
        {
            return Err(RunError::Conflict);
        }
        if let Some(artifact) = read_gate_artifact::<DeliveryEvidenceArtifact>(
            &data,
            project_id,
            &update.gate_evidence,
            WorkflowGate::Delivery,
            "IMS-DELIVERY.json",
        )? && (artifact.version != 1
            || artifact.project_id != project_id.to_string()
            || !artifact_run_matches(&current, &artifact.run_id)
            || artifact.target_repository_id != target_repository_id
            || !artifact.valid())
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
    if run_allows_model_writes(latest.as_ref(), repository_id) {
        let run = latest.as_ref().ok_or("IMS run state unavailable")?;
        let stage_evidence_matches = match run.phase {
            WorkflowPhase::Pilot | WorkflowPhase::Expansion => true,
            WorkflowPhase::L0 => expansion_artifact_matches(data, project_id, run)?,
            WorkflowPhase::Q4Q5 => {
                expansion_artifact_matches(data, project_id, run)?
                    && l0_artifact_matches(data, project_id, run)?
                    && optional_q4_artifact_matches(data, project_id, run)?
                    && optional_q5_artifact_matches(data, project_id, run)?
            }
            _ => false,
        };
        return Ok(g2_artifact_matches(data, project_id, run)?
            && (run.phase == WorkflowPhase::Pilot
                || pilot_artifact_matches(data, project_id, run)?)
            && stage_evidence_matches);
    }
    Ok(g2_tool_allowed(latest.as_ref(), repository_id, name, args))
}

fn run_allows_model_writes(run: Option<&RunRecord>, repository_id: &str) -> bool {
    run.is_some_and(|run| {
        run.target_repository_id.as_deref() == Some(repository_id)
            && run.status == WorkflowStatus::InProgress
            && latest_decision(&run.decisions, WorkflowGate::G1).is_some_and(|decision| {
                decision.actor == DecisionActor::BusinessSpecialist
                    && decision.outcome == DecisionOutcome::Accepted
            })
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
                    | WorkflowPhase::Q4Q5
            )
    })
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
    Ok(artifact.version == 1
        && artifact.project_id == run.project_id
        && artifact_run_matches(run, &artifact.run_id)
        && artifact.target_repository_id == run.target_repository_id.as_deref().unwrap_or_default()
        && artifact.valid())
}

fn l0_artifact_matches(
    data: &std::path::Path,
    project_id: Uuid,
    run: &RunRecord,
) -> Result<bool, String> {
    let Some(artifact) = read_gate_artifact::<L0EvidenceArtifact>(
        data,
        project_id,
        &run.gate_evidence,
        WorkflowGate::L0,
        "L0-DELIVERY.json",
    )
    .map_err(|_| "L0 evidence unavailable")?
    else {
        return Ok(false);
    };
    Ok(artifact.version == 1
        && artifact.project_id == run.project_id
        && artifact_run_matches(run, &artifact.run_id)
        && artifact.target_repository_id == run.target_repository_id.as_deref().unwrap_or_default()
        && artifact.valid())
}

fn optional_q4_artifact_matches(
    data: &std::path::Path,
    project_id: Uuid,
    run: &RunRecord,
) -> Result<bool, String> {
    let Some(artifact) = read_gate_artifact::<Q4EvidenceArtifact>(
        data,
        project_id,
        &run.gate_evidence,
        WorkflowGate::Q4,
        "Q4-VALIDATION.json",
    )
    .map_err(|_| "Q4 evidence unavailable")?
    else {
        return Ok(true);
    };
    Ok(artifact.version == 1
        && artifact.project_id == run.project_id
        && artifact_run_matches(run, &artifact.run_id)
        && artifact.target_repository_id == run.target_repository_id.as_deref().unwrap_or_default()
        && artifact.valid())
}

fn optional_q5_artifact_matches(
    data: &std::path::Path,
    project_id: Uuid,
    run: &RunRecord,
) -> Result<bool, String> {
    let Some(artifact) = read_gate_artifact::<Q5EvidenceArtifact>(
        data,
        project_id,
        &run.gate_evidence,
        WorkflowGate::Q5,
        "Q5-SOURCE-MAP.json",
    )
    .map_err(|_| "Q5 evidence unavailable")?
    else {
        return Ok(true);
    };
    Ok(artifact.version == 1
        && artifact.project_id == run.project_id
        && artifact_run_matches(run, &artifact.run_id)
        && artifact.target_repository_id == run.target_repository_id.as_deref().unwrap_or_default()
        && artifact.valid_for(run))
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
    Ok(artifact.version == 1
        && artifact.project_id == run.project_id
        && artifact_run_matches(run, &artifact.run_id)
        && artifact.target_repository_id == run.target_repository_id.as_deref().unwrap_or_default()
        && run.pilot_evidence.as_ref() == Some(&artifact.evidence))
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

#[cfg(unix)]
mod disk {
    use super::*;
    use crate::session_disk::{
        create_parents, no_extended_acl, open_private, private, private_dir,
    };
    use std::{
        fs::{self, File, OpenOptions},
        io::{Read, Write},
        os::{
            fd::AsRawFd,
            unix::fs::{MetadataExt, OpenOptionsExt},
        },
        path::{Path, PathBuf},
    };

    const MAX_RUN_BYTES: u64 = 64 * 1024;
    const MAX_RUNS_PER_PROJECT: usize = 1000;

    struct Store {
        dir: PathBuf,
        _lock: File,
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
            loop {
                if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) } == 0 {
                    break;
                }
                if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                    return Err(RunError::Storage);
                }
            }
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
            File::open(&self.dir)
                .and_then(|dir| dir.sync_all())
                .map_err(|_| RunError::Storage)
        }
    }

    fn checked_private_dir(path: &Path) -> Result<bool, RunError> {
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(_) => return Err(RunError::Storage),
        };
        if !private(&metadata, true) {
            return Err(RunError::Storage);
        }
        let dir = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
            .open(path)
            .map_err(|_| RunError::Storage)?;
        if !no_extended_acl(&dir) {
            return Err(RunError::Storage);
        }
        Ok(true)
    }

    fn recover_temporary(path: &Path, target: &Path) -> Result<(), RunError> {
        let mut file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .map_err(|_| RunError::Storage)?;
        let metadata = file.metadata().map_err(|_| RunError::Storage)?;
        if !metadata.is_file()
            || metadata.uid() != unsafe { libc::geteuid() }
            || metadata.mode() & 0o077 != 0
            || !(1..=2).contains(&metadata.nlink())
            || !no_extended_acl(&file)
        {
            return Err(RunError::Storage);
        }
        if metadata.nlink() == 2 {
            let target_file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(target)
                .map_err(|_| RunError::Storage)?;
            let target_metadata = target_file.metadata().map_err(|_| RunError::Storage)?;
            if target_metadata.nlink() != 2
                || target_metadata.dev() != metadata.dev()
                || target_metadata.ino() != metadata.ino()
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
        fs::remove_file(path).map_err(|_| RunError::Storage)?;
        File::open(path.parent().ok_or(RunError::Storage)?)
            .and_then(|dir| dir.sync_all())
            .map_err(|_| RunError::Storage)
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
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&temporary)
            .map_err(|_| RunError::Storage)?;
        if !private(&file.metadata().map_err(|_| RunError::Storage)?, false)
            || !no_extended_acl(&file)
        {
            return Err(RunError::Storage);
        }
        file.write_all(&bytes)
            .and_then(|_| file.sync_all())
            .map_err(|_| RunError::Storage)?;
        fs::hard_link(&temporary, &target).map_err(|_| RunError::Storage)?;
        fs::remove_file(&temporary).map_err(|_| RunError::Storage)?;
        File::open(&store.dir)
            .and_then(|dir| dir.sync_all())
            .map_err(|_| RunError::Storage)?;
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
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&temporary)
            .map_err(|_| RunError::Storage)?;
        if !private(&file.metadata().map_err(|_| RunError::Storage)?, false)
            || !no_extended_acl(&file)
        {
            return Err(RunError::Storage);
        }
        file.write_all(&bytes)
            .and_then(|_| file.sync_all())
            .map_err(|_| RunError::Storage)?;
        fs::rename(&temporary, &target).map_err(|_| RunError::Storage)?;
        File::open(&store.dir)
            .and_then(|dir| dir.sync_all())
            .map_err(|_| RunError::Storage)?;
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

        fn run(phase: WorkflowPhase, status: WorkflowStatus, approved: bool) -> RunRecord {
            let project_id = Uuid::new_v4();
            let past_g2 = matches!(
                phase,
                WorkflowPhase::Pilot
                    | WorkflowPhase::Expansion
                    | WorkflowPhase::L0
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
                run.decisions.push(GateDecision {
                    id: Uuid::new_v4().to_string(),
                    gate: WorkflowGate::G1,
                    actor: DecisionActor::BusinessSpecialist,
                    outcome: DecisionOutcome::Accepted,
                    decided_at_ms: 1,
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

            incomplete.gate_evidence.push(GateEvidenceRef {
                gate: WorkflowGate::G1,
                artifact_name: "G1-DESIGN.md".into(),
                artifact_revision: Uuid::new_v4().to_string(),
            });
            incomplete.decisions.push(GateDecision {
                id: Uuid::new_v4().to_string(),
                gate: WorkflowGate::G1,
                actor: DecisionActor::BusinessSpecialist,
                outcome: DecisionOutcome::Accepted,
                decided_at_ms: 2,
            });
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

#[cfg(not(unix))]
mod disk {
    use super::*;
    use std::path::Path;

    pub(super) fn create(_: &Path, _: Uuid, _: RunRecord) -> Result<(RunRecord, bool), RunError> {
        Err(RunError::Storage)
    }

    pub(super) fn list(_: &Path, _: Uuid, _: Option<&str>, _: usize) -> Result<RunPage, RunError> {
        Err(RunError::Storage)
    }

    pub(super) fn get(_: &Path, _: Uuid, _: Uuid) -> Result<Option<RunRecord>, RunError> {
        Err(RunError::Storage)
    }

    pub(super) fn update(
        _: &Path,
        _: Uuid,
        _: Uuid,
        _: CheckpointUpdate,
    ) -> Result<RunRecord, RunError> {
        Err(RunError::Storage)
    }

    pub(super) fn latest(_: &Path, _: Uuid) -> Result<Option<RunRecord>, RunError> {
        Err(RunError::Storage)
    }
}
