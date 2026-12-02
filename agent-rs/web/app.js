"use strict";

(() => {
  const MAX_SOURCE_BYTES = 4 * 1024 * 1024;
  const MAX_SOURCE_RECORD_BYTES = MAX_SOURCE_BYTES * 6 + 1024;
  const MAX_ARTIFACT_BYTES = 512 * 1024;
  const MAX_ARTIFACT_RECORD_BYTES = MAX_ARTIFACT_BYTES * 6 + 4096;
  const IMS_PHASES = new Set(["g0", "g1", "handoff", "g2", "pilot", "expansion", "l0", "q4_q5", "acceptance"]);
  const IMS_GATES = new Set(["g0", "g1", "g2", "g3", "expansion", "l0", "q4", "q5", "delivery"]);
  const IMS_STATUSES = new Set(["in_progress", "waiting_for_user", "needs_correction", "blocked", "complete"]);
  const token = document.getElementById("token");
  const repository = document.getElementById("repository");
  const message = document.getElementById("message");
  const form = document.getElementById("chat-form");
  const send = document.getElementById("send");
  const stopChat = document.getElementById("stop-chat");
  const chatProgress = document.getElementById("chat-progress");
  const chatDraft = document.getElementById("chat-draft");
  const sessionApproval = document.getElementById("session-approval");
  const revokeApproval = document.getElementById("revoke-approval");
  const conversation = document.getElementById("conversation");
  const status = document.getElementById("status");
  const stopModelm8 = document.getElementById("stop-modelm8");
  const stopModelm8Status = document.getElementById("stop-modelm8-status");
  const modelm8Key = document.getElementById("modelm8-key");
  const startModelm8Key = document.getElementById("start-modelm8-key");
  const startModelm8KeyStatus = document.getElementById("start-modelm8-key-status");
  const newSession = document.getElementById("new-session");
  const newCopilot = document.getElementById("new-copilot");
  const copilotModel = document.getElementById("copilot-model");
  const copilotMode = document.getElementById("copilot-mode");
  const loadCopilotStatus = document.getElementById("load-copilot-status");
  const copilotStatus = document.getElementById("copilot-status");
  const copilotAuth = document.getElementById("copilot-auth");
  const copilotPat = document.getElementById("copilot-pat");
  const clearCopilot = document.getElementById("clear-copilot");
  const readModel = document.getElementById("read-model");
  const loadModels = document.getElementById("load-models");
  const models = document.getElementById("models");
  const selectModel = document.getElementById("select-model");
  const currentModel = document.getElementById("current-model");
  const modelStatus = document.getElementById("model-status");
  const reviewModelId = document.getElementById("review-model-id");
  const reviewModel = document.getElementById("review-model");
  const reviewStatus = document.getElementById("review-status");
  const reviewResult = document.getElementById("review-result");
  const loadProjects = document.getElementById("load-projects");
  const projects = document.getElementById("projects");
  const moreProjects = document.getElementById("more-projects");
  const selectProject = document.getElementById("select-project");
  const currentProject = document.getElementById("current-project");
  const projectStatus = document.getElementById("project-status");
  const projectName = document.getElementById("project-name");
  const createProject = document.getElementById("create-project");
  const abandonProject = document.getElementById("abandon-project");
  const creationStatus = document.getElementById("creation-status");
  const loadImsProjects = document.getElementById("load-ims-projects");
  const imsProjectList = document.getElementById("ims-project-list");
  const moreImsProjects = document.getElementById("more-ims-projects");
  const imsProjectStatus = document.getElementById("ims-project-status");
  const imsProjectDetail = document.getElementById("ims-project-detail");
  const imsProjectTitle = document.getElementById("ims-project-title");
  const imsProjectSummary = document.getElementById("ims-project-summary");
  const imsProjectNext = document.getElementById("ims-project-next");
  const imsRuns = document.getElementById("ims-runs");
  const imsRunStatus = document.getElementById("ims-run-status");
  const imsWorkspace = document.getElementById("ims-workspace");
  const imsSourceFile = document.getElementById("ims-source-file");
  const imsImportSource = document.getElementById("ims-import-source");
  const imsAbandonSource = document.getElementById("ims-abandon-source");
  const imsSourceStatus = document.getElementById("ims-source-status");
  const imsLoadSources = document.getElementById("ims-load-sources");
  const imsPlanSource = document.getElementById("ims-plan-source");
  const imsSourceChoices = document.getElementById("ims-source-choices");
  const imsTargetRepository = document.getElementById("ims-target-repository");
  const imsCreateRun = document.getElementById("ims-create-run");
  const imsRerunPanel = document.getElementById("ims-rerun-panel");
  const imsRerunSource = document.getElementById("ims-rerun-source");
  const imsRerunPhase = document.getElementById("ims-rerun-phase");
  const imsRerunCompare = document.getElementById("ims-rerun-compare");
  const imsRerunSourceDiff = document.getElementById("ims-rerun-source-diff");
  const imsRerunExpected = document.getElementById("ims-rerun-expected");
  const imsRerunCurrent = document.getElementById("ims-rerun-current");
  const imsRerunPrompt = document.getElementById("ims-rerun-prompt");
  const imsRerunConfirm = document.getElementById("ims-rerun-confirm");
  const imsCreateRerun = document.getElementById("ims-create-rerun");
  const imsRerunStatus = document.getElementById("ims-rerun-status");
  const imsAbandonRun = document.getElementById("ims-abandon-run");
  const imsWorkflowStatus = document.getElementById("ims-workflow-status");
  const imsG0Stage = document.getElementById("ims-g0-stage");
  const imsG0Parameters = document.getElementById("ims-g0-parameters");
  const imsG0Extract = document.getElementById("ims-g0-extract");
  const imsG0Methodology = document.getElementById("ims-g0-methodology");
  const imsG0Repositories = document.getElementById("ims-g0-repositories");
  const imsG0Notes = document.getElementById("ims-g0-notes");
  const imsSaveG0 = document.getElementById("ims-save-g0");
  const imsSubmitG0 = document.getElementById("ims-submit-g0");
  const imsG1Stage = document.getElementById("ims-g1-stage");
  const imsG1Design = document.getElementById("ims-g1-design");
  const imsSaveG1 = document.getElementById("ims-save-g1");
  const imsApproveG1 = document.getElementById("ims-approve-g1");
  const imsRejectG1 = document.getElementById("ims-reject-g1");
  const imsG2Stage = document.getElementById("ims-g2-stage");
  const imsBindChat = document.getElementById("ims-bind-chat");
  const imsBindChatStatus = document.getElementById("ims-bind-chat-status");
  const imsG2TargetRepository = document.getElementById("ims-g2-target-repository");
  const imsG2RepositoryConfirmed = document.getElementById("ims-g2-repository-confirmed");
  const imsG2EmptyConfirmed = document.getElementById("ims-g2-empty-confirmed");
  const imsG2Languages = document.getElementById("ims-g2-languages");
  const imsG2RootKey = document.getElementById("ims-g2-root-key");
  const imsG2RootValue = document.getElementById("ims-g2-root-value");
  const imsG2SmokeSymbol = document.getElementById("ims-g2-smoke-symbol");
  const imsG2ScopeLocked = document.getElementById("ims-g2-scope-locked");
  const imsG2Prompt = document.getElementById("ims-g2-prompt");
  const imsStartG2 = document.getElementById("ims-start-g2");
  const imsG2ActiveControls = document.getElementById("ims-g2-active-controls");
  const imsG2SmokePath = document.getElementById("ims-g2-smoke-path");
  const imsG2SmokeLinked = document.getElementById("ims-g2-smoke-linked");
  const imsG2AllLanguages = document.getElementById("ims-g2-all-languages");
  const imsG2FixtureRemoved = document.getElementById("ims-g2-fixture-removed");
  const imsSaveG2 = document.getElementById("ims-save-g2");
  const imsApproveG2 = document.getElementById("ims-approve-g2");
  const imsPilotStage = document.getElementById("ims-pilot-stage");
  const imsPilotArea = document.getElementById("ims-pilot-area");
  const imsPilotDetails = document.getElementById("ims-pilot-details");
  const imsPilotOverview = document.getElementById("ims-pilot-overview");
  const imsPilotModelsReviewed = document.getElementById("ims-pilot-models-reviewed");
  const imsPilotFindingsResolved = document.getElementById("ims-pilot-findings-resolved");
  const imsPilotBreakdownsLinked = document.getElementById("ims-pilot-breakdowns-linked");
  const imsPilotTranslations = document.getElementById("ims-pilot-translations");
  const imsPilotDocuments = document.getElementById("ims-pilot-documents");
  const imsPilotHandoffs = document.getElementById("ims-pilot-handoffs");
  const imsPilotClientReviewed = document.getElementById("ims-pilot-client-reviewed");
  const imsPilotSourceFidelity = document.getElementById("ims-pilot-source-fidelity");
  const imsPilotReviewNotes = document.getElementById("ims-pilot-review-notes");
  const imsPilotStatus = document.getElementById("ims-pilot-status");
  const imsPilotPrompt = document.getElementById("ims-pilot-prompt");
  const imsSavePilot = document.getElementById("ims-save-pilot");
  const imsSubmitPilot = document.getElementById("ims-submit-pilot");
  const imsResumePilot = document.getElementById("ims-resume-pilot");
  const imsRejectPilot = document.getElementById("ims-reject-pilot");
  const imsApprovePilot = document.getElementById("ims-approve-pilot");
  const imsExpansionStage = document.getElementById("ims-expansion-stage");
  const imsExpansionPlannedAreas = document.getElementById("ims-expansion-planned-areas");
  const imsLoadExpansion = document.getElementById("ims-load-expansion");
  const imsExpansionAreaName = document.getElementById("ims-expansion-area-name");
  const imsExpansionPrompt = document.getElementById("ims-expansion-prompt");
  const imsExpansionDisposition = document.getElementById("ims-expansion-disposition");
  const imsExpansionModelControls = document.getElementById("ims-expansion-model-controls");
  const imsExpansionDetails = document.getElementById("ims-expansion-details");
  const imsExpansionOverview = document.getElementById("ims-expansion-overview");
  const imsExpansionReason = document.getElementById("ims-expansion-reason");
  const imsSaveExpansionArea = document.getElementById("ims-save-expansion-area");
  const imsExpansionAreaList = document.getElementById("ims-expansion-area-list");
  const imsExpansionStatus = document.getElementById("ims-expansion-status");
  const imsApproveExpansion = document.getElementById("ims-approve-expansion");
  const imsExpansionChecks = [
    {tool: "review_process_model", key: "review"},
    {tool: "verify_handoffs", key: "handoffs"},
    {tool: "verify_document_links", key: "documents"},
    {tool: "list_untranslated_symbols", key: "translations"},
  ].map(check => ({
    ...check,
    passed: document.getElementById(`ims-expansion-${check.key}-passed`),
    result: document.getElementById(`ims-expansion-${check.key}-result`),
    exception: document.getElementById(`ims-expansion-${check.key}-exception`),
  }));
  const imsL0Stage = document.getElementById("ims-l0-stage");
  const imsL0Model = document.getElementById("ims-l0-model");
  const imsL0Prompt = document.getElementById("ims-l0-prompt");
  const imsLoadL0 = document.getElementById("ims-load-l0");
  const imsL0BreakdownsPassed = document.getElementById("ims-l0-breakdowns-passed");
  const imsL0Breakdowns = document.getElementById("ims-l0-breakdowns");
  const imsL0BreakdownsException = document.getElementById("ims-l0-breakdowns-exception");
  const imsL0NavigationPassed = document.getElementById("ims-l0-navigation-passed");
  const imsL0Navigation = document.getElementById("ims-l0-navigation");
  const imsL0NavigationException = document.getElementById("ims-l0-navigation-exception");
  const imsL0Status = document.getElementById("ims-l0-status");
  const imsSaveL0 = document.getElementById("ims-save-l0");
  const imsQ4Q5Stage = document.getElementById("ims-q4q5-stage");
  const imsQ4Q5Prompt = document.getElementById("ims-q4q5-prompt");
  const imsQ5SourceList = document.getElementById("ims-q5-source-list");
  const imsQ5SourceMap = document.getElementById("ims-q5-source-map");
  const imsQ4Q5Status = document.getElementById("ims-q4q5-status");
  const imsLoadQ4Q5 = document.getElementById("ims-load-q4q5");
  const imsSubmitQ4Q5 = document.getElementById("ims-submit-q4q5");
  const imsQ4Checks = [
    {tool: "get_navigation_tree", key: "navigation"},
    {tool: "verify_process_coverage", key: "coverage"},
    {tool: "verify_handoffs", key: "handoffs"},
    {tool: "verify_document_links", key: "documents"},
    {tool: "list_orphan_symbols", key: "orphans"},
    {tool: "list_untranslated_symbols", key: "translations"},
  ].map(check => ({
    ...check,
    passed: document.getElementById(`ims-q4-${check.key}-passed`),
    result: document.getElementById(`ims-q4-${check.key}-result`),
    exception: document.getElementById(`ims-q4-${check.key}-exception`),
  }));
  const imsAcceptanceStage = document.getElementById("ims-acceptance-stage");
  const imsDeliverySummary = document.getElementById("ims-delivery-summary");
  const imsDeliveryHumanTasks = document.getElementById("ims-delivery-human-tasks");
  const imsDeliveryReviewNotes = document.getElementById("ims-delivery-review-notes");
  const imsDeliveryStatus = document.getElementById("ims-delivery-status");
  const imsLoadDelivery = document.getElementById("ims-load-delivery");
  const imsSubmitDelivery = document.getElementById("ims-submit-delivery");
  const imsRejectDelivery = document.getElementById("ims-reject-delivery");
  const imsApproveDelivery = document.getElementById("ims-approve-delivery");
  const loadArtifacts = document.getElementById("load-artifacts");
  const artifacts = document.getElementById("artifacts");
  const moreArtifacts = document.getElementById("more-artifacts");
  const viewArtifact = document.getElementById("view-artifact");
  const loadRevisions = document.getElementById("load-revisions");
  const revisions = document.getElementById("revisions");
  const moreRevisions = document.getElementById("more-revisions");
  const viewRevision = document.getElementById("view-revision");
  const artifactStatus = document.getElementById("artifact-status");
  const artifactContent = document.getElementById("artifact-content");
  const artifactEditName = document.getElementById("artifact-edit-name");
  const artifactEditSelected = document.getElementById("artifact-edit-selected");
  const artifactEditOpen = document.getElementById("artifact-edit-open");
  const artifactEditNew = document.getElementById("artifact-edit-new");
  const artifactDraftText = document.getElementById("artifact-draft");
  const artifactSave = document.getElementById("artifact-save");
  const artifactReconcile = document.getElementById("artifact-reconcile");
  const artifactComparison = document.getElementById("artifact-comparison");
  const artifactAcceptHead = document.getElementById("artifact-accept-head");
  const artifactShowDraft = document.getElementById("artifact-show-draft");
  const artifactDiscard = document.getElementById("artifact-discard");
  const artifactEditStatus = document.getElementById("artifact-edit-status");
  const loadSources = document.getElementById("load-sources");
  const sources = document.getElementById("sources");
  const moreSources = document.getElementById("more-sources");
  const viewSource = document.getElementById("view-source");
  const includeSource = document.getElementById("include-source");
  const sourceId = document.getElementById("source-id");
  const viewSourceId = document.getElementById("view-source-id");
  const sourceStatus = document.getElementById("source-status");
  const sourceContent = document.getElementById("source-content");
  const sourceFile = document.getElementById("source-file");
  const importSource = document.getElementById("import-source");
  const abandonSourceImport = document.getElementById("abandon-source-import");
  const importStatus = document.getElementById("import-status");
  const loadSessions = document.getElementById("load-sessions");
  const sessions = document.getElementById("sessions");
  const moreSessions = document.getElementById("more-sessions");
  const viewHistory = document.getElementById("view-history");
  const moreHistory = document.getElementById("more-history");
  const historyId = document.getElementById("history-id");
  const historyStatus = document.getElementById("history-status");
  const history = document.getElementById("history");
  const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
  let session = null;
  let generation = 0;
  let pending = null;
  let availableModels = new Set();
  let sessionReady = false;
  let availableSessions = new Set();
  let sessionCursor = null;
  let historyRead = null;
  let historyController = null;
  let historySelection = 0;
  let copilot = false;
  let copilotProvider = null;
  let sessionPat = null;
  let copilotPatSession = false;
  let availableProjects = new Set();
  let projectCursor = null;
  let projectBinding = undefined;
  let creation = null;
  let imsProjectPageCursor = null;
  let imsLibraryProjects = new Map();
  let imsProjectOpenButtons = new Set();
  let imsRunSelection = 0;
  let imsActiveProject = null;
  let imsActiveGeneration = 0;
  let imsActiveRun = null;
  let imsSources = new Set();
  let imsSelectedSources = new Set();
  let imsSourceNames = new Map();
  let imsSavedG1Text = null;
  let imsExpansionRunId = null;
  let imsExpansionAreas = { plannedAreas: [], areas: [] };
  let imsSourceSelection = 0;
  let imsUploadAttempt = null;
  let imsRunAttempt = null;
  let imsRerunSourceRun = null;
  let imsRerunComparison = null;
  let imsCheckpointPending = false;
  let availableArtifacts = new Map();
  let artifactCursor = null;
  let availableRevisions = new Set();
  let revisionCursor = null;
  let historyArtifact = null;
  let artifactSelection = 0;
  let artifactDraft = null;
  let artifactEditSelection = 0;
  let availableSources = new Set();
  let sourceCursor = null;
  let sourceSelection = 0;
  let fileSelection = 0;
  let sourceImport = null;
  let importController = null;
  let reviewController = null;
  let reviewSelection = 0;
  let openDecision = null;
  let activeChat = null;
  // Set while changes are approved in advance: the chat's session and token.
  let approvalGrant = null;
  // A handed over session whose approval has not been read yet.
  let handedOver = null;

  function legacyTextOnly() {
    return copilot && copilotProvider === "copilot-chat-only";
  }

  function controls() {
    stopModelm8.disabled = Boolean(pending) || !token.value;
    startModelm8Key.disabled = Boolean(pending) || !token.value;
    modelm8Key.disabled = Boolean(pending);
    send.disabled = Boolean(pending) || (copilotPatSession && sessionPat === null);
    stopChat.disabled = !activeChat;
    loadCopilotStatus.disabled = Boolean(pending) || !token.value;
    newCopilot.disabled = Boolean(pending);
    clearCopilot.disabled = Boolean(pending) || !copilot || !sessionReady;
    readModel.disabled = Boolean(pending) || !sessionReady;
    loadModels.disabled = Boolean(pending) || !sessionReady || (copilotPatSession && sessionPat === null);
    reviewModel.disabled = Boolean(pending) || !sessionReady ||
      !token.value || !uuid.test(repository.value) || !uuid.test(reviewModelId.value.trim());
    models.disabled = Boolean(pending) || availableModels.size === 0;
    selectModel.disabled = Boolean(pending) || availableModels.size === 0 ||
      (copilotPatSession && sessionPat === null);
    loadProjects.disabled = Boolean(pending) || !sessionReady || legacyTextOnly();
    projects.disabled = Boolean(pending) || legacyTextOnly() || availableProjects.size === 0;
    moreProjects.disabled = Boolean(pending) || legacyTextOnly() || projectCursor === null || availableProjects.size >= 5000;
    selectProject.disabled = Boolean(pending) || legacyTextOnly() || !sessionReady || projectBinding !== null ||
      availableProjects.size === 0;
    createProject.disabled = Boolean(pending) || !token.value;
    createProject.textContent = creation ? "Återuppta projekt" : "Skapa projekt";
    projectName.disabled = Boolean(pending) || Boolean(creation);
    abandonProject.disabled = Boolean(pending) || !creation;
    loadImsProjects.disabled = Boolean(pending) || !token.value;
    moreImsProjects.disabled = Boolean(pending) || !token.value || imsProjectPageCursor === null ||
      imsLibraryProjects.size >= 5000;
    for (const button of imsProjectOpenButtons) button.disabled = Boolean(pending) || !token.value;
    imsSourceFile.disabled = Boolean(pending) || !imsActiveProject || Boolean(imsUploadAttempt);
    imsImportSource.disabled = Boolean(pending) || !imsActiveProject ||
      (imsUploadAttempt ? !sameImsUploadContext(imsUploadAttempt) :
        !imsSourceFile.files || imsSourceFile.files.length !== 1);
    imsAbandonSource.disabled = Boolean(pending) || !imsUploadAttempt;
    imsLoadSources.disabled = Boolean(pending) || !imsActiveProject;
    imsPlanSource.disabled = Boolean(pending) || !imsActiveProject || imsSources.size === 0 || Boolean(imsRunAttempt);
    imsSourceChoices.querySelectorAll?.("input").forEach(input => {
      input.disabled = Boolean(pending) || !imsActiveProject || Boolean(imsRunAttempt);
    });
    imsTargetRepository.disabled = Boolean(pending) || !imsActiveProject || Boolean(imsRunAttempt) ||
      Boolean(imsActiveRun && imsActiveRun.status !== "complete");
    imsCreateRun.disabled = Boolean(pending) || !imsActiveProject ||
      Boolean(imsActiveRun && imsActiveRun.status !== "complete") ||
      (imsRunAttempt ? !sameImsRunContext(imsRunAttempt) :
        (!imsSources.has(imsPlanSource.value) ||
          (!uuid.test(imsTargetRepository.value.trim()) && imsTargetRepository.value.trim() !== "")));
    imsCreateRun.textContent = imsRunAttempt ? "Återuppta körningsförsök" : "Starta G0-körning";
    const rerunComparisonReady = rerunComparisonMatchesSelection();
    imsRerunSource.disabled = Boolean(pending) || !imsActiveProject || Boolean(imsRunAttempt);
    imsRerunPhase.disabled = Boolean(pending) || !imsRerunSourceRun || Boolean(imsRunAttempt);
    imsRerunCompare.disabled = Boolean(pending) || !imsActiveProject || !imsRerunSourceRun ||
      Boolean(imsRunAttempt) || !imsSources.has(imsPlanSource.value) ||
      [...imsSelectedSources].filter(id => id !== imsPlanSource.value).length > 64;
    for (const input of [imsRerunExpected, imsRerunCurrent, imsRerunConfirm]) {
      input.disabled = Boolean(pending) || !imsRerunSourceRun || Boolean(imsRunAttempt);
    }
    imsRerunPrompt.disabled = Boolean(pending) || !imsRerunSourceRun || !rerunComparisonReady ||
      !sessionReady || legacyTextOnly() || !uuid.test(imsTargetRepository.value.trim().toLowerCase()) ||
      repository.value.trim().toLowerCase() !== imsTargetRepository.value.trim().toLowerCase() ||
      projectBinding !== imsActiveProject;
    imsCreateRerun.disabled = Boolean(pending) || !imsRerunSourceRun || !rerunComparisonReady ||
      !imsRerunConfirm.checked || !imsRerunExpected.value.trim() || !imsRerunCurrent.value.trim() ||
      Boolean(imsRunAttempt) || !imsActiveProject ||
      Boolean(imsActiveRun && imsActiveRun.status !== "complete");
    imsAbandonRun.disabled = Boolean(pending) || !imsRunAttempt;
    imsSubmitG0.disabled = Boolean(pending) || !imsActiveRun || imsActiveRun.phase !== "g0" ||
      imsCheckpointPending || !imsG0Parameters.checked || !imsG0Extract.checked ||
      !imsG0Methodology.checked || !imsG0Repositories.checked || !imsG0Notes.value.trim();
    imsSaveG0.disabled = Boolean(pending) || !imsActiveRun || imsActiveRun.phase !== "g0" ||
      imsCheckpointPending || !imsG0Notes.value.trim();
    const g1Ready = imsActiveRun && imsActiveRun.phase === "g1" && !imsCheckpointPending;
    imsG1Design.readOnly = Boolean(pending) || !g1Ready;
    imsSaveG1.disabled = Boolean(pending) || !g1Ready || !imsG1Design.value.trim();
    const g1Saved = g1Ready && imsSavedG1Text === imsG1Design.value &&
      Boolean(workflowEvidence(imsActiveRun, "g1", "G1-DESIGN.md"));
    imsApproveG1.disabled = Boolean(pending) || !g1Saved;
    imsRejectG1.disabled = Boolean(pending) || !g1Saved;
    const g2Target = imsG2TargetRepository.value.trim().toLowerCase();
    const g2Editable = imsActiveRun &&
      (imsActiveRun.phase === "handoff" || imsActiveRun.phase === "g2") &&
      !imsCheckpointPending;
    const g2Setup = g2Editable ? g2SetupFromForm(g2Target) : null;
    const g2SetupValid = Boolean(g2Editable) && uuid.test(g2Target) &&
      g2Target === g2Target.toLowerCase() && validG2Setup(g2Setup);
    imsG2TargetRepository.disabled = Boolean(pending) || !imsActiveRun ||
      imsActiveRun.phase !== "handoff" || Boolean(imsActiveRun.targetRepositoryId);
    for (const input of [
      imsG2RepositoryConfirmed, imsG2EmptyConfirmed, imsG2Languages, imsG2RootKey,
      imsG2RootValue, imsG2SmokeSymbol, imsG2ScopeLocked,
    ]) input.disabled = Boolean(pending) || !g2Editable;
    imsBindChat.disabled = Boolean(pending) || !sessionReady || legacyTextOnly() ||
      !uuid.test(g2Target) || repository.value.trim().toLowerCase() !== g2Target ||
      projectBinding === imsActiveProject ||
      (projectBinding !== null && projectBinding !== undefined && projectBinding !== imsActiveProject);
    imsG2Prompt.disabled = Boolean(pending) || !imsActiveRun ||
      !sessionReady || !["handoff", "g2"].includes(imsActiveRun.phase) ||
      !uuid.test(g2Target) || repository.value.trim().toLowerCase() !== g2Target;
    imsStartG2.disabled = Boolean(pending) || !imsActiveRun || imsActiveRun.phase !== "handoff" ||
      !g2SetupValid || !g2Setup.repositoryConfirmed || !g2Setup.emptyRepositoryConfirmed;
    const g2Active = Boolean(imsActiveRun && imsActiveRun.phase === "g2" && !imsCheckpointPending);
    imsSaveG2.disabled = Boolean(pending) || !g2Active || !g2SetupValid;
    imsApproveG2.disabled = Boolean(pending) || !g2Active || !g2SetupValid ||
      !g2SetupComplete(g2Setup, g2Target);
    const pilotActive = Boolean(imsActiveRun && imsActiveRun.phase === "pilot" && !imsCheckpointPending);
    const pilotEvidence = pilotActive ? pilotEvidenceFromForm() : null;
    const pilotValid = Boolean(pilotActive && validPilotEvidence(pilotEvidence));
    const pilotReady = pilotValid && pilotReadyForReview(pilotEvidence);
    const pilotDone = pilotValid && pilotComplete(pilotEvidence);
    for (const input of [
      imsPilotArea, imsPilotDetails, imsPilotOverview, imsPilotModelsReviewed,
      imsPilotFindingsResolved, imsPilotBreakdownsLinked, imsPilotTranslations,
      imsPilotDocuments, imsPilotHandoffs, imsPilotClientReviewed,
      imsPilotSourceFidelity, imsPilotReviewNotes,
    ]) input.disabled = Boolean(pending) || !pilotActive;
    imsPilotPrompt.disabled = Boolean(pending) || !pilotActive ||
      imsActiveRun.status !== "in_progress" || !imsPilotArea.value.trim() ||
      !sessionReady || legacyTextOnly() || !uuid.test(g2Target) ||
      repository.value.trim().toLowerCase() !== g2Target || projectBinding !== imsActiveRun.projectId;
    imsSavePilot.disabled = Boolean(pending) || !pilotValid || imsActiveRun.status !== "in_progress";
    imsSubmitPilot.disabled = Boolean(pending) || !pilotReady || imsActiveRun.status !== "in_progress";
    imsResumePilot.disabled = Boolean(pending) || !pilotValid || imsActiveRun.status !== "needs_correction";
    imsRejectPilot.disabled = Boolean(pending) || !pilotValid ||
      imsActiveRun.status !== "waiting_for_user" || !pilotEvidence.clientReviewed ||
      !pilotEvidence.reviewNotes.trim();
    imsApprovePilot.disabled = Boolean(pending) || !pilotDone ||
      imsActiveRun.status !== "waiting_for_user";
    const expansionActive = Boolean(imsActiveRun && imsActiveRun.phase === "expansion" &&
      imsActiveRun.status === "in_progress" && !imsCheckpointPending);
    const expansionDraft = imsActiveRun
      ? expansionArtifactFromForm(imsActiveRun, upsertExpansionArea(imsExpansionAreas.areas, expansionAreaFromForm()))
      : null;
    const expansionDraftValid = Boolean(expansionActive && validExpansionArtifact(expansionDraft, imsActiveRun));
    const expansionEvidence = imsActiveRun && workflowEvidence(imsActiveRun, "expansion", "IMS-EXPANSION.json");
    const plannedAreas = plannedAreasFromForm();
    const expansionComplete = Boolean(expansionDraftValid && plannedAreas.length === expansionDraft.areas.length &&
      plannedAreas.every(area => expansionDraft.areas.some(item => item.name === area)) && expansionEvidence);
    imsExpansionStage.hidden = !imsActiveRun || imsActiveRun.phase !== "expansion";
    imsExpansionModelControls.hidden = imsExpansionDisposition.value !== "completed";
    imsExpansionPrompt.disabled = Boolean(pending) || !expansionActive ||
      imsActiveRun.status !== "in_progress" || !imsExpansionAreaName.value.trim() ||
      !sessionReady || legacyTextOnly() || !uuid.test(g2Target) ||
      repository.value.trim().toLowerCase() !== g2Target || projectBinding !== imsActiveRun.projectId;
    for (const input of [
      imsExpansionPlannedAreas, imsExpansionAreaName, imsExpansionDisposition,
      imsExpansionDetails, imsExpansionOverview, imsExpansionReason,
      ...imsExpansionChecks.flatMap(check => [check.passed, check.result, check.exception]),
    ]) input.disabled = Boolean(pending) || !expansionActive;
    imsLoadExpansion.disabled = Boolean(pending) || !imsActiveRun || !expansionEvidence;
    imsSaveExpansionArea.disabled = Boolean(pending) || !expansionDraftValid ||
      !plannedAreas.includes(imsExpansionAreaName.value.trim());
    imsApproveExpansion.disabled = Boolean(pending) || !expansionComplete;
    const l0Active = Boolean(imsActiveRun && imsActiveRun.phase === "l0" &&
      imsActiveRun.status === "in_progress" && !imsCheckpointPending);
    const l0Evidence = imsActiveRun && workflowEvidence(imsActiveRun, "l0", "L0-DELIVERY.json");
    const l0Artifact = imsActiveRun ? l0ArtifactFromForm(imsActiveRun) : null;
    const l0Ready = Boolean(l0Active && validL0Artifact(l0Artifact, imsActiveRun));
    imsL0Stage.hidden = !imsActiveRun || imsActiveRun.phase !== "l0";
    imsL0Prompt.disabled = Boolean(pending) || !l0Active || !sessionReady || legacyTextOnly() ||
      !uuid.test(g2Target) || repository.value.trim().toLowerCase() !== g2Target ||
      projectBinding !== imsActiveRun.projectId;
    for (const input of [
      imsL0Model, imsL0BreakdownsPassed, imsL0Breakdowns, imsL0BreakdownsException,
      imsL0NavigationPassed, imsL0Navigation, imsL0NavigationException,
    ]) input.disabled = Boolean(pending) || !l0Active;
    imsLoadL0.disabled = Boolean(pending) || !imsActiveRun || !l0Evidence;
    imsSaveL0.disabled = Boolean(pending) || !l0Ready;
    const q4q5Active = Boolean(imsActiveRun && imsActiveRun.phase === "q4_q5" &&
      imsActiveRun.status === "in_progress" && !imsCheckpointPending);
    const q4Artifact = imsActiveRun ? q4ArtifactFromForm(imsActiveRun) : null;
    const q5Artifact = imsActiveRun ? q5ArtifactFromForm(imsActiveRun) : null;
    const q4q5Ready = Boolean(q4q5Active && validQ4Artifact(q4Artifact, imsActiveRun) &&
      validQ5Artifact(q5Artifact, imsActiveRun));
    const q4Evidence = imsActiveRun && workflowEvidence(imsActiveRun, "q4", "Q4-VALIDATION.json");
    const q5Evidence = imsActiveRun && workflowEvidence(imsActiveRun, "q5", "Q5-SOURCE-MAP.json");
    imsQ4Q5Stage.hidden = !imsActiveRun || imsActiveRun.phase !== "q4_q5";
    imsQ4Q5Prompt.disabled = Boolean(pending) || !q4q5Active || !sessionReady || legacyTextOnly() ||
      !uuid.test(g2Target) || repository.value.trim().toLowerCase() !== g2Target ||
      projectBinding !== imsActiveRun.projectId;
    for (const input of [
      imsQ5SourceMap, ...imsQ4Checks.flatMap(check => [check.passed, check.result, check.exception]),
    ]) input.disabled = Boolean(pending) || !q4q5Active;
    imsQ5SourceList.textContent = imsActiveRun ? sourceIdsForRun(imsActiveRun).join("\n") : "";
    imsLoadQ4Q5.disabled = Boolean(pending) || !imsActiveRun || !q4Evidence || !q5Evidence;
    imsSubmitQ4Q5.disabled = Boolean(pending) || !q4q5Ready;
    const acceptanceActive = Boolean(imsActiveRun && imsActiveRun.phase === "acceptance" &&
      !imsCheckpointPending && imsActiveRun.status !== "complete");
    const deliveryEvidence = imsActiveRun && workflowEvidence(imsActiveRun, "delivery", "IMS-DELIVERY.json");
    const deliveryArtifact = imsActiveRun ? deliveryArtifactFromForm(imsActiveRun) : null;
    const deliveryReady = Boolean(acceptanceActive && validDeliveryArtifact(deliveryArtifact, imsActiveRun));
    imsAcceptanceStage.hidden = !imsActiveRun || imsActiveRun.phase !== "acceptance";
    for (const input of [imsDeliverySummary, imsDeliveryHumanTasks, imsDeliveryReviewNotes]) {
      input.disabled = Boolean(pending) || !acceptanceActive;
    }
    imsLoadDelivery.disabled = Boolean(pending) || !imsActiveRun || !deliveryEvidence;
    imsSubmitDelivery.disabled = Boolean(pending) || !deliveryReady ||
      !["in_progress", "needs_correction"].includes(imsActiveRun.status);
    imsRejectDelivery.disabled = Boolean(pending) || !deliveryReady ||
      imsActiveRun.status !== "waiting_for_user" || !imsDeliveryReviewNotes.value.trim();
    imsApproveDelivery.disabled = Boolean(pending) || !deliveryReady ||
      imsActiveRun.status !== "waiting_for_user";
    loadArtifacts.disabled = Boolean(pending) || legacyTextOnly() || !sessionReady || typeof projectBinding !== "string";
    artifacts.disabled = Boolean(pending) || legacyTextOnly() || availableArtifacts.size === 0;
    moreArtifacts.disabled = Boolean(pending) || legacyTextOnly() || artifactCursor === null || availableArtifacts.size >= 5000;
    viewArtifact.disabled = Boolean(pending) || legacyTextOnly() || availableArtifacts.size === 0;
    loadRevisions.disabled = Boolean(pending) || legacyTextOnly() || !availableArtifacts.has(artifacts.value);
    revisions.disabled = Boolean(pending) || legacyTextOnly() || historyArtifact !== artifacts.value || availableRevisions.size === 0;
    moreRevisions.disabled = Boolean(pending) || legacyTextOnly() || historyArtifact !== artifacts.value ||
      revisionCursor === null || availableRevisions.size >= 5000;
    viewRevision.disabled = Boolean(pending) || legacyTextOnly() || historyArtifact !== artifacts.value ||
      !availableRevisions.has(revisions.value);
    const editAvailable = !pending && !legacyTextOnly() && sessionReady && typeof projectBinding === "string";
    artifactEditName.disabled = !editAvailable || Boolean(artifactDraft);
    artifactEditSelected.disabled = !editAvailable || Boolean(artifactDraft) || !availableArtifacts.has(artifacts.value);
    artifactEditOpen.disabled = !editAvailable || Boolean(artifactDraft) || !validArtifactName(artifactEditName.value);
    artifactEditNew.disabled = artifactEditOpen.disabled;
    artifactDraftText.readOnly = Boolean(pending) || !artifactDraft || artifactDraft.state === "suspended";
    artifactSave.disabled = !editAvailable || !sameArtifactDraftContext(artifactDraft) || artifactDraft.state !== "ready";
    artifactReconcile.disabled = !editAvailable || !sameArtifactDraftContext(artifactDraft) || artifactDraft.state !== "reconcile";
    artifactAcceptHead.disabled = artifactReconcile.disabled || !artifactDraft.comparison;
    artifactShowDraft.disabled = Boolean(pending) || legacyTextOnly() || !artifactDraft || artifactDraft.state !== "suspended";
    artifactDiscard.disabled = Boolean(pending) || !artifactDraft;
    loadSources.disabled = Boolean(pending) || legacyTextOnly() || !sessionReady || typeof projectBinding !== "string";
    sources.disabled = Boolean(pending) || legacyTextOnly() || availableSources.size === 0;
    moreSources.disabled = Boolean(pending) || legacyTextOnly() || sourceCursor === null || availableSources.size >= 5000;
    viewSource.disabled = Boolean(pending) || legacyTextOnly() || !availableSources.has(sources.value);
    includeSource.disabled = Boolean(pending) || legacyTextOnly() || !sessionReady ||
      typeof projectBinding !== "string" || !availableSources.has(sources.value);
    sourceId.disabled = Boolean(pending) || legacyTextOnly() || !sessionReady || typeof projectBinding !== "string";
    viewSourceId.disabled = sourceId.disabled || !uuid.test(sourceId.value) || sourceId.value !== sourceId.value.toLowerCase();
    sourceFile.disabled = Boolean(pending) || legacyTextOnly() || !sessionReady || typeof projectBinding !== "string" || Boolean(sourceImport);
    importSource.disabled = Boolean(pending) || legacyTextOnly() || !sessionReady || typeof projectBinding !== "string" ||
      (sourceImport ? !sameImportContext(sourceImport) : !sourceFile.files || sourceFile.files.length !== 1);
    importSource.textContent = sourceImport ? "Återuppta import" : "Importera vald fil";
    abandonSourceImport.disabled = Boolean(pending) || !sourceImport;
    loadSessions.disabled = Boolean(pending) || !token.value || !uuid.test(repository.value);
    sessions.disabled = Boolean(pending) || availableSessions.size === 0;
    historyId.disabled = Boolean(pending);
    moreSessions.disabled = Boolean(pending) || sessionCursor === null || availableSessions.size >= 5000;
    viewHistory.disabled = Boolean(pending) || !token.value || !uuid.test(repository.value) ||
      (availableSessions.size === 0 && !historyId.value.trim());
    moreHistory.disabled = Boolean(pending) || !historyRead || historyRead.cursor === null ||
      historyRead.count >= 256;
  }

  function reset() {
    suspendArtifactDraft();
    generation += 1;
    // Leaving a session stops its answer and denies the change it was asking about.
    if (activeChat) stopTurn(activeChat).catch(() => {});
    activeChat = null;
    if (openDecision) openDecision(false);
    // A session that is left asks again.
    if (approvalGrant) endApproval(approvalGrant).catch(() => {});
    showSessionApproval(null);
    if (handedOver) endApproval(handedOver).catch(() => {});
    handedOver = null;
    if (pending) pending.abort();
    pending = null;
    reviewController = null;
    reviewSelection += 1;
    reviewModelId.value = "";
    reviewStatus.textContent = "";
    reviewResult.textContent = "";
    chatProgress.textContent = "";
    showDraft("");
    if (creation && !creation.uncertain) creation = null;
    creationStatus.textContent = creation
      ? "Ett tidigare projektskapande har okänt utfall. Återuppta med samma nyckel eller överge uttryckligen; ett nytt försök kan skapa en dubblett."
      : "";
    session = null;
    sessionReady = false;
    copilot = false;
    copilotProvider = null;
    sessionPat = null;
    copilotPatSession = false;
    copilotPat.value = "";
    copilotStatus.textContent = "Copilot-konfigurationen har inte kontrollerats.";
    availableModels = new Set();
    models.replaceChildren();
    currentModel.textContent = "Aktuell modell: okänd";
    modelStatus.textContent = "";
    availableProjects = new Set();
    projectCursor = null;
    projectBinding = undefined;
    projects.replaceChildren();
    currentProject.textContent = "Aktuellt projekt: okänt";
    projectStatus.textContent = "";
    clearArtifacts();
    clearSources();
    sourceId.value = "";
    fileSelection += 1;
    sourceFile.value = "";
    if (sourceImport && !sourceImport.uncertain) sourceImport = null;
    importStatus.textContent = sourceImport
      ? `Importens utfall är okänt (käll-ID ${sourceImport.id}). Kontexten har ändrats; kontrollera källan och överge försöket innan en ny import.`
      : "";
    availableSessions = new Set();
    sessionCursor = null;
    sessions.replaceChildren();
    historyId.value = "";
    clearHistory();
    historyStatus.textContent = "";
    conversation.replaceChildren();
    message.value = "";
    status.textContent = "";
    stopModelm8Status.textContent = "";
    modelm8Key.value = "";
    startModelm8KeyStatus.textContent = "";
    controls();
  }

  function clearImsLibrary() {
    imsRunSelection += 1;
    imsActiveProject = null;
    imsActiveRun = null;
    imsSources = new Set();
    imsSelectedSources = new Set();
    imsSourceNames = new Map();
    imsSavedG1Text = null;
    imsProjectPageCursor = null;
    imsLibraryProjects = new Map();
    imsProjectOpenButtons = new Set();
    imsProjectList.replaceChildren();
    imsProjectDetail.hidden = true;
    imsProjectTitle.textContent = "";
    imsProjectSummary.textContent = "";
    imsProjectNext.textContent = "";
    imsRuns.replaceChildren();
    imsRerunSource.replaceChildren();
    imsRerunSourceRun = null;
    imsRerunComparison = null;
    imsRerunSource.value = "";
    imsRerunExpected.value = "";
    imsRerunCurrent.value = "";
    imsRerunConfirm.checked = false;
    imsTargetRepository.value = "";
    imsRerunSourceDiff.textContent = "";
    imsRerunStatus.textContent = "";
    imsWorkspace.hidden = true;
    imsG0Stage.hidden = true;
    imsG1Stage.hidden = true;
    imsG2Stage.hidden = true;
    imsSourceChoices.replaceChildren();
    imsPlanSource.replaceChildren();
    imsSourceStatus.textContent = "";
    imsWorkflowStatus.textContent = "";
    imsProjectStatus.textContent = "";
    imsRunStatus.textContent = "";
  }

  function addTurn(label, content) {
    const item = document.createElement("p");
    item.textContent = `${label}: ${content}`;
    conversation.appendChild(item);
  }

  function decisionSummary(approvals) {
    const outcomes = { approved: "godkänt", denied: "nekat", timedOut: "inget svar i tid",
      unavailable: "kunde inte visas",
      notRecorded: "godkänt men inte sparat, utfördes inte" };
    if (!Array.isArray(approvals) || approvals.length > 200 || approvals.some(item =>
      !item || typeof item.tool !== "string" || !/^[a-zA-Z0-9_.-]{1,128}$/.test(item.tool) ||
      !Object.hasOwn(outcomes, item.decision))) return "Bekräftelserna kunde inte visas.";
    return approvals.map(item => `${item.tool}: ${
      item.bySession === true && item.decision === "approved"
        ? "godkänt automatiskt för sessionen" : outcomes[item.decision]}`).join(", ");
  }

  function showSessionApproval(grant) {
    approvalGrant = grant;
    sessionApproval.hidden = !grant;
    revokeApproval.disabled = false;
  }

  // The chat's own token is used, since leaving clears the field.
  function endApproval(grant) {
    return api("/v1/session/approval/revoke", {
      method: "POST", headers: grant.authorization,
      body: JSON.stringify({ sessionId: grant.session }), keepalive: true,
    });
  }

  function validApproval(approval) {
    return Boolean(approval) && typeof approval.id === "string" && uuid.test(approval.id) &&
      typeof approval.tool === "string" && /^[a-zA-Z0-9_.-]{1,128}$/.test(approval.tool) &&
      typeof approval.arguments === "object" && typeof approval.destructive === "boolean" &&
      Number.isFinite(approval.expiresInSeconds);
  }

  // Asks the agent, so a banner never claims an approval the agent does not hold.
  async function refreshApproval(grant, current) {
    const response = await api(`/v1/session/approval?sessionId=${encodeURIComponent(grant.session)}`,
      { headers: grant.authorization });
    if (!response.ok) return;
    const state = await readJson(response, 16 * 1024);
    if (current === generation) showSessionApproval(state.active === true ? grant : null);
  }

  function progressText(progress) {
    const name = value => typeof value === "string" && /^[a-zA-Z0-9_.-]{1,128}$/.test(value);
    const { steps, count, seconds } = progress;
    if (progress.running !== true || !Array.isArray(steps) || steps.length > 200 ||
        !steps.every(step => step && name(step.tool)) || !Number.isSafeInteger(count) ||
        count < steps.length || !Number.isSafeInteger(seconds)) return "";
    const model = draftOf(progress) ? "skriver svaret"
      : progress.thinking === true ? "modellen tänker" : "väntar på modellen";
    const doing = progress.phase === "model" ? model
      : progress.phase === "tool" && name(progress.tool) ? `kör ${progress.tool}` : "";
    const calls = steps.map(step => step.failed === true
      ? `${step.tool} (misslyckades)` : step.tool);
    // Only the latest calls are listed.
    if (count > calls.length) calls.unshift("…");
    // Before the first request the agent checks the model and the write lock.
    if (!progress.phase && !count) return "Förbereder svaret …";
    return [
      doing ? `Steg ${count + 1}: ${doing} (${seconds} s).` : "",
      calls.length ? `Anrop: ${calls.join(", ")}.` : "",
    ].filter(Boolean).join(" ");
  }

  // The answer the model is writing, if the report holds a usable one.
  function draftOf(progress) {
    return progress.running === true && progress.phase === "model" &&
      typeof progress.draft === "string" && progress.draft.length <= 40000 ? progress.draft : "";
  }

  // It is replaced by the finished answer.
  function showDraft(text) {
    if (chatDraft.textContent === text && chatDraft.hidden === (text === "")) return;
    // Follows the newest words of a long answer, unless the reader has scrolled up.
    const following =
      !(chatDraft.scrollHeight - chatDraft.clientHeight - chatDraft.scrollTop > 24);
    chatDraft.textContent = text;
    chatDraft.hidden = text === "";
    if (following) chatDraft.scrollTop = chatDraft.scrollHeight;
  }

  // Shows how far the running answer has come. Returns a function that ends it.
  function watchProgress(chat, current) {
    let busy = false;
    let ended = false;
    const timer = setInterval(async () => {
      if (busy || current !== generation) return;
      busy = true;
      try {
        const response = await api(`/v1/chat/progress?sessionId=${encodeURIComponent(chat.session)}`,
          { headers: chat.authorization });
        if (!response.ok) return;
        // Room for the draft, with its characters escaped.
        const progress = await readJson(response, 256 * 1024);
        if (!ended && current === generation) {
          chatProgress.textContent = progressText(progress);
          showDraft(draftOf(progress));
        }
      } catch {
        // The answer itself reports failures.
      } finally { busy = false; }
      // Often enough for the answer to appear as it is written.
    }, 400);
    return () => {
      ended = true;
      clearInterval(timer);
      if (current !== generation) return;
      chatProgress.textContent = "";
      showDraft("");
    };
  }

  // Resolves with false, true or "session".
  function askApproval(approval) {
    return new Promise(resolve => {
      const card = document.createElement("div");
      card.className = "approval";
      const summary = document.createElement("p");
      summary.textContent = `Bekräfta ändring i 2c8: JAIne vill köra ${approval.tool}.` +
        (approval.destructive ? " Anropet tar bort eller låser upp något och kan inte ångras här." : "") +
        ` Utan svar inom ${Math.round(approval.expiresInSeconds / 60)} minuter nekas det.` +
        (approval.sessionApprovable === true
          ? " Godkänner du alla i sessionen frågar JAIne inte om några fler ändringar här."
          : "");
      const details = document.createElement("pre");
      details.textContent = JSON.stringify(approval.arguments, null, 2);
      const approve = document.createElement("button");
      const deny = document.createElement("button");
      const approveAll = document.createElement("button");
      approve.type = deny.type = approveAll.type = "button";
      approveAll.textContent = "Godkänn alla ändringar i sessionen";
      approve.textContent = "Godkänn";
      deny.textContent = "Neka";
      const decide = approved => {
        if (openDecision !== decide) return;
        openDecision = null;
        clearTimeout(expiry);
        approve.disabled = deny.disabled = approveAll.disabled = true;
        summary.textContent += approved === "session" ? " Godkänt för sessionen."
          : approved ? " Godkänt." : " Nekat.";
        resolve(approved);
      };
      openDecision = decide;
      // An unanswered question is denied here too, which also fetches the final reply.
      const expiry = setTimeout(() => decide(false), approval.expiresInSeconds * 1000);
      approve.addEventListener("click", () => decide(true));
      deny.addEventListener("click", () => decide(false));
      approveAll.addEventListener("click", () => decide("session"));
      const choices = approval.sessionApprovable === true ? [approve, approveAll, deny] : [approve, deny];
      for (const element of [summary, details, ...choices]) card.appendChild(element);
      conversation.appendChild(card);
    });
  }

  function clearHistory() {
    historySelection += 1;
    if (historyController) historyController.abort();
    historyController = null;
    historyRead = null;
    history.replaceChildren();
  }

  async function readJson(response, limit = 1024 * 1024) {
    if (!response.body) throw new Error("empty response");
    const reader = response.body.getReader();
    const decoder = new TextDecoder("utf-8", { fatal: true });
    let bytes = 0;
    let text = "";
    try {
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        bytes += value.byteLength;
        if (bytes > limit) throw new Error("response too large");
        text += decoder.decode(value, { stream: true });
      }
      text += decoder.decode();
      return JSON.parse(text);
    } finally {
      reader.releaseLock();
    }
  }

  function api(path, options) {
    return fetch(path, {
      ...options,
      headers: { "Authorization": `Bearer ${token.value}`, "Content-Type": "application/json", ...options.headers },
      cache: "no-store",
      credentials: "omit",
      mode: "same-origin",
      redirect: "error",
      referrerPolicy: "no-referrer",
    });
  }

  // Asks the agent to end a running answer. A call already sent to 2c8 is not
  // interrupted. The chat's own token is used, since leaving clears the field.
  function stopTurn(chat) {
    return api("/v1/chat/stop", {
      method: "POST", headers: chat.authorization,
      body: JSON.stringify({ sessionId: chat.session }), keepalive: true,
    });
  }

  async function readCurrentModel(id, signal) {
    const response = await api(`/v1/session/model?sessionId=${encodeURIComponent(id)}`, { signal });
    if (!response.ok) throw new Error("model lookup failed");
    const result = await readJson(response);
    if (result.sessionId !== id ||
        !(result.provider === null && result.model === null && !copilot) &&
        !(result.provider === (copilotProvider || "ollama") && typeof result.model === "string" && result.model.length <= 512)) {
      throw new Error("invalid model response");
    }
    return result.model === null ? "Aktuell modell: inget sessionsval" : `Aktuell modell: ${result.model}`;
  }

  async function readCurrentProject(id, signal) {
    const response = await api(`/v1/session/project?sessionId=${encodeURIComponent(id)}`, { signal });
    if (!response.ok) throw new Error("project lookup failed");
    const result = await readJson(response);
    if (result.sessionId !== id ||
        !(result.projectId === null ||
          (typeof result.projectId === "string" && uuid.test(result.projectId) &&
            result.projectId === result.projectId.toLowerCase()))) {
      throw new Error("invalid project binding");
    }
    return result.projectId;
  }

  function showProjectBinding(value) {
    if (projectBinding !== value) {
      suspendArtifactDraft();
      clearArtifacts();
      clearSources();
      sourceId.value = "";
      fileSelection += 1;
      sourceFile.value = "";
      if (sourceImport) {
        importStatus.textContent = `Projektkontexten ändrades. Kontrollera käll-ID ${sourceImport.id} och överge försöket.`;
      } else {
        importStatus.textContent = "";
      }
    }

    projectBinding = value;
    currentProject.textContent = value === undefined ? "Aktuellt projekt: okänt"
      : value === null ? "Aktuellt projekt: inget" : `Aktuellt projekt: ${value}`;
  }

  function sameImportContext(attempt) {
    return attempt.generation === generation && attempt.fileSelection === fileSelection &&
      attempt.session === session && attempt.project === projectBinding && !legacyTextOnly() && sessionReady;
  }

  function validArtifactName(name) {
    return /^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/.test(name);
  }

  function sameArtifactDraftContext(draft) {
    return Boolean(draft && draft.state !== "suspended" && draft.generation === generation &&
      draft.session === session && draft.project === projectBinding && sessionReady && !legacyTextOnly());
  }

  function suspendArtifactDraft() {
    if (!artifactDraft) return;
    artifactDraft.state = "suspended";
    artifactDraft.comparison = null;
    artifactDraftText.value = "";
    artifactComparison.textContent = "";
    artifactEditName.value = "";
    artifactEditStatus.textContent = "Kontexten ändrades. Ett tidigare utkast är spärrat; en påbörjad skrivning kan ha genomförts. Visa utkastet för kopiering eller överge det.";
  }

  function clearArtifacts() {
    clearRevisions();
    availableArtifacts = new Map();
    artifactCursor = null;
    artifacts.replaceChildren();
    artifactContent.textContent = "";
    artifactStatus.textContent = "";
  }

  function clearSources() {
    sourceSelection += 1;
    includeSource.checked = false;
    availableSources = new Set();
    sourceCursor = null;
    sources.replaceChildren();
    sourceContent.textContent = "";
    sourceStatus.textContent = "";
  }

  function clearRevisions() {
    artifactSelection += 1;
    availableRevisions = new Set();
    revisionCursor = null;
    historyArtifact = null;
    revisions.replaceChildren();
    artifactContent.textContent = "";
    artifactStatus.textContent = "";
  }

  token.addEventListener("input", () => {
    clearImsLibrary();
    reset();
  });
  repository.addEventListener("input", reset);
  newSession.addEventListener("click", reset);
  loadCopilotStatus.addEventListener("click", async () => {
    if (pending) return;
    if (location.protocol !== "http:" || location.hostname !== "127.0.0.1" || !token.value) {
      copilotStatus.textContent = "Ange agenttoken och öppna JAIne via http://127.0.0.1.";
      return;
    }
    const current = generation;
    const controller = new AbortController();
    pending = controller;
    copilotStatus.textContent = "Kontrollerar agentens lokala konfiguration …";
    controls();
    const timer = setTimeout(() => controller.abort(), 20000);
    try {
      const response = await api("/v1/capabilities", { signal: controller.signal });
      if (!response.ok) throw new Error("unavailable");
      const result = await readJson(response, 16384);
      if (current !== generation) return;
      if (controller.signal.aborted) throw new Error("aborted");
      const capability = result?.providers?.copilotChatOnly;
      if (result?.version !== 1 || capability?.experimental !== true ||
          capability.verification !== "not_checked" ||
          typeof capability.enabled !== "boolean" ||
          (capability.enabled ? typeof capability.serverTokenConfigured !== "boolean" :
            capability.serverTokenConfigured !== null)) throw new Error("invalid capability");
      const configured = capability.enabled
        ? `Experimentellt Copilot-läge aktiverades vid agentstart. Server-token är ${capability.serverTokenConfigured ? "konfigurerad" : "inte konfigurerad"}; egen PAT kan väljas separat.`
        : "Experimentellt Copilot-läge är inte aktiverat.";
      copilotStatus.textContent = `${configured} GitHub-anslutning, konto och modellåtkomst har inte kontrollerats. Runtime kan ha ändrats efter agentstart.`;
    } catch {
      controller.abort();
      if (current === generation) copilotStatus.textContent = "Copilot-konfigurationen kunde inte kontrolleras; status är okänd.";
    } finally {
      clearTimeout(timer);
      if (current === generation && pending === controller) {
        pending = null;
        controls();
      }
    }
  });
  reviewModelId.addEventListener("input", () => {
    reviewSelection += 1;
    if (reviewController) reviewController.abort();
    reviewResult.textContent = "";
    reviewStatus.textContent = "";
    controls();
  });
  reviewModel.addEventListener("click", async () => {
    if (pending || !sessionReady || !session) return;
    const modelId = reviewModelId.value.trim().toLowerCase();
    const repositoryId = repository.value.toLowerCase();
    if (location.protocol !== "http:" || location.hostname !== "127.0.0.1" ||
        !token.value || !uuid.test(repositoryId) || !uuid.test(modelId)) {
      reviewStatus.textContent = "Ange giltiga UUID och öppna JAIne via http://127.0.0.1.";
      return;
    }
    const current = generation;
    const selected = reviewSelection;
    const currentSession = session;
    const controller = new AbortController();
    pending = controller;
    reviewController = controller;
    reviewResult.textContent = "";
    reviewStatus.textContent = "Granskar modellen …";
    controls();
    const timer = setTimeout(() => controller.abort(), 120000);
    try {
      const response = await api("/v1/process-model/review", {
        method: "POST",
        body: JSON.stringify({ sessionId: currentSession, repositoryId, modelId }),
        signal: controller.signal,
      });
      if (!response.ok) throw new Error("review unavailable");
      const result = await readJson(response);
      if (current !== generation || selected !== reviewSelection || controller.signal.aborted) return;
      if (result.sessionId !== currentSession || result.repositoryId !== repositoryId ||
          result.modelId !== modelId || typeof result.reply !== "string" ||
          !Array.isArray(result.toolsUsed) ||
          result.toolsUsed.length !== 2 || result.toolsUsed[0] !== "describe_process" ||
          result.toolsUsed[1] !== "review_process_model") throw new Error("invalid response");
      reviewResult.textContent = result.reply;
      reviewStatus.textContent = "Granskning klar.";
    } catch {
      controller.abort();
      if (current === generation && selected === reviewSelection) {
        reviewStatus.textContent = "Granskningen kunde inte slutföras. En avbruten läsbegäran kan fortfarande köras.";
      }
    } finally {
      clearTimeout(timer);
      if (reviewController === controller) reviewController = null;
      if (current === generation && pending === controller) {
        pending = null;
        controls();
      }
    }
  });
  startModelm8Key.addEventListener("click", async () => {
    if (pending || !token.value) return;
    const key = modelm8Key.value;
    modelm8Key.value = "";
    if (location.protocol !== "http:" || location.hostname !== "127.0.0.1") {
      startModelm8KeyStatus.textContent = "Öppna JAIne via http://127.0.0.1 och försök igen.";
      return;
    }
    if (!/^[\x21-\x7e]{1,4096}$/.test(key)) {
      startModelm8KeyStatus.textContent = "Nyckeln måste innehålla 1–4096 synliga ASCII-tecken utan blanksteg.";
      return;
    }
    if (!window.confirm("Starta den delade medföljande modelM8-processen med denna nyckel? Den används av alla med agenttoken och skickas till den förkonfigurerade 2c8-servern.")) return;
    const current = generation;
    const controller = new AbortController();
    pending = controller;
    controls();
    let sent = false;
    startModelm8KeyStatus.textContent = "Kontrollerar agentens tillval …";
    const timer = setTimeout(() => controller.abort(), 20000);
    try {
      const preflight = await api("/v1/capabilities", { signal: controller.signal });
      if (!preflight.ok) throw new Error("preflight");
      const capabilities = await readJson(preflight, 16384);
      if (current !== generation) return;
      if (controller.signal.aborted || capabilities?.version !== 1 || capabilities.modelm8?.webKeyStart !== true) throw new Error("preflight");
      sent = true;
      const response = await api("/v1/modelm8/api-key", {
        method: "POST",
        body: JSON.stringify({ apiKey: key }),
        signal: controller.signal,
      });
      if (current !== generation) return;
      if (controller.signal.aborted) throw new Error("uncertain");
      if (response.status === 202) {
        startModelm8KeyStatus.textContent = "Start begärd. Kontrollera modelm8Process i /health; nyckel och 2c8-åtkomst har inte verifierats.";
      } else if (response.status === 409 || response.status === 401 || response.status === 400) {
        startModelm8KeyStatus.textContent = "Agenten avvisade denna startbegäran. En annan start kan redan ha påbörjats; kontrollera modelm8Process i /health.";
      } else throw new Error("uncertain");
    } catch {
      if (current === generation) startModelm8KeyStatus.textContent = sent
        ? "Startens utfall är okänt. Kontrollera modelm8Process i /health; skicka inte nyckeln igen utan att kontrollera."
        : "Tillvalet kunde inte verifieras; ingen nyckel skickades.";
    } finally {
      clearTimeout(timer);
      if (current === generation) {
        pending = null;
        controls();
      }
    }
  });
  stopModelm8.addEventListener("click", async () => {
    if (pending || !token.value) return;
    if (location.protocol !== "http:" || location.hostname !== "127.0.0.1") {
      stopModelm8Status.textContent = "Öppna JAIne via http://127.0.0.1 och försök igen.";
      return;
    }
    if (!window.confirm("Stoppa den delade lokala modelM8-processen för alla sessioner? Pågående anrop kan få okänt utfall. Agenten måste startas om.")) return;
    const current = generation;
    const controller = new AbortController();
    pending = controller;
    controls();
    stopModelm8Status.textContent = "Begär stopp …";
    const timer = setTimeout(() => controller.abort(), 20000);
    try {
      const response = await api("/v1/modelm8/stop", { method: "POST", signal: controller.signal });
      if (current !== generation) return;
      if (controller.signal.aborted) throw new Error("uncertain");
      if (response.status === 202) {
        stopModelm8Status.textContent = "Stopp begärt. Nya anrop nekas; kontrollera modelm8Process i /health. Starta om agenten för att återansluta.";
      } else if (response.status === 409) {
        stopModelm8Status.textContent = "Separat HTTP-server: ingen process stoppades.";
      } else if (response.status === 401) {
        stopModelm8Status.textContent = "Agenten avvisade autentiseringen; inget stopp begärdes.";
      } else {
        throw new Error("uncertain");
      }
    } catch {
      if (current === generation) stopModelm8Status.textContent = "Stoppets utfall är okänt. Kontrollera modelm8Process i /health innan du fortsätter.";
    } finally {
      clearTimeout(timer);
      if (current === generation) {
        pending = null;
        controls();
      }
    }
  });
  newCopilot.addEventListener("click", async () => {
    if (pending) return;
    if (location.protocol !== "http:" || location.hostname !== "127.0.0.1" ||
        !token.value || !uuid.test(repository.value)) {
      status.textContent = "Ange agenttoken och giltigt repository-UUID via http://127.0.0.1.";
      return;
    }
    const model = copilotModel.value;
    const provider = copilotMode.value;
    if (!["copilot-chat-only", "copilot-2c8-grounded"].includes(provider)) return;
    if (provider === "copilot-2c8-grounded" &&
        !window.confirm("Frågor, verktygsscheman och verktygsresultat skickas till GitHub. Om agenten startades med jaine-agent web och skrivning är påslagen kan modellen även skapa, ändra och radera i 2c8. Fortsätta?")) return;
    if (!model || model.trim() !== model || new TextEncoder().encode(model).length > 512 || /[\u0000-\u001f\u007f-\u009f]/.test(model)) {
      status.textContent = "Ange ett giltigt Copilot-modellnamn.";
      return;
    }
    const authMode = copilotAuth.value;
    const pat = authMode === "pat" ? copilotPat.value : null;
    if (!["server", "pat"].includes(authMode) ||
        (authMode === "server" && copilotPat.value) ||
        (authMode === "pat" && (!pat || pat.length > 4096 || /[^\x21-\x7e]/.test(pat) ||
          pat === token.value || model.includes(pat)))) {
      copilotPat.value = "";
      status.textContent = "Kontrollera autentiseringsvalet och ange en separat giltig PAT.";
      return;
    }
    reset();
    const current = generation;
    const controller = new AbortController();
    pending = controller;
    controls();
    status.textContent = "Skapar lokal Copilot-session …";
    try {
      const response = await api("/v1/sessions", {
        method: "POST", body: JSON.stringify({ repositoryId: repository.value, model, authMode, provider }),
        headers: pat === null ? {} : { "X-JAIne-Copilot-PAT": pat }, signal: controller.signal,
      });
      if (!response.ok) throw new Error("unavailable");
      const result = await readJson(response);
      if (current !== generation) return;
      if (!uuid.test(result.sessionId) || result.provider !== provider ||
          result.model !== model) throw new Error("invalid response");
      session = result.sessionId;
      copilot = true;
      copilotProvider = provider;
      copilotPatSession = authMode === "pat";
      sessionPat = pat;
      sessionReady = true;
      currentModel.textContent = `Aktuell modell: Copilot (${result.model}), ${provider === "copilot-chat-only" ? "endast text" : "2c8-läge"}`;
      status.textContent = "Lokal Copilot-session skapad. Modellen finns i providerns aktuella modellkatalog. " +
        (provider === "copilot-chat-only"
          ? "Meddelanden skickas till GitHub; inga 2c8-verktyg används."
          : "JAIne använder agentens verktygspolicy; frågor och verktygsresultat skickas till GitHub.");
    } catch {
      controller.abort();
      if (current === generation) status.textContent = "Den lokala Copilot-sessionen kunde inte skapas. Kontrollera serverns konfiguration.";
    } finally {
      if (current === generation) {
        pending = null;
        controls();
      }
    }
  });
  clearCopilot.addEventListener("click", async () => {
    if (pending || !copilot || !sessionReady) return;
    sessionPat = null;
    copilotPat.value = "";
    const current = generation;
    const controller = new AbortController();
    pending = controller;
    controls();
    try {
      const response = await api("/v1/copilot/sessions/clear", {
        method: "POST", body: JSON.stringify({ sessionId: session, repositoryId: repository.value }), signal: controller.signal,
      });
      if (!response.ok || (await readJson(response)).cleared !== true) throw new Error("clear failed");
      if (current !== generation) return;
      reset();
      status.textContent = "Copilot-sessionen är avslutad. Serverns token påverkas inte.";
    } catch {
      if (current === generation) status.textContent = "Sessionen kunde inte avslutas; försök igen när chatten är klar.";
    } finally {
      if (current === generation) { pending = null; controls(); }
    }
  });
  window.addEventListener("pagehide", () => {
    token.value = "";
    repository.value = "";
    copilotModel.value = "";
    reset();
    creation = null;
    sourceImport = null;
    artifactDraft = null;
    artifactDraftText.value = "";
    artifactEditStatus.textContent = "";
    controls();
  });
  sourceFile.addEventListener("change", () => {
    fileSelection += 1;
    if (importController) importController.abort();
    importStatus.textContent = sourceImport
      ? `Filvalet ändrades. Kontrollera käll-ID ${sourceImport.id} och överge försöket innan en ny import.`
      : "";
    controls();
  });
  abandonSourceImport.addEventListener("click", () => {
    if (pending || !sourceImport) return;
    const attempt = sourceImport;
    if (!window.confirm(`Källa ${attempt.id} kan redan finnas. Överge det lokala försöket? En ny import får ett nytt ID.`)) return;
    if (sourceImport !== attempt) return;
    sourceImport = null;
    sourceFile.value = "";
    fileSelection += 1;
    importStatus.textContent = `Försöket övergavs. Kontrollera käll-ID ${attempt.id} om utfallet var okänt.`;
    controls();
  });
  importSource.addEventListener("click", async () => {
    if (pending || legacyTextOnly() || !sessionReady || typeof projectBinding !== "string" ||
        (sourceImport && !sameImportContext(sourceImport))) return;
    if (location.protocol !== "http:" || location.hostname !== "127.0.0.1") {
      importStatus.textContent = "Öppna JAIne via http://127.0.0.1 och försök igen.";
      return;
    }
    const context = { generation, fileSelection, session, project: projectBinding };
    const file = sourceImport ? null : sourceFile.files && sourceFile.files[0];
    if (!sourceImport && (!file || sourceFile.files.length !== 1)) return;
    const controller = new AbortController();
    importController = controller;
    pending = controller;
    controls();
    let timer = setTimeout(() => controller.abort(), 20000);
    let attempt = sourceImport;
    try {
      if (!attempt) {
        if (file.size > MAX_SOURCE_BYTES) {
          importStatus.textContent = "Filen är större än 4 MiB.";
          return;
        }
        const bytes = new Uint8Array(await file.arrayBuffer());
        if (!sameImportContext(context)) return;
        if (controller.signal.aborted) throw new Error("aborted");
        if (bytes.length !== file.size || bytes.length > MAX_SOURCE_BYTES) throw new Error("file size");
        let text;
        try {
          text = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes);
        } catch {
          importStatus.textContent = "Filen är inte giltig UTF-8.";
          return;
        }
        const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
        if (!sameImportContext(context)) return;
        if (controller.signal.aborted) throw new Error("aborted");
        attempt = { ...context, id: crypto.randomUUID(), bytes, text,
          sha256: Array.from(digest, byte => byte.toString(16).padStart(2, "0")).join(""), uncertain: false };
      }
      if (!window.confirm(`Importera ${attempt.bytes.length} byte som lokal källa i projekt ${attempt.project}?\nKäll-ID: ${attempt.id}. Ingen modell eller 2c8 används.`)) return;
      if (!sameImportContext(attempt)) return;
      if (controller.signal.aborted) throw new Error("aborted");
      sourceImport = attempt;
      importStatus.textContent = "Kontrollerar sessionens projekt …";
      const current = await readCurrentProject(attempt.session, controller.signal);
      if (!sameImportContext(attempt)) return;
      if (controller.signal.aborted) throw new Error("aborted");
      if (current !== attempt.project) {
        showProjectBinding(undefined);
        importStatus.textContent = "Projektkopplingen har ändrats; importen stoppades före överföring. Hämta projekt igen.";
        throw new Error("project changed");
      }
      clearTimeout(timer);
      timer = setTimeout(() => controller.abort(), 20000);
      attempt.uncertain = true;
      importStatus.textContent = `Importerar källa ${attempt.id} …`;
      const response = await api(`/v1/projects/${attempt.project}/sources/${attempt.id}`, {
        method: "PUT", headers: { "Content-Type": "text/plain; charset=utf-8" },
        body: attempt.bytes, signal: controller.signal,
      });
      if (!sameImportContext(attempt)) return;
      if (controller.signal.aborted) throw new Error("aborted");
      if (response.status !== 200) {
        const explanation = {
          400: "Agenten avvisade källan (HTTP 400).",
          401: "Agenten avvisade token (HTTP 401).",
          404: "Projektet eller käll-API:t saknas (HTTP 404).",
          409: "Käll-ID används redan för annat innehåll (HTTP 409).",
          413: "Agenten avvisade en för stor källa (HTTP 413).",
          507: "Projektets lokala lagringsutrymme är fullt (HTTP 507).",
          503: "Källagringen är otillgänglig (HTTP 503).",
        }[response.status] || "Agenten kunde inte bekräfta importen.";
        if (response.status === 507) {
          attempt.uncertain = false;
          importStatus.textContent = `${explanation} Inget innehåll sparades; hantera lagringsutrymmet innan du försöker igen.`;
          return;
        }
        importStatus.textContent = `${explanation} Utfallet kan vara okänt för käll-ID ${attempt.id}. Återuppta med samma ID eller kontrollera och överge försöket.`;
        return;
      }
      const result = await readJson(response, MAX_SOURCE_RECORD_BYTES);
      if (!sameImportContext(attempt)) return;
      if (controller.signal.aborted) throw new Error("aborted");
      if (!result || Object.keys(result).length !== 5 || result.version !== 1 ||
          result.project_id !== attempt.project || result.source_id !== attempt.id ||
          result.sha256 !== attempt.sha256 || result.text !== attempt.text) throw new Error("invalid response");
      sourceImport = null;
      sourceFile.value = "";
      fileSelection += 1;
      clearSources();
      importStatus.textContent = `Källa ${attempt.id} importerades lokalt. Ingen modell eller 2c8 användes.`;
    } catch {
      controller.abort();
      if (sameImportContext(context)) {
        importStatus.textContent = attempt && attempt.uncertain
          ? `Importens utfall är okänt för käll-ID ${attempt.id}. Återuppta med samma ID och innehåll eller kontrollera källan och överge försöket.`
          : "Importen stoppades före överföring. Kontrollera filen och sessionens projekt.";
      }
    } finally {
      clearTimeout(timer);
      if (importController === controller) importController = null;
      if (attempt && sourceImport === attempt && attempt.uncertain && !sameImportContext(attempt)) {
        importStatus.textContent = `Importens utfall är okänt för käll-ID ${attempt.id}. Kontexten har ändrats; kontrollera källan och överge försöket.`;
      } else if (attempt && sourceImport === attempt && attempt.uncertain && controller.signal.aborted) {
        importStatus.textContent = `Importens utfall är okänt för käll-ID ${attempt.id}. Återuppta med samma ID och innehåll eller kontrollera källan och överge försöket.`;
      } else if (attempt && sourceImport === attempt && !attempt.uncertain && !sameImportContext(attempt)) {
        sourceImport = null;
      }
      if (context.generation === generation) {
        pending = null;
        controls();
      }
    }
  });
  abandonProject.addEventListener("click", () => {
    if (pending || !creation) return;
    if (!window.confirm("Ett projekt kan redan ha skapats. Ett nytt försök kan skapa en dubblett. Överge försöket?")) return;
    creation = null;
    projectName.value = "";
    creationStatus.textContent = "Försöket övergavs. Ett nytt försök kan skapa en dubblett.";
    controls();
  });
  createProject.addEventListener("click", async () => {
    if (pending || !token.value) return;
    if (location.protocol !== "http:" || location.hostname !== "127.0.0.1") {
      creationStatus.textContent = "Öppna JAIne via http://127.0.0.1 och försök igen.";
      return;
    }
    if (!creation) {
      const name = projectName.value;
      const bytes = new TextEncoder().encode(name);
      if (!name.trim() || bytes.length > 256 || new TextDecoder().decode(bytes) !== name) {
        creationStatus.textContent = "Projektnamnet måste innehålla 1–256 giltiga UTF-8-byte.";
        return;
      }
      creation = { name, key: crypto.randomUUID(), uncertain: false };
    }
    const attempt = creation;
    const current = generation;
    const controller = new AbortController();
    pending = controller;
    controls();
    creationStatus.textContent = "Kontrollerar agentens kapabiliteter …";
    let preflightError = "Agentens kapabiliteter kunde inte verifieras; inget projekt skickades.";
    let postStarted = false;
    let timer = setTimeout(() => controller.abort(), 20000);
    try {
      let response = await api("/v1/capabilities", { signal: controller.signal });
      if (current !== generation) return;
      if (!response.ok) {
        preflightError = response.status === 401
          ? "Agenten avvisade autentiseringen (HTTP 401); inget projekt skickades."
          : "Kapabilitetskontrollen avvisades; inget projekt skickades.";
        throw new Error("preflight");
      }
      const capabilities = await readJson(response);
      if (current !== generation) return;
      if (controller.signal.aborted) throw new Error("preflight");
      if (!capabilities || capabilities.version !== 1 || !capabilities.projectCreation ||
          capabilities.projectCreation.idempotencyKey !== true) {
        preflightError = "Agenten annonserar inte idempotent projektskapande; inget projekt skickades.";
        throw new Error("preflight");
      }
      clearTimeout(timer);
      timer = setTimeout(() => controller.abort(), 20000);
      const wasUncertain = attempt.uncertain;
      attempt.uncertain = true;
      postStarted = true;
      creationStatus.textContent = "Skapar projekt …";
      response = await api("/v1/projects", {
        method: "POST",
        headers: { "Idempotency-Key": attempt.key },
        body: JSON.stringify({ name: attempt.name, description: "" }),
        signal: controller.signal,
      });
      if (current !== generation) return;
      if ([400, 401, 409].includes(response.status)) {
        const messages = {
          400: "Agenten avvisade projektdefinitionen eller nyckeln (HTTP 400).",
          401: "Agenten avvisade autentiseringen (HTTP 401).",
          409: "Nyckeln används redan för en annan projektdefinition (HTTP 409).",
        };
        attempt.uncertain = wasUncertain;
        if (!attempt.uncertain) creation = null;
        creationStatus.textContent = messages[response.status] + (attempt.uncertain
          ? " Ett tidigare utfall är fortfarande okänt; återuppta eller överge uttryckligen." : "");
        return;
      }
      if (response.status !== 201) throw new Error("post");
      const result = await readJson(response);
      if (current !== generation) return;
      if (controller.signal.aborted) throw new Error("post");
      if (!result || result.version !== 1 || typeof result.id !== "string" ||
          !uuid.test(result.id) || result.id !== result.id.toLowerCase() ||
          !result.definition || result.definition.name !== attempt.name || result.definition.description !== "") {
        throw new Error("post");
      }
      creation = null;
      projectName.value = "";
      creationStatus.textContent = `Lokalt projekt skapat: ${attempt.name} [${result.id}]. Ingen session eller 2c8-koppling skapades.`;
      imsLibraryProjects.set(result.id, result);
      renderImsProject(result);
      imsProjectStatus.textContent = "Projektet finns i biblioteket. Öppna det för att läsa körningshistoriken.";
    } catch {
      controller.abort();
      if (current === generation) {
        if (attempt.uncertain) {
          creationStatus.textContent = (postStarted ? "" : preflightError + " ") +
            "Projektskapandets utfall är okänt. Återuppta med samma nyckel eller överge uttryckligen; stäng inte sidan innan utfallet är bekräftat.";
        } else {
          creation = null;
          creationStatus.textContent = preflightError;
        }
      }
    } finally {
      clearTimeout(timer);
      if (current === generation) {
        pending = null;
        controls();
      }
    }
  });
  function renderImsProject(project) {
    const card = document.createElement("article");
    card.className = "ims-project-card";
    const title = document.createElement("h3");
    title.textContent = project.definition.name;
    const identity = document.createElement("p");
    identity.textContent = `Projekt-ID: ${project.id}`;
    card.appendChild(title);
    card.appendChild(identity);
    if (project.definition.description) {
      const description = document.createElement("p");
      description.textContent = project.definition.description;
      card.appendChild(description);
    }
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = "Öppna arbetsyta";
    button.disabled = Boolean(pending) || !token.value;
    button.addEventListener("click", () => openImsProject(project.id));
    imsProjectOpenButtons.add(button);
    card.appendChild(button);
    imsProjectList.appendChild(card);
  }

  async function loadImsProjectPage(after) {
    if (pending || !token.value) return;
    const generationAtStart = generation;
    const controller = new AbortController();
    pending = controller;
    if (after === null) {
      imsProjectPageCursor = null;
      imsLibraryProjects = new Map();
      imsProjectOpenButtons = new Set();
      imsProjectList.replaceChildren();
      imsRunSelection += 1;
      imsProjectDetail.hidden = true;
      imsProjectTitle.textContent = "";
      imsProjectSummary.textContent = "";
      imsProjectNext.textContent = "";
      imsRuns.replaceChildren();
      imsRunStatus.textContent = "";
    }
    controls();
    imsProjectStatus.textContent = "Hämtar projekt …";
    try {
      const query = `limit=10${after === null ? "" : `&after=${encodeURIComponent(after)}`}`;
      const response = await api(`/v1/project-pages?${query}`, { signal: controller.signal });
      if (!response.ok) throw new Error("project list failed");
      const result = await readJson(response);
      if (generationAtStart !== generation) return;
      if (!Array.isArray(result.projects) || result.projects.length > 10 || !("nextCursor" in result)) {
        throw new Error("invalid project page");
      }
      let previous = after;
      const encoder = new TextEncoder();
      for (const project of result.projects) {
        if (!project || project.version !== 1 || typeof project.id !== "string" ||
            !uuid.test(project.id) || project.id !== project.id.toLowerCase() ||
            (previous !== null && project.id <= previous) || !project.definition ||
            typeof project.definition.name !== "string" || !project.definition.name.trim() ||
            encoder.encode(project.definition.name).length > 256 ||
            typeof project.definition.description !== "string" ||
            encoder.encode(project.definition.description).length > 8192) {
          throw new Error("invalid project");
        }
        previous = project.id;
      }
      if (result.nextCursor !== null &&
          (result.projects.length !== 10 || result.nextCursor !== previous)) {
        throw new Error("invalid project cursor");
      }
      for (const project of result.projects) {
        if (imsLibraryProjects.has(project.id)) continue;
        imsLibraryProjects.set(project.id, project);
        renderImsProject(project);
      }
      imsProjectPageCursor = result.nextCursor;
      imsProjectStatus.textContent = imsLibraryProjects.size >= 5000 && imsProjectPageCursor
        ? "Visningen är begränsad till 5 000 projekt."
        : imsLibraryProjects.size ? "Välj Öppna arbetsyta för att läsa ett projekts körningshistorik."
          : "Inga IMS-projekt hittades.";
    } catch {
      controller.abort();
      if (generationAtStart === generation) {
        imsProjectStatus.textContent = "Projektbiblioteket kunde inte hämtas.";
      }
    } finally {
      if (generationAtStart === generation && pending === controller) {
        pending = null;
        controls();
      }
    }
  }

  function validImsRun(run, projectId, previousId) {
    return Boolean(run) && typeof run.id === "string" && uuid.test(run.id) &&
      run.id === run.id.toLowerCase() && (previousId === null || run.id > previousId) &&
      run.projectId === projectId && Number.isSafeInteger(run.createdAtMs) && run.createdAtMs > 0 &&
      typeof run.planSourceId === "string" && uuid.test(run.planSourceId) &&
      run.planSourceId === run.planSourceId.toLowerCase() &&
      Number.isSafeInteger(run.sourceCount) && run.sourceCount >= 0 && run.sourceCount <= 64 &&
      typeof run.baselineSha256 === "string" && /^[0-9a-f]{64}$/.test(run.baselineSha256) &&
      (run.targetRepositoryId === null ||
        (typeof run.targetRepositoryId === "string" && uuid.test(run.targetRepositoryId) &&
          run.targetRepositoryId === run.targetRepositoryId.toLowerCase())) &&
      IMS_PHASES.has(run.phase) && IMS_STATUSES.has(run.status);
  }

  function validImsRunRecord(run, projectId) {
    const inheritedRunIds = run?.inheritedRunIds ?? [];
    if (!run || run.version !== 1 || !Number.isSafeInteger(run.revision) || run.revision < 1 ||
        typeof run.id !== "string" || !uuid.test(run.id) || run.id !== run.id.toLowerCase() ||
        run.projectId !== projectId || !Number.isSafeInteger(run.createdAtMs) || run.createdAtMs < 1 ||
        !run.plan || typeof run.plan.sourceId !== "string" || !uuid.test(run.plan.sourceId) ||
        run.plan.sourceId !== run.plan.sourceId.toLowerCase() ||
        typeof run.plan.sha256 !== "string" || !/^[0-9a-f]{64}$/.test(run.plan.sha256) ||
        !Array.isArray(run.sourceBaseline) || run.sourceBaseline.length > 64 ||
        typeof run.baselineSha256 !== "string" || !/^[0-9a-f]{64}$/.test(run.baselineSha256) ||
        (run.targetRepositoryId !== null &&
          (typeof run.targetRepositoryId !== "string" || !uuid.test(run.targetRepositoryId) ||
            run.targetRepositoryId !== run.targetRepositoryId.toLowerCase())) ||
        !IMS_PHASES.has(run.phase) || !IMS_STATUSES.has(run.status) ||
        !Array.isArray(run.gateEvidence) || run.gateEvidence.length > 64 ||
        !Array.isArray(run.decisions) || run.decisions.length > 64 ||
        !Array.isArray(run.generatedModels) || run.generatedModels.length > 128) return false;
    if (run.g2Setup !== undefined && run.g2Setup !== null && !validG2Setup(run.g2Setup)) return false;
    if (run.pilotEvidence !== undefined && run.pilotEvidence !== null &&
        !validPilotEvidence(run.pilotEvidence)) return false;
    const sourceIds = new Set([run.plan.sourceId]);
    for (const source of run.sourceBaseline) {
      if (!source || typeof source.sourceId !== "string" || !uuid.test(source.sourceId) ||
          source.sourceId !== source.sourceId.toLowerCase() || sourceIds.has(source.sourceId) ||
          typeof source.sha256 !== "string" || !/^[0-9a-f]{64}$/.test(source.sha256)) return false;
      sourceIds.add(source.sourceId);
    }
    return run.gateEvidence.every(evidence => evidence &&
      IMS_GATES.has(evidence.gate) &&
      validArtifactName(evidence.artifactName) && typeof evidence.artifactRevision === "string" &&
      uuid.test(evidence.artifactRevision) && evidence.artifactRevision === evidence.artifactRevision.toLowerCase()) &&
      run.decisions.every(decision => decision && typeof decision.id === "string" && uuid.test(decision.id) &&
        decision.id === decision.id.toLowerCase() &&
        IMS_GATES.has(decision.gate) &&
        ["consultant", "business_specialist"].includes(decision.actor) &&
        ["accepted", "rejected"].includes(decision.outcome) &&
        Number.isSafeInteger(decision.decidedAtMs) && decision.decidedAtMs > 0) &&
      run.generatedModels.every(model => model && typeof model.repositoryId === "string" &&
        uuid.test(model.repositoryId) && model.repositoryId === model.repositoryId.toLowerCase() &&
        typeof model.modelId === "string" && uuid.test(model.modelId) &&
        model.modelId === model.modelId.toLowerCase()) &&
      new Set(run.generatedModels.map(model => `${model.repositoryId}:${model.modelId}`)).size ===
        run.generatedModels.length &&
      Array.isArray(inheritedRunIds) && inheritedRunIds.length <= 100 &&
      inheritedRunIds.every(id => typeof id === "string" && uuid.test(id) && id === id.toLowerCase()) &&
      new Set(inheritedRunIds).size === inheritedRunIds.length &&
      (run.forkedFromRunId === undefined ||
        (typeof run.forkedFromRunId === "string" && uuid.test(run.forkedFromRunId) &&
          run.forkedFromRunId === run.forkedFromRunId.toLowerCase())) &&
      (run.rerunReview === undefined ||
        (typeof run.rerunReview.sourceChanges === "string" && run.rerunReview.sourceChanges.trim() &&
          typeof run.rerunReview.expectedChanges === "string" && run.rerunReview.expectedChanges.trim() &&
          typeof run.rerunReview.observedCurrentState === "string" &&
          run.rerunReview.observedCurrentState.trim())) &&
      ((run.forkedFromRunId === undefined) === (run.rerunReview === undefined)) &&
      (run.forkedFromRunId === undefined
        ? inheritedRunIds.length === 0
        : run.phase === "g0" || inheritedRunIds.includes(run.forkedFromRunId));
  }

  function validG2Setup(setup) {
    const fields = [
      "repositoryConfirmed", "emptyRepositoryConfirmed", "languageIds", "documentRootKey",
      "documentRootValue", "smokeSymbolId", "smokeLinkVerified", "allLanguagesVerified",
      "fixtureRemoved", "writeScopeLocked", "writeScopeRepositoryId",
    ];
    return Boolean(setup) && Object.keys(setup).length === fields.length &&
      fields.every(field => Object.hasOwn(setup, field)) &&
      typeof setup.repositoryConfirmed === "boolean" &&
      typeof setup.emptyRepositoryConfirmed === "boolean" &&
      Array.isArray(setup.languageIds) && setup.languageIds.length > 0 &&
      setup.languageIds.length <= 16 && setup.languageIds.every(id =>
        typeof id === "string" && uuid.test(id) && id === id.toLowerCase()) &&
      new Set(setup.languageIds).size === setup.languageIds.length &&
      typeof setup.documentRootKey === "string" && setup.documentRootKey.length > 0 &&
      setup.documentRootKey.length <= 64 && /^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(setup.documentRootKey) &&
      typeof setup.documentRootValue === "string" && setup.documentRootValue.length <= 2048 &&
      (setup.documentRootValue.startsWith("https://") || setup.documentRootValue.startsWith("file:///")) &&
      (setup.smokeSymbolId === null ||
        (typeof setup.smokeSymbolId === "string" && uuid.test(setup.smokeSymbolId) &&
          setup.smokeSymbolId === setup.smokeSymbolId.toLowerCase())) &&
      typeof setup.smokeLinkVerified === "boolean" &&
      typeof setup.allLanguagesVerified === "boolean" &&
      typeof setup.fixtureRemoved === "boolean" &&
      typeof setup.writeScopeLocked === "boolean" &&
      (setup.writeScopeRepositoryId === null ||
        (typeof setup.writeScopeRepositoryId === "string" && uuid.test(setup.writeScopeRepositoryId) &&
          setup.writeScopeRepositoryId === setup.writeScopeRepositoryId.toLowerCase()));
  }

  function g2SetupFromForm(repositoryId) {
    const languageIds = imsG2Languages.value.split(/[,\s]+/).map(id => id.trim().toLowerCase()).filter(Boolean);
    return {
      repositoryConfirmed: imsG2RepositoryConfirmed.checked,
      emptyRepositoryConfirmed: imsG2EmptyConfirmed.checked,
      languageIds,
      documentRootKey: imsG2RootKey.value.trim(),
      documentRootValue: imsG2RootValue.value.trim(),
      smokeSymbolId: imsG2SmokeSymbol.value.trim().toLowerCase() || null,
      smokeLinkVerified: imsG2SmokeLinked.checked,
      allLanguagesVerified: imsG2AllLanguages.checked,
      fixtureRemoved: imsG2FixtureRemoved.checked,
      writeScopeLocked: imsG2ScopeLocked.checked,
      writeScopeRepositoryId: repositoryId || null,
    };
  }

  function g2SetupComplete(setup, repositoryId) {
    return validG2Setup(setup) && setup.repositoryConfirmed && setup.emptyRepositoryConfirmed &&
      Boolean(setup.smokeSymbolId) && setup.smokeLinkVerified && setup.allLanguagesVerified &&
      setup.fixtureRemoved && setup.writeScopeLocked &&
      setup.writeScopeRepositoryId === repositoryId;
  }

  function validPilotEvidence(evidence) {
    const fields = [
      "pilotArea", "detailModelIds", "overviewModelId", "modelsReviewed", "findingsResolved",
      "breakdownsLinked", "translationsVerified", "documentsVerified", "handoffsVerified",
      "clientReviewed", "sourceFidelityReviewed", "reviewNotes",
    ];
    return Boolean(evidence) && Object.keys(evidence).length === fields.length &&
      fields.every(field => Object.hasOwn(evidence, field)) &&
      typeof evidence.pilotArea === "string" && evidence.pilotArea.trim().length > 0 &&
      evidence.pilotArea.length <= 160 && !/[\u0000-\u001f\u007f]/.test(evidence.pilotArea) &&
      Array.isArray(evidence.detailModelIds) && evidence.detailModelIds.length <= 32 &&
      evidence.detailModelIds.every(id =>
        typeof id === "string" && uuid.test(id) && id === id.toLowerCase()) &&
      new Set(evidence.detailModelIds).size === evidence.detailModelIds.length &&
      (evidence.overviewModelId === null ||
        (typeof evidence.overviewModelId === "string" && uuid.test(evidence.overviewModelId) &&
          evidence.overviewModelId === evidence.overviewModelId.toLowerCase() &&
          !evidence.detailModelIds.includes(evidence.overviewModelId))) &&
      [
        "modelsReviewed", "findingsResolved", "breakdownsLinked", "translationsVerified",
        "documentsVerified", "handoffsVerified", "clientReviewed", "sourceFidelityReviewed",
      ].every(field => typeof evidence[field] === "boolean") &&
      typeof evidence.reviewNotes === "string" && evidence.reviewNotes.length <= 16384;
  }

  function pilotEvidenceFromForm() {
    return {
      pilotArea: imsPilotArea.value.trim(),
      detailModelIds: imsPilotDetails.value.split(/[,\s]+/).map(id => id.trim().toLowerCase()).filter(Boolean),
      overviewModelId: imsPilotOverview.value.trim().toLowerCase() || null,
      modelsReviewed: imsPilotModelsReviewed.checked,
      findingsResolved: imsPilotFindingsResolved.checked,
      breakdownsLinked: imsPilotBreakdownsLinked.checked,
      translationsVerified: imsPilotTranslations.checked,
      documentsVerified: imsPilotDocuments.checked,
      handoffsVerified: imsPilotHandoffs.checked,
      clientReviewed: imsPilotClientReviewed.checked,
      sourceFidelityReviewed: imsPilotSourceFidelity.checked,
      reviewNotes: imsPilotReviewNotes.value.trim(),
    };
  }

  function pilotReadyForReview(evidence) {
    return validPilotEvidence(evidence) && evidence.detailModelIds.length > 0 &&
      ((evidence.detailModelIds.length === 1 && evidence.overviewModelId === null) ||
        (evidence.detailModelIds.length > 1 && evidence.overviewModelId !== null)) &&
      evidence.modelsReviewed && evidence.findingsResolved &&
      evidence.breakdownsLinked && evidence.translationsVerified && evidence.documentsVerified &&
      evidence.handoffsVerified;
  }

  function pilotComplete(evidence) {
    return pilotReadyForReview(evidence) && evidence.clientReviewed && evidence.sourceFidelityReviewed;
  }

  function validToolCheck(check, tool) {
    return Boolean(check) && Object.keys(check).length === 4 &&
      Object.hasOwn(check, "tool") && Object.hasOwn(check, "passed") &&
      Object.hasOwn(check, "result") && Object.hasOwn(check, "exception") &&
      check.tool === tool && typeof check.passed === "boolean" &&
      typeof check.result === "string" && check.result.trim().length > 0 &&
      new TextEncoder().encode(check.result).length <= 8192 &&
      !/[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f]/.test(check.result) &&
      (check.exception === null ||
        (typeof check.exception === "string" &&
          new TextEncoder().encode(check.exception).length <= 4096 &&
          !/[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f]/.test(check.exception))) &&
      (check.passed ? !check.exception?.trim() : Boolean(check.exception?.trim()));
  }

  const expansionTools = [
    "review_process_model", "verify_handoffs", "verify_document_links", "list_untranslated_symbols",
  ];
  const q4Tools = [
    "get_navigation_tree", "verify_process_coverage", "verify_handoffs",
    "verify_document_links", "list_orphan_symbols", "list_untranslated_symbols",
  ];

  function validExpansionArtifact(artifact, run) {
    if (!artifact || artifact.version !== 1 || artifact.projectId !== run.projectId ||
        artifact.runId !== run.id || artifact.targetRepositoryId !== run.targetRepositoryId ||
        !Array.isArray(artifact.plannedAreas) || artifact.plannedAreas.length < 1 ||
        artifact.plannedAreas.length > 32 || !Array.isArray(artifact.areas) ||
        artifact.areas.length > artifact.plannedAreas.length) return false;
    const planned = artifact.plannedAreas;
    if (planned.some(area => typeof area !== "string" || !area.trim() ||
        area.length > 160 || /[\u0000-\u001f\u007f]/.test(area)) ||
        new Set(planned).size !== planned.length) return false;
    const areas = artifact.areas;
    if (areas.some(area => !area || typeof area.name !== "string" || !planned.includes(area.name) ||
        !["completed", "out_of_scope"].includes(area.disposition) ||
        !Array.isArray(area.detailModelIds) || area.detailModelIds.length > 32 ||
        area.detailModelIds.some(id => typeof id !== "string" || !uuid.test(id) || id !== id.toLowerCase()) ||
        new Set(area.detailModelIds).size !== area.detailModelIds.length ||
        (area.overviewModelId !== null && (typeof area.overviewModelId !== "string" ||
          !uuid.test(area.overviewModelId) || area.overviewModelId !== area.overviewModelId.toLowerCase() ||
          area.detailModelIds.includes(area.overviewModelId))) ||
        typeof area.reason !== "string" || new TextEncoder().encode(area.reason).length > 4096 ||
        !Array.isArray(area.checks))) return false;
    if (new Set(areas.map(area => area.name)).size !== areas.length) return false;
    return areas.every(area => area.disposition === "completed"
      ? area.detailModelIds.length > 0 &&
        ((area.detailModelIds.length === 1 && area.overviewModelId === null) ||
          (area.detailModelIds.length > 1 && area.overviewModelId !== null)) &&
        !area.reason.trim() && area.checks.length === expansionTools.length &&
        expansionTools.every(tool => area.checks.some(check => check.tool === tool && validToolCheck(check, tool)))
      : area.reason.trim().length > 0 && area.detailModelIds.length === 0 &&
        area.overviewModelId === null && area.checks.length === 0);
  }

  function validL0Artifact(artifact, run) {
    return Boolean(artifact) && artifact.version === 1 && artifact.projectId === run.projectId &&
      artifact.runId === run.id && artifact.targetRepositoryId === run.targetRepositoryId &&
      typeof artifact.modelId === "string" && uuid.test(artifact.modelId) &&
      artifact.modelId === artifact.modelId.toLowerCase() &&
      validToolCheck(artifact.breakdowns, "get_breakdowns") &&
      validToolCheck(artifact.navigation, "get_navigation_tree");
  }

  function validQ4Artifact(artifact, run) {
    return Boolean(artifact) && artifact.version === 1 && artifact.projectId === run.projectId &&
      artifact.runId === run.id && artifact.targetRepositoryId === run.targetRepositoryId &&
      Array.isArray(artifact.checks) && artifact.checks.length === q4Tools.length &&
      new Set(artifact.checks.map(check => check?.tool)).size === q4Tools.length &&
      q4Tools.every(tool => artifact.checks.some(check => validToolCheck(check, tool)));
  }

  function sourceIdsForRun(run) {
    return [run.plan.sourceId, ...run.sourceBaseline.map(source => source.sourceId)];
  }

  function validQ5Artifact(artifact, run) {
    const expected = sourceIdsForRun(run);
    return Boolean(artifact) && artifact.version === 1 && artifact.projectId === run.projectId &&
      artifact.runId === run.id && artifact.targetRepositoryId === run.targetRepositoryId &&
      Array.isArray(artifact.mappedSourceIds) &&
      artifact.mappedSourceIds.length === expected.length &&
      new Set(artifact.mappedSourceIds).size === expected.length &&
      expected.every(id => artifact.mappedSourceIds.includes(id)) &&
      typeof artifact.sourceMap === "string" &&
      new TextEncoder().encode(artifact.sourceMap).length <= MAX_ARTIFACT_BYTES &&
      artifact.sourceMap.trim().length > 0 &&
      !artifact.sourceMap.includes("{{") && !artifact.sourceMap.includes("}}") &&
      !artifact.sourceMap.includes("[TODO]") &&
      expected.every(id => artifact.sourceMap.includes(id));
  }

  function validDeliveryArtifact(artifact, run) {
    return Boolean(artifact) && artifact.version === 1 && artifact.projectId === run.projectId &&
      artifact.runId === run.id && artifact.targetRepositoryId === run.targetRepositoryId &&
      typeof artifact.summary === "string" && artifact.summary.trim().length > 0 &&
      new TextEncoder().encode(artifact.summary).length <= 16384 &&
      typeof artifact.humanTasks === "string" && artifact.humanTasks.trim().length > 0 &&
      new TextEncoder().encode(artifact.humanTasks).length <= 16384 &&
      typeof artifact.reviewNotes === "string" &&
      new TextEncoder().encode(artifact.reviewNotes).length <= 16384;
  }

  function plannedAreasFromForm() {
    return imsExpansionPlannedAreas.value.split(/\r?\n/).map(area => area.trim()).filter(Boolean);
  }

  function toolChecksFromForm(controls) {
    return controls.map(check => ({
      tool: check.tool,
      passed: check.passed.checked,
      result: check.result.value.trim(),
      exception: check.passed.checked ? null : check.exception.value.trim(),
    }));
  }

  function expansionArtifactFromForm(run, areas = imsExpansionAreas.areas) {
    return {
      version: 1,
      projectId: run.projectId,
      runId: run.id,
      targetRepositoryId: run.targetRepositoryId,
      plannedAreas: plannedAreasFromForm(),
      areas,
    };
  }

  function expansionAreaFromForm() {
    const disposition = imsExpansionDisposition.value;
    return {
      name: imsExpansionAreaName.value.trim(),
      disposition,
      detailModelIds: disposition === "completed"
        ? imsExpansionDetails.value.split(/[,\s]+/).map(id => id.trim().toLowerCase()).filter(Boolean)
        : [],
      overviewModelId: disposition === "completed"
        ? imsExpansionOverview.value.trim().toLowerCase() || null
        : null,
      checks: disposition === "completed" ? toolChecksFromForm(imsExpansionChecks) : [],
      reason: disposition === "out_of_scope" ? imsExpansionReason.value.trim() : "",
    };
  }

  function l0ArtifactFromForm(run) {
    return {
      version: 1,
      projectId: run.projectId,
      runId: run.id,
      targetRepositoryId: run.targetRepositoryId,
      modelId: imsL0Model.value.trim().toLowerCase(),
      breakdowns: {
        tool: "get_breakdowns",
        passed: imsL0BreakdownsPassed.checked,
        result: imsL0Breakdowns.value.trim(),
        exception: imsL0BreakdownsPassed.checked ? null : imsL0BreakdownsException.value.trim(),
      },
      navigation: {
        tool: "get_navigation_tree",
        passed: imsL0NavigationPassed.checked,
        result: imsL0Navigation.value.trim(),
        exception: imsL0NavigationPassed.checked ? null : imsL0NavigationException.value.trim(),
      },
    };
  }

  function q4ArtifactFromForm(run) {
    return {
      version: 1,
      projectId: run.projectId,
      runId: run.id,
      targetRepositoryId: run.targetRepositoryId,
      checks: toolChecksFromForm(imsQ4Checks),
    };
  }

  function q5ArtifactFromForm(run) {
    return {
      version: 1,
      projectId: run.projectId,
      runId: run.id,
      targetRepositoryId: run.targetRepositoryId,
      mappedSourceIds: sourceIdsForRun(run),
      sourceMap: imsQ5SourceMap.value,
    };
  }

  function deliveryArtifactFromForm(run) {
    return {
      version: 1,
      projectId: run.projectId,
      runId: run.id,
      targetRepositoryId: run.targetRepositoryId,
      summary: imsDeliverySummary.value.trim(),
      humanTasks: imsDeliveryHumanTasks.value.trim(),
      reviewNotes: imsDeliveryReviewNotes.value.trim(),
    };
  }

  function upsertExpansionArea(areas, next) {
    const index = areas.findIndex(area => area.name === next.name);
    if (index < 0) return [...areas, next];
    return areas.map((area, itemIndex) => itemIndex === index ? next : area);
  }

  function renderExpansionAreas() {
    imsExpansionAreaList.replaceChildren();
    for (const area of imsExpansionAreas.areas) {
      const item = document.createElement("li");
      item.textContent = area.disposition === "completed"
        ? `${area.name}: ${area.detailModelIds.length} detaljmodell(er) och ${area.checks.length} verktygsresultat`
        : `${area.name}: utanför omfattning — ${area.reason}`;
      imsExpansionAreaList.appendChild(item);
    }
    controls();
  }

  function sameImsUploadContext(attempt) {
    return attempt.project === imsActiveProject && Boolean(token.value);
  }

  function sameImsRunContext(attempt) {
    return attempt.project === imsActiveProject && Boolean(token.value);
  }

  function invalidateRerunComparison() {
    if (imsRerunComparison) {
      imsRerunComparison = null;
      imsRerunConfirm.checked = false;
      imsRerunSourceDiff.textContent = "Baslinjevalet har ändrats. Kör jämförelsen igen innan du fortsätter.";
    }
    controls();
  }

  function renderImsSources() {
    imsSources = new Set([...imsSources].sort());
    const selectedPlan = imsSources.has(imsPlanSource.value) ? imsPlanSource.value : "";
    imsPlanSource.replaceChildren();
    const placeholder = document.createElement("option");
    placeholder.value = "";
    placeholder.textContent = "Välj importerad plan";
    imsPlanSource.appendChild(placeholder);
    for (const id of imsSources) {
      const option = document.createElement("option");
      option.value = id;
      option.textContent = `${imsSourceNames.get(id) || "Källa"} · ${id}`;
      imsPlanSource.appendChild(option);
    }
    imsPlanSource.value = selectedPlan;
    imsSourceChoices.replaceChildren();
    for (const id of imsSources) {
      const label = document.createElement("label");
      const checkbox = document.createElement("input");
      checkbox.type = "checkbox";
      checkbox.value = id;
      checkbox.checked = imsSelectedSources.has(id);
      checkbox.addEventListener("change", () => {
        if (checkbox.checked) imsSelectedSources.add(id);
        else imsSelectedSources.delete(id);
        invalidateRerunComparison();
      });
      label.appendChild(checkbox);
      label.appendChild(document.createTextNode(` ${imsSourceNames.get(id) || "Källa"} · ${id}`));
      imsSourceChoices.appendChild(label);
    }
    controls();
  }

  async function loadImsSources(projectId, controller) {
    const selection = imsRunSelection;
    const loaded = [];
    let after = null;
    do {
      const query = `limit=100${after === null ? "" : `&after=${encodeURIComponent(after)}`}`;
      const response = await api(`/v1/projects/${encodeURIComponent(projectId)}/sources?${query}`, {
        signal: controller.signal,
      });
      if (!response.ok) throw new Error("source list failed");
      const page = await readJson(response, 16 * 1024);
      if (generation !== imsActiveGeneration || selection !== imsRunSelection ||
          !page || Object.keys(page).length !== 2 || !Array.isArray(page.sources) ||
          page.sources.length > 100 || !("next_cursor" in page)) throw new Error("invalid source page");
      let previous = after;
      for (const id of page.sources) {
        if (typeof id !== "string" || !uuid.test(id) || id !== id.toLowerCase() ||
            (previous !== null && id <= previous)) throw new Error("invalid source");
        previous = id;
      }
      if (page.next_cursor !== null &&
          (page.sources.length !== 100 || page.next_cursor !== previous)) throw new Error("invalid source cursor");
      loaded.push(...page.sources);
      if (loaded.length > 5000) throw new Error("source limit");
      after = page.next_cursor;
    } while (after !== null);
    if (generation !== imsActiveGeneration || selection !== imsRunSelection) return;
    imsSources = new Set(loaded);
    imsSelectedSources = new Set([...imsSelectedSources].filter(id => imsSources.has(id)));
    renderImsSources();
    imsSourceStatus.textContent = `${loaded.length} projektkälla${loaded.length === 1 ? "" : "or"} inventerade.`;
  }

  async function readImsRun(projectId, runId, signal) {
    const response = await api(
      `/v1/projects/${encodeURIComponent(projectId)}/ims/runs/${encodeURIComponent(runId)}`,
      { signal },
    );
    if (!response.ok) throw new Error("run read failed");
    const run = await readJson(response, 64 * 1024);
    if (!validImsRunRecord(run, projectId) || run.id !== runId) throw new Error("invalid run");
    return run;
  }

  function workflowEvidence(run, gate, name) {
    return [...run.gateEvidence].reverse()
      .find(item => item.gate === gate && item.artifactName === name) || null;
  }

  async function readImsArtifact(projectId, evidence, signal) {
    const response = await api(
      `/v1/projects/${encodeURIComponent(projectId)}/artifacts/${encodeURIComponent(evidence.artifactName)}` +
        `/revisions/${encodeURIComponent(evidence.artifactRevision)}`,
      { signal },
    );
    if (!response.ok) throw new Error("evidence read failed");
    const artifact = parseArtifact(await readJson(response, MAX_ARTIFACT_RECORD_BYTES), projectId, evidence.artifactName);
    if (artifact.revision !== evidence.artifactRevision) throw new Error("evidence revision mismatch");
    return artifact;
  }

  async function saveImsArtifact(projectId, name, text, signal, isCurrent = () => true) {
    if (!validArtifactText(text) || !validArtifactName(name)) throw new Error("invalid workflow artifact");
    let revision = "new";
    const headResponse = await api(
      `/v1/projects/${encodeURIComponent(projectId)}/artifacts/${encodeURIComponent(name)}`,
      { signal },
    );
    if (!isCurrent()) throw new Error("workflow context changed");
    if (headResponse.status === 200) {
      const head = parseArtifact(await readJson(headResponse, MAX_ARTIFACT_RECORD_BYTES), projectId, name);
      if (head.text === text) return head;
      revision = head.revision;
    } else if (headResponse.status !== 404) {
      throw new Error("workflow artifact head unavailable");
    }
    const write = async () => api(
      `/v1/projects/${encodeURIComponent(projectId)}/artifacts/${encodeURIComponent(name)}`,
      { method: "PUT", body: JSON.stringify({ revision, text }), signal },
    );
    try {
      const response = await write();
      if (!isCurrent()) throw new Error("workflow context changed");
      if (response.status === 409) throw new Error("workflow artifact conflict");
      if (response.status === 507) throw new Error("workflow artifact quota");
      if (!response.ok) throw new Error("workflow artifact write failed");
      const artifact = parseArtifact(await readJson(response, MAX_ARTIFACT_RECORD_BYTES), projectId, name);
      if (artifact.text !== text || artifact.revision === revision) throw new Error("invalid workflow artifact result");
      return artifact;
    } catch (error) {
      if (error.message === "workflow artifact conflict" || error.message === "workflow artifact quota") throw error;
      if (!isCurrent()) throw error;
      const verify = await api(
        `/v1/projects/${encodeURIComponent(projectId)}/artifacts/${encodeURIComponent(name)}`,
        { signal },
      );
      if (!isCurrent()) throw new Error("workflow context changed");
      if (!verify.ok) throw new Error("workflow artifact outcome unknown");
      const artifact = parseArtifact(await readJson(verify, MAX_ARTIFACT_RECORD_BYTES), projectId, name);
      if (artifact.text !== text) throw new Error("workflow artifact outcome unknown");
      return artifact;
    }
  }

  async function saveImsCheckpoint(run, fields, signal, isCurrent = () => true) {
    const projectId = run.projectId;
    const body = {
      expectedRevision: run.revision,
      phase: fields.phase,
      status: fields.status,
      targetRepositoryId: fields.targetRepositoryId === undefined
        ? run.targetRepositoryId : fields.targetRepositoryId,
      gateEvidence: fields.gateEvidence || run.gateEvidence,
      decisions: fields.decisions || run.decisions,
      g2Setup: fields.g2Setup === undefined ? (run.g2Setup || null) : fields.g2Setup,
      pilotEvidence: fields.pilotEvidence === undefined ? (run.pilotEvidence || null) : fields.pilotEvidence,
      generatedModels: fields.generatedModels || run.generatedModels,
    };
    const request = () => api(
      `/v1/projects/${encodeURIComponent(projectId)}/ims/runs/${encodeURIComponent(run.id)}`,
      { method: "PATCH", body: JSON.stringify(body), signal },
    );
    try {
      const response = await request();
      if (!isCurrent()) throw new Error("workflow context changed");
      if (response.status === 409) throw new Error("checkpoint conflict");
      if (!response.ok) throw new Error("checkpoint update failed");
      const updated = await readJson(response, 64 * 1024);
      if (!validImsRunRecord(updated, projectId) || updated.revision <= run.revision ||
          updated.phase !== body.phase || updated.status !== body.status ||
          updated.targetRepositoryId !== body.targetRepositoryId ||
          JSON.stringify(updated.g2Setup || null) !== JSON.stringify(body.g2Setup) ||
          JSON.stringify(updated.pilotEvidence || null) !== JSON.stringify(body.pilotEvidence) ||
          JSON.stringify(updated.generatedModels) !== JSON.stringify(body.generatedModels)) {
        throw new Error("invalid checkpoint response");
      }
      return updated;
    } catch (error) {
      if (!isCurrent()) throw error;
      const current = await readImsRun(projectId, run.id, signal);
      if (!isCurrent()) throw error;
      const evidenceApplied = body.gateEvidence.every(item => current.gateEvidence.some(existing =>
        existing.gate === item.gate && existing.artifactName === item.artifactName &&
        existing.artifactRevision === item.artifactRevision));
      const decisionsApplied = body.decisions.every(item => current.decisions.some(existing =>
        existing.id === item.id && existing.outcome === item.outcome));
      const g2Applied = JSON.stringify(current.g2Setup || null) === JSON.stringify(body.g2Setup);
      const pilotApplied = JSON.stringify(current.pilotEvidence || null) === JSON.stringify(body.pilotEvidence);
      const generatedModelsApplied = JSON.stringify(current.generatedModels) === JSON.stringify(body.generatedModels);
      if (current.phase !== body.phase || current.status !== body.status ||
          current.targetRepositoryId !== body.targetRepositoryId || !evidenceApplied ||
          !decisionsApplied || !g2Applied || !pilotApplied || !generatedModelsApplied) {
        throw new Error(error.message === "checkpoint conflict"
          ? "checkpoint conflict" : "checkpoint outcome unknown");
      }
      return current;
    }
  }

  function renderImsWorkflow(run) {
    if (imsExpansionRunId !== run.id) {
      imsExpansionRunId = run.id;
      imsExpansionAreas = {plannedAreas: [], areas: []};
      imsExpansionPlannedAreas.value = "";
      imsExpansionAreaName.value = "";
      imsExpansionDetails.value = "";
      imsExpansionOverview.value = "";
      imsExpansionReason.value = "";
      for (const check of imsExpansionChecks) {
        check.passed.checked = false;
        check.result.value = "";
        check.exception.value = "";
      }
      imsL0Model.value = "";
      imsL0BreakdownsPassed.checked = false;
      imsL0Breakdowns.value = "";
      imsL0BreakdownsException.value = "";
      imsL0NavigationPassed.checked = false;
      imsL0Navigation.value = "";
      imsL0NavigationException.value = "";
      imsQ5SourceMap.value = "";
      for (const check of imsQ4Checks) {
        check.passed.checked = false;
        check.result.value = "";
        check.exception.value = "";
      }
      imsDeliverySummary.value = "";
      imsDeliveryHumanTasks.value = "";
      imsDeliveryReviewNotes.value = "";
    }
    imsActiveRun = run;
    imsSavedG1Text = null;
    imsG0Notes.value = "";
    imsG0Parameters.checked = false;
    imsG0Extract.checked = false;
    imsG0Methodology.checked = false;
    imsG0Repositories.checked = false;
    imsG1Design.value = "";
    imsG2TargetRepository.value = run.targetRepositoryId || "";
    const setup = run.g2Setup || {
      repositoryConfirmed: false,
      emptyRepositoryConfirmed: false,
      languageIds: [],
      documentRootKey: "jaine-g2",
      documentRootValue: "",
      smokeSymbolId: null,
      smokeLinkVerified: false,
      allLanguagesVerified: false,
      fixtureRemoved: false,
      writeScopeLocked: false,
      writeScopeRepositoryId: run.targetRepositoryId || null,
    };
    imsG2RepositoryConfirmed.checked = setup.repositoryConfirmed;
    imsG2EmptyConfirmed.checked = setup.emptyRepositoryConfirmed;
    imsG2Languages.value = setup.languageIds.join(", ");
    imsG2RootKey.value = setup.documentRootKey;
    imsG2RootValue.value = setup.documentRootValue;
    imsG2SmokeSymbol.value = setup.smokeSymbolId || "";
    imsG2ScopeLocked.checked = setup.writeScopeLocked;
    imsG2SmokeLinked.checked = setup.smokeLinkVerified;
    imsG2AllLanguages.checked = setup.allLanguagesVerified;
    imsG2FixtureRemoved.checked = setup.fixtureRemoved;
    const pilot = run.pilotEvidence || {
      pilotArea: "",
      detailModelIds: [],
      overviewModelId: null,
      modelsReviewed: false,
      findingsResolved: false,
      breakdownsLinked: false,
      translationsVerified: false,
      documentsVerified: false,
      handoffsVerified: false,
      clientReviewed: false,
      sourceFidelityReviewed: false,
      reviewNotes: "",
    };
    imsPilotArea.value = pilot.pilotArea;
    imsPilotDetails.value = pilot.detailModelIds.join(", ");
    imsPilotOverview.value = pilot.overviewModelId || "";
    imsPilotModelsReviewed.checked = pilot.modelsReviewed;
    imsPilotFindingsResolved.checked = pilot.findingsResolved;
    imsPilotBreakdownsLinked.checked = pilot.breakdownsLinked;
    imsPilotTranslations.checked = pilot.translationsVerified;
    imsPilotDocuments.checked = pilot.documentsVerified;
    imsPilotHandoffs.checked = pilot.handoffsVerified;
    imsPilotClientReviewed.checked = pilot.clientReviewed;
    imsPilotSourceFidelity.checked = pilot.sourceFidelityReviewed;
    imsPilotReviewNotes.value = pilot.reviewNotes;
    imsG2SmokePath.textContent = `jaine-g2-smoke-${run.id}.md`;
    imsG0Stage.hidden = run.phase !== "g0";
    imsG1Stage.hidden = run.phase !== "g1";
    imsG2Stage.hidden = run.phase !== "handoff" && run.phase !== "g2";
    imsG2ActiveControls.hidden = run.phase !== "g2";
    imsPilotStage.hidden = run.phase !== "pilot";
    imsExpansionStage.hidden = run.phase !== "expansion";
    imsL0Stage.hidden = run.phase !== "l0";
    imsQ4Q5Stage.hidden = run.phase !== "q4_q5";
    imsAcceptanceStage.hidden = run.phase !== "acceptance";
    renderExpansionAreas();
    imsBindChatStatus.textContent = projectBinding === run.projectId
      ? "Den aktuella chatten är kopplad till det här IMS-projektet."
      : projectBinding
        ? "Den aktuella chatten är kopplad till ett annat projekt; välj en separat, obunden chatt."
        : "Koppla en befintlig chatt till projektet för att aktivera IMS-verktygspolicyn.";
    if (run.phase === "g0") {
      imsWorkflowStatus.textContent = "G0 pågår. Spara STATE.md-utkastet eller bekräfta alla krav för att fortsätta till G1.";
      const evidence = workflowEvidence(run, "g0", "STATE.md");
      if (evidence) {
        readImsArtifact(run.projectId, evidence, new AbortController().signal).then(artifact => {
          if (imsActiveRun !== run) return;
          imsG0Notes.value = artifact.text.replace(/^# G0 preparation evidence\n[\s\S]*?\n## Consultant notes\n/, "");
          imsG0Parameters.checked = /^- Parameters confirmed: yes$/m.test(artifact.text);
          imsG0Extract.checked = /^- Extract exists: yes$/m.test(artifact.text);
          imsG0Methodology.checked = /^- Methodology read: yes$/m.test(artifact.text);
          imsG0Repositories.checked = /^- Repository inventory checked: yes$/m.test(artifact.text);
          controls();
        }).catch(() => {
          imsWorkflowStatus.textContent = "G0-evidensen kunde inte läsas; körningen är oförändrad.";
        });
      }
    } else if (run.phase === "g1") {
      imsWorkflowStatus.textContent = run.status === "needs_correction"
        ? "G1 behöver korrigeras enligt granskningsbeslutet." : "G1 pågår. Spara designen för verksamhetsspecialistens granskning.";
      const evidence = workflowEvidence(run, "g1", "G1-DESIGN.md");
      if (evidence) {
        readImsArtifact(run.projectId, evidence, new AbortController().signal).then(artifact => {
          if (imsActiveRun !== run) return;
          imsG1Design.value = artifact.text;
          imsSavedG1Text = artifact.text;
          controls();
        }).catch(() => {
          imsWorkflowStatus.textContent = "G1-designrevisionen kunde inte läsas; körningen är oförändrad.";
        });
      } else {
        imsG1Design.value = `## Process cards

Document candidate processes, sources, scope, process steps, roles, inputs, outputs and open questions.

## CATALOG.md

List roles, systems, governing documents and shared business objects. Record canonical names and aliases.

## SOURCE-MAP.md

Create a skeleton mapping each source document and section to candidate processes. Do not invent coverage.

## Proposed document roots

For each shared document base, record a key, absolute proposed value, title and covered documents or areas.
`;
      }
    } else {
      imsWorkflowStatus.textContent = run.phase === "handoff"
        ? "G1 är godkänd. Kontrollera repository, språk, dokumentrot och skrivscope i läsande chattsteg; starta G2 först när målet är bekräftat."
        : run.phase === "g2"
          ? "G2 pågår. Endast låsning, den angivna dokumentroten och den unika smoke-länken är tillåtna genom projektkopplad chatt."
          : run.phase === "pilot"
            ? run.status === "waiting_for_user"
              ? "Piloten är inskickad. Vänta på verksamhetsspecialistens granskning i Modeling Tool."
              : run.status === "needs_correction"
                ? "Piloten har avvisats. Granska åtgärdslistan och återuppta korrigering innan ny granskning."
                : "Pilot G3 pågår. Spara checkpoints ofta; avbrott kan återupptas från senast sparade evidens."
          : run.phase === "expansion"
            ? "Expandera område för område. Spara varje områdes kontrollresultat innan nästa."
            : run.phase === "l0"
              ? "Skapa och verifiera L0. Fortsätt till Q4/Q5 först när verktygsresultaten är dokumenterade."
              : run.phase === "q4_q5"
                ? "Slutför samtliga Q4-kontroller och mappa varje baslinjekälla i SOURCE-MAP."
                : run.phase === "acceptance"
                  ? run.status === "complete"
                    ? "Leveransen är godkänd och körningen är slutförd."
                    : run.status === "waiting_for_user"
                      ? "Slutrapporten väntar på verksamhetsspecialistens beslut."
                      : run.status === "needs_correction"
                        ? "Slutrapporten behöver korrigeras innan den skickas in igen."
                        : "Förbered den evidensbaserade slutrapporten och lista kvarstående mänskliga uppgifter."
            : "Den här körningen fortsätter i ett senare IMS-steg.";
      imsPilotStatus.textContent = run.phase === "pilot"
        ? `Pilotläge: ${run.status.replaceAll("_", " ")}. Senaste G3-beslut: ${
          run.decisions.filter(decision => decision.gate === "g3").at(-1)?.outcome || "inget"
        }.`
        : "";
    }
    controls();
  }

  function localImsWriteOrigin() {
    return location.protocol === "http:" && location.hostname === "127.0.0.1";
  }

  function appendEvidence(run, gate, artifact) {
    const ref = { gate, artifactName: artifact.name, artifactRevision: artifact.revision };
    return run.gateEvidence.some(item => item.gate === ref.gate &&
      item.artifactName === ref.artifactName && item.artifactRevision === ref.artifactRevision)
      ? run.gateEvidence : [...run.gateEvidence, ref];
  }

  function appendGeneratedModels(run, modelIds) {
    const models = [...run.generatedModels];
    for (const modelId of modelIds) {
      if (!models.some(model => model.repositoryId === run.targetRepositoryId &&
          model.modelId === modelId)) {
        models.push({ repositoryId: run.targetRepositoryId, modelId });
      }
    }
    return models;
  }

  function newImsDecision(gate, actor, outcome) {
    return { id: crypto.randomUUID(), gate, actor, outcome, decidedAtMs: Date.now() };
  }

  function g0ArtifactText(run) {
    return `# G0 preparation evidence

Project: ${run.projectId}
Run: ${run.id}
Plan source: ${run.plan.sourceId}
Source baseline: ${run.sourceBaseline.map(source => source.sourceId).join(", ") || "none"}
Target repository UUID: ${run.targetRepositoryId || "not assigned"}

- Parameters confirmed: ${imsG0Parameters.checked ? "yes" : "no"}
- Extract exists: ${imsG0Extract.checked ? "yes" : "no"}
- Methodology read: ${imsG0Methodology.checked ? "yes" : "no"}
- Repository inventory checked: ${imsG0Repositories.checked ? "yes" : "no"}

## Consultant notes
${imsG0Notes.value.trim()}
`;
  }

  function validG1Design(text) {
    const sections = [
      /^##\s+Process cards\s*$/m,
      /^##\s+CATALOG\.md\s*$/m,
      /^##\s+SOURCE-MAP\.md\s*$/m,
      /^##\s+Proposed document roots\s*$/m,
    ];
    return validArtifactText(text) && sections.every(pattern => pattern.test(text)) &&
      !/\{\{[^{}]+\}\}/.test(text);
  }

  function activeImsContext(projectId, run, generationAtStart, selection) {
    return generation === generationAtStart && imsRunSelection === selection &&
      imsActiveProject === projectId && (!run || imsActiveRun === run);
  }

  async function saveG0(advance) {
    const run = imsActiveRun;
    if (pending || !run || run.phase !== "g0" || !imsG0Notes.value.trim()) return;
    if (advance && !(imsG0Parameters.checked && imsG0Extract.checked &&
        imsG0Methodology.checked && imsG0Repositories.checked)) {
      imsWorkflowStatus.textContent = "Bekräfta alla fyra G0-krav och dokumentera evidensen innan du fortsätter.";
      return;
    }
    if (!localImsWriteOrigin()) {
      imsWorkflowStatus.textContent = "Öppna JAIne via http://127.0.0.1 för att spara arbetsflödesdata.";
      return;
    }
    const message = advance
      ? "Spara STATE.md och registrera din uttryckliga G0-bekräftelse? Detta utför inga modelM8- eller 2c8-skrivningar."
      : "Spara G0-utkastet lokalt i projektet? Inga modelM8- eller 2c8-anrop görs.";
    if (!window.confirm(message)) return;
    const projectId = run.projectId;
    const generationAtStart = generation;
    const selection = imsRunSelection;
    const controller = new AbortController();
    pending = controller;
    imsCheckpointPending = true;
    controls();
    imsWorkflowStatus.textContent = "Sparar G0-evidens …";
    try {
      const current = () => activeImsContext(projectId, run, generationAtStart, selection);
      const artifact = await saveImsArtifact(projectId, "STATE.md", g0ArtifactText(run), controller.signal, current);
      if (!current()) return;
      const decisions = advance
        ? [...run.decisions, newImsDecision("g0", "consultant", "accepted")]
        : run.decisions;
      const updated = await saveImsCheckpoint(run, {
        phase: advance ? "g1" : "g0",
        status: "in_progress",
        gateEvidence: appendEvidence(run, "g0", artifact),
        decisions,
      }, controller.signal, current);
      if (!current()) return;
      imsWorkflowStatus.textContent = advance
        ? "G0 sparad och bekräftad. G1-design kan nu dokumenteras och återupptas."
        : "G0-utkastet sparades lokalt. Det är ännu inte bekräftat och låser inte upp nästa steg.";
      renderImsWorkflow(updated);
    } catch (error) {
      if (activeImsContext(projectId, run, generationAtStart, selection)) {
        imsWorkflowStatus.textContent = error.message === "workflow artifact conflict"
          ? "STATE.md ändrades samtidigt. Läs in projektet igen och stäm av revisionen."
          : error.message === "workflow artifact quota"
            ? "Projektets lagringskvot är full; G0-utkastet sparades inte."
            : error.message === "checkpoint conflict"
              ? "Körningen ändrades i en annan vy. Öppna projektet igen innan du försöker fortsätta."
              : "G0 kunde inte bekräftas säkert. Kontrollera STATE.md och körningen innan du försöker igen.";
      }
    } finally {
      if (pending === controller) pending = null;
      imsCheckpointPending = false;
      if (generationAtStart === generation) controls();
    }
  }

  async function saveG1Design(decisionOutcome) {
    const run = imsActiveRun;
    const text = imsG1Design.value;
    if (pending || !run || run.phase !== "g1" || !validG1Design(text)) {
      imsWorkflowStatus.textContent = "G1-DESIGN.md behöver innehålla processkort, CATALOG.md, SOURCE-MAP.md och föreslagna dokumentrötter utan mallplatshållare.";
      return;
    }
    if (!localImsWriteOrigin()) {
      imsWorkflowStatus.textContent = "Öppna JAIne via http://127.0.0.1 för att spara arbetsflödesdata.";
      return;
    }
    const action = decisionOutcome === "accepted" ? "godkänna designen och gå vidare till handoff" :
      decisionOutcome === "rejected" ? "begära korrigering av designen" : "spara designutkastet";
    if (!window.confirm(`Vill du ${action}? Ingen modelM8- eller 2c8-skrivning utförs.`)) return;
    const projectId = run.projectId;
    const generationAtStart = generation;
    const selection = imsRunSelection;
    const controller = new AbortController();
    pending = controller;
    imsCheckpointPending = true;
    controls();
    imsWorkflowStatus.textContent = "Sparar G1-design …";
    try {
      const current = () => activeImsContext(projectId, run, generationAtStart, selection);
      const artifact = await saveImsArtifact(projectId, "G1-DESIGN.md", text, controller.signal, current);
      if (!current()) return;
      const evidence = appendEvidence(run, "g1", artifact);
      const decision = decisionOutcome
        ? newImsDecision("g1", "business_specialist", decisionOutcome) : null;
      const updated = await saveImsCheckpoint(run, {
        phase: decisionOutcome === "accepted" ? "handoff" : "g1",
        status: decisionOutcome === "rejected" ? "needs_correction" :
          decisionOutcome === "accepted" ? "in_progress" : "waiting_for_user",
        gateEvidence: evidence,
        decisions: decision ? [...run.decisions, decision] : run.decisions,
      }, controller.signal, current);
      if (!current()) return;
      imsSavedG1Text = text;
      imsWorkflowStatus.textContent = decisionOutcome === "accepted"
        ? "G1-design godkänd och sparad. Handoff/G2 återstår; modellskrivning är fortsatt spärrad."
        : decisionOutcome === "rejected"
          ? "Korrigeringsbeslutet sparades. Uppdatera designen och spara en ny revision för granskning."
          : "G1-designen sparades som utkast. Granska den och välj uttryckligen godkänn eller begär korrigering.";
      renderImsWorkflow(updated);
    } catch (error) {
      if (activeImsContext(projectId, run, generationAtStart, selection)) {
        imsWorkflowStatus.textContent = error.message === "workflow artifact conflict"
          ? "G1-DESIGN.md ändrades samtidigt. Öppna projektet igen och stäm av revisionen."
          : error.message === "workflow artifact quota"
            ? "Projektets lagringskvot är full; G1-designen sparades inte."
            : error.message === "checkpoint conflict"
              ? "Körningen ändrades i en annan vy. Öppna projektet igen innan du fortsätter."
              : "G1 kunde inte bekräftas säkert. Kontrollera artefakt och körning innan ett nytt försök.";
      }
    } finally {
      if (pending === controller) pending = null;
      imsCheckpointPending = false;
      if (generationAtStart === generation) controls();
    }
  }

  async function bindImsChat() {
    const run = imsActiveRun;
    const target = imsG2TargetRepository.value.trim().toLowerCase();
    if (pending || !run || !sessionReady || !session || legacyTextOnly() ||
        !uuid.test(target) || repository.value.trim().toLowerCase() !== target ||
        (projectBinding !== null && projectBinding !== undefined && projectBinding !== run.projectId)) return;
    if (projectBinding === run.projectId) {
      imsBindChatStatus.textContent = "Den aktuella chatten är redan kopplad till det här projektet.";
      return;
    }
    if (!window.confirm(`Koppla den aktuella chatten till IMS-projekt ${run.projectId}? Chatten måste använda målrepository ${target}; ändringar kräver separat användargodkännande.`)) return;
    const generationAtStart = generation;
    const id = session;
    const controller = new AbortController();
    pending = controller;
    controls();
    imsBindChatStatus.textContent = "Kopplar och verifierar chattsessionen …";
    try {
      if (projectBinding === undefined) {
        const existing = await readCurrentProject(id, controller.signal);
        if (generationAtStart !== generation || imsActiveRun !== run) return;
        showProjectBinding(existing);
        if (existing && existing !== run.projectId) {
          imsBindChatStatus.textContent = "Chatten är redan kopplad till ett annat projekt; inget ändrades.";
          return;
        }
        if (existing === run.projectId) {
          imsBindChatStatus.textContent = "Chatten är redan kopplad till det här IMS-projektet.";
          return;
        }
      }
      let accepted = null;
      try {
        const response = await api("/v1/session/project", {
          method: "POST",
          body: JSON.stringify({ sessionId: id, projectId: run.projectId }),
          signal: controller.signal,
        });
        if (response.ok) accepted = true;
        else if (response.status < 500) accepted = false;
      } catch {
        // The server may have applied the binding before the response was lost.
      }
      if (generationAtStart !== generation || imsActiveRun !== run) return;
      const binding = await readCurrentProject(id, controller.signal);
      if (generationAtStart !== generation || imsActiveRun !== run) return;
      showProjectBinding(binding);
      imsBindChatStatus.textContent = binding === run.projectId
        ? "Chatten är verifierat kopplad till IMS-projektet. IMS-verktygspolicyn gäller nu."
        : accepted === false
          ? "Kopplingen avvisades. Chatten är oförändrad."
          : "Kopplingens utfall är osäkert; kontrollera aktuell sessionskoppling innan du försöker igen.";
    } catch {
      controller.abort();
      if (generationAtStart === generation) {
        imsBindChatStatus.textContent = "Kopplingens utfall är okänt. Läs in sessionskopplingen innan ett nytt försök.";
      }
    } finally {
      if (pending === controller) pending = null;
      if (generationAtStart === generation) controls();
    }
  }

  function prepareG2Prompt() {
    const run = imsActiveRun;
    const target = imsG2TargetRepository.value.trim().toLowerCase();
    if (pending || !run || !uuid.test(target) || !["handoff", "g2"].includes(run.phase)) return;
    const prompt = run.phase === "handoff"
      ? `Read-only IMS G2 preflight for repository ${target}. Use only list_languages, find_models, list_document_roots, and get_write_scope. Report the exact language UUIDs, whether find_models returned zero models, existing document-root keys/values, and the current write scope. Do not create, link, update, or delete anything.`
      : `Continue only IMS G2 for repository ${target}. Use read-only list_languages/find_models/list_document_roots/get_write_scope as needed. Do not create any model or symbol. The user owns the temporary smoke symbol in Modeling Tool. ${
        imsG2ScopeLocked.checked
          ? `The approved write scope is locked to ${target}. If the exact root ${imsG2RootKey.value.trim()} at ${imsG2RootValue.value.trim()} is absent, create only that root. Link only symbol ${imsG2SmokeSymbol.value.trim().toLowerCase()} to the unique file jaine-g2-smoke-${run.id}.md with title "JAIne G2 Smoke ${run.id}" in every listed language, using that root. Then run verify_document_links without languageId to verify all languages.`
          : `First lock write scope to ${target} and read get_write_scope to confirm it. Stop after reporting; the user must record the lock before any root or link write is allowed.`
      } After the checks, stop. Do not unlink or delete; the user will remove the smoke link, document, and symbol manually in Modeling Tool. Do not perform any other writes.`;
    message.value = prompt;
    message.dispatchEvent?.(new Event("input", { bubbles: true }));
    message.focus?.();
    imsBindChatStatus.textContent = projectBinding === run.projectId
      ? "G2-instruktionen är ifylld i chatten. Läs den och skicka manuellt."
      : "G2-instruktionen är ifylld, men koppla först chatten till IMS-projektet för att tillämpa G2-verktygspolicyn.";
  }

  function g2ArtifactText(run, targetRepositoryId, setup) {
    return JSON.stringify({
      version: 1,
      projectId: run.projectId,
      runId: run.id,
      targetRepositoryId,
      setup,
    }, null, 2);
  }

  async function saveG2(action) {
    const run = imsActiveRun;
    const targetRepositoryId = imsG2TargetRepository.value.trim().toLowerCase();
    const setup = g2SetupFromForm(targetRepositoryId);
    const start = action === "start";
    const approve = action === "approve";
    if (pending || !run || !uuid.test(targetRepositoryId) || !validG2Setup(setup) ||
        (start && run.phase !== "handoff") || (!start && run.phase !== "g2")) {
      imsWorkflowStatus.textContent = "G2 kräver ett giltigt målrepository, språk-UUID:n och en dokumentrot.";
      return;
    }
    if (start && (!setup.repositoryConfirmed || !setup.emptyRepositoryConfirmed)) {
      imsWorkflowStatus.textContent = "Verifiera målrepository och att find_models visade tomt repository innan G2 startas.";
      return;
    }
    if (approve && !g2SetupComplete(setup, targetRepositoryId)) {
      imsWorkflowStatus.textContent = "Pilot kräver verifierad smoke-länk, allPass för samtliga språk, borttagen fixture och låst skrivscope till målrepository.";
      return;
    }
    if (!localImsWriteOrigin()) {
      imsWorkflowStatus.textContent = "Öppna JAIne via http://127.0.0.1 för att spara arbetsflödesdata.";
      return;
    }
    const actionText = start ? "bekräfta G2-förkontrollen" :
      approve ? "bekräfta G2 och låsa upp pilot" : "spara G2-evidensutkastet";
    if (!window.confirm(`Vill du ${actionText}? G2-fixturen måste tas bort manuellt i Modeling Tool innan Pilot låses upp.`)) return;
    const projectId = run.projectId;
    const generationAtStart = generation;
    const selection = imsRunSelection;
    const controller = new AbortController();
    pending = controller;
    imsCheckpointPending = true;
    controls();
    imsWorkflowStatus.textContent = start ? "Startar G2-checkpoint …" : "Sparar G2-evidens …";
    try {
      const current = () => activeImsContext(projectId, run, generationAtStart, selection);
      let gateEvidence = run.gateEvidence;
      let artifact;
      if (!start) {
        artifact = await saveImsArtifact(
          projectId,
          "G2-REPOSITORY.json",
          g2ArtifactText(run, targetRepositoryId, setup),
          controller.signal,
          current,
        );
        if (!current()) return;
        gateEvidence = appendEvidence(run, "g2", artifact);
      }
      const decision = approve
        ? newImsDecision("g2", "consultant", "accepted") : null;
      const updated = await saveImsCheckpoint(run, {
        phase: start ? "g2" : approve ? "pilot" : "g2",
        status: "in_progress",
        targetRepositoryId,
        gateEvidence,
        decisions: decision ? [...run.decisions, decision] : run.decisions,
        g2Setup: setup,
      }, controller.signal, current);
      if (!current()) return;
      imsWorkflowStatus.textContent = start
        ? "G2 startad. Skrivningar är fortsatt begränsade till verifierat scope och den angivna smoke-fixturen."
        : approve
          ? "G2-evidens sparad och konsultens beslut registrerat. Pilot är nu upplåst."
          : "G2-evidensutkast sparat som en versionsbunden projektartefakt.";
      renderImsWorkflow(updated);
    } catch (error) {
      if (activeImsContext(projectId, run, generationAtStart, selection)) {
        imsWorkflowStatus.textContent = error.message === "workflow artifact conflict"
          ? "G2-REPOSITORY.json ändrades samtidigt. Läs in projektet igen och stäm av revisionen."
          : error.message === "workflow artifact quota"
            ? "Projektets lagringskvot är full; G2-evidensen sparades inte."
            : error.message === "checkpoint conflict"
              ? "Körningen ändrades i en annan vy. Öppna projektet igen innan du fortsätter."
              : "G2 kunde inte bekräftas säkert. Kontrollera artefakt, repository och scope innan ett nytt försök.";
      }
    } finally {
      if (pending === controller) pending = null;
      imsCheckpointPending = false;
      if (generationAtStart === generation) controls();
    }
  }

  function preparePilotPrompt() {
    const run = imsActiveRun;
    const target = imsG2TargetRepository.value.trim().toLowerCase();
    const area = imsPilotArea.value.trim();
    const detailModelIds = imsPilotDetails.value.split(/[,\s]+/).map(id => id.trim().toLowerCase()).filter(Boolean);
    const overviewModelId = imsPilotOverview.value.trim().toLowerCase();
    if (pending || !run || run.phase !== "pilot" || !area ||
        !sessionReady || !session || legacyTextOnly() || repository.value.trim().toLowerCase() !== target ||
        projectBinding !== run.projectId || !uuid.test(target)) return;
    const correction = run.decisions.filter(decision => decision.gate === "g3").at(-1)?.outcome === "rejected"
      ? `Address the business specialist's correction list: ${imsPilotReviewNotes.value.trim()}.`
      : "";
    message.value = `Continue pilot G3 for area "${area}" in repository ${target}. Existing detail model IDs: ${
      detailModelIds.join(", ") || "not yet recorded"
    }. Area overview model ID: ${overviewModelId || "not yet recorded"}. Configured languages: ${
      run.g2Setup?.languageIds.join(", ") || "not available"
    }. Use only source material, G1 design and handoff contracts explicitly provided in this chat; if missing, stop and ask instead of inventing content. ${
      correction
    } Model details first: use find_models to avoid duplicates; propose from source-backed text, apply only after explicit approval, run review_process_model and fix/re-review findings. Link each breakdown immediately. Set real translated titles with update_titles (never just flip flags), add only source-backed document links with titles for every language, run verify_document_links without languageId and list_untranslated_symbols. Fetch get_detail_process_scope for every detail; only after all details pass, build the area overview with create_process_map and verify its scope/review. Run verify_handoffs for the pilot contract. Do not start expansion. On tool errors, stop, report the exact tool/error and perform only safe readbacks before any retry. Summarize model IDs and verification outcomes for the consultant; do not claim a check passed unless its tool result was observed.`;
    message.dispatchEvent?.(new Event("input", { bubbles: true }));
    message.focus?.();
    imsPilotStatus.textContent = "Pilotinstruktionen är ifylld i den verifierat projektkopplade chatten. Läs igenom och skicka manuellt.";
  }

  function prepareImsStagePrompt(stage) {
    const run = imsActiveRun;
    const target = imsG2TargetRepository.value.trim().toLowerCase();
    if (pending || !run || run.phase !== stage || run.status !== "in_progress" ||
        !sessionReady || !session || legacyTextOnly() || !uuid.test(target) ||
        repository.value.trim().toLowerCase() !== target || projectBinding !== run.projectId) return;

    let instructions;
    if (stage === "expansion") {
      const area = imsExpansionAreaName.value.trim();
      if (!area) return;
      const plannedAreas = plannedAreasFromForm();
      const details = imsExpansionDetails.value.trim();
      const overview = imsExpansionOverview.value.trim();
      instructions = `Continue IMS expansion for area "${area}" in repository ${target}. Planned areas: ${
        plannedAreas.join(", ") || "not recorded"
      }. Existing detail model IDs: ${details || "not recorded"}. Existing overview model ID: ${
        overview || "not recorded"
      }. Work from the approved G1 design, handoff and source material explicitly present in this project/chat; if any required input is missing, stop and ask instead of inventing it. For completed areas, identify existing models with find_models before proposing; only apply changes after the user approves each write. Review every detail with review_process_model, link its breakdown, verify document links and handoffs, and check untranslated symbols. Build an overview with create_process_map only after all detail models for that area are reviewed and linked. Report observed model IDs and the exact result of review_process_model, verify_handoffs, verify_document_links and list_untranslated_symbols. Do not mark an area complete unless all four results were observed. On tool errors, stop and report the exact error; do not retry mutations blindly.`;
    } else if (stage === "l0") {
      const modelId = imsL0Model.value.trim().toLowerCase();
      const generatedModels = Array.isArray(run.generatedModels) ? run.generatedModels.join(", ") : "";
      instructions = `Continue the IMS L0 stage in repository ${target}. Approved generated model IDs: ${
        generatedModels || "not recorded"
      }. L0 model UUID entered in the workflow: ${modelId || "not recorded"}. Use only these approved models and the recorded handoff/source scope; do not invent missing process content. Review existing process breakdowns and the navigation tree with get_breakdowns and get_navigation_tree, verify that the L0 model covers the approved detail processes, and record the exact observed outputs. Do not create or alter models unless the user explicitly approves the proposed write. If the required scope or any tool output is missing, stop and ask.`;
    } else if (stage === "q4_q5") {
      instructions = `Run the IMS Q4/Q5 verification for repository ${target} as an audit, without repair mutations. Use exactly these checks and report each observed result: get_navigation_tree, verify_process_coverage, verify_handoffs, verify_document_links, list_orphan_symbols, list_untranslated_symbols. For Q5, map every plan/source UUID shown in the workflow to its role and location in the SOURCE-MAP; do not omit IDs or claim coverage without evidence. If a check fails or a source cannot be mapped, report the exact finding and stop for review. Any correction must be separately reviewed and explicitly approved.`;
    } else {
      return;
    }

    message.value = instructions;
    message.dispatchEvent?.(new Event("input", { bubbles: true }));
    message.focus?.();
    const statusElement = stage === "expansion" ? imsExpansionStatus
      : stage === "l0" ? imsL0Status : imsQ4Q5Status;
    statusElement.textContent = "Instruktionen är ifylld i den verifierat projektkopplade chatten. Läs igenom och skicka manuellt.";
  }

  function pilotArtifactText(run, evidence) {
    return JSON.stringify({
      version: 1,
      projectId: run.projectId,
      runId: run.id,
      targetRepositoryId: run.targetRepositoryId,
      evidence,
    }, null, 2);
  }

  async function savePilot(action) {
    const run = imsActiveRun;
    const evidence = pilotEvidenceFromForm();
    const ready = pilotReadyForReview(evidence);
    const complete = pilotComplete(evidence);
    const approve = action === "approve";
    const reject = action === "reject";
    const submit = action === "submit";
    const resume = action === "resume";
    const allowedStatus = action === "save"
      ? run?.status === "in_progress"
      : submit
        ? run?.status === "in_progress"
        : resume
          ? run?.status === "needs_correction"
          : approve || reject
            ? run?.status === "waiting_for_user"
            : false;
    if (pending || !run || run.phase !== "pilot" || !uuid.test(run.targetRepositoryId || "") ||
        !validPilotEvidence(evidence) || !allowedStatus ||
        (submit && !ready) || (approve && !complete) ||
        (reject && (!evidence.clientReviewed || !evidence.reviewNotes.trim()))) {
      imsPilotStatus.textContent = reject
        ? "Begäran om korrigering kräver genomförd klientgranskning och en dokumenterad åtgärdslista."
        : submit && !ready
          ? "Skicka till granskning först när modeller, fynd, breakdowns, översättningar, dokumentlänkar och handoffs är kontrollerade."
          : approve && !complete
            ? "Godkännande kräver samtliga tekniska kontroller samt klientgranskning och källtrohet."
            : "Kontrollera pilotområde, modell-UUID:n och körningens aktuella status.";
      return;
    }
    if (!localImsWriteOrigin()) {
      imsPilotStatus.textContent = "Öppna JAIne via http://127.0.0.1 för att spara pilotens evidens.";
      return;
    }
    const actionText = approve ? "godkänna piloten och låsa upp expansion" :
      reject ? "begära korrigering och pausa skrivningar" :
        submit ? "skicka piloten till verksamhetsgranskning och pausa skrivningar" :
          resume ? "återuppta korrigering och aktivera godkända pilotverktyg" : "spara pilotens arbetsläge";
    if (!window.confirm(`Vill du ${actionText}? G3-beslutet påverkar projektets modellskrivningar.`)) return;
    const projectId = run.projectId;
    const generationAtStart = generation;
    const selection = imsRunSelection;
    const controller = new AbortController();
    pending = controller;
    imsCheckpointPending = true;
    controls();
    imsPilotStatus.textContent = "Sparar pilotens versionsbundna evidens …";
    try {
      const current = () => activeImsContext(projectId, run, generationAtStart, selection);
      const artifact = await saveImsArtifact(
        projectId,
        "PILOT-DELIVERY.json",
        pilotArtifactText(run, evidence),
        controller.signal,
        current,
      );
      if (!current()) return;
      const decision = approve || reject
        ? newImsDecision("g3", "business_specialist", approve ? "accepted" : "rejected")
        : null;
      const updated = await saveImsCheckpoint(run, {
        phase: approve ? "expansion" : "pilot",
        status: approve ? "in_progress" : reject ? "needs_correction" :
          submit ? "waiting_for_user" : "in_progress",
        gateEvidence: appendEvidence(run, "g3", artifact),
        decisions: decision ? [...run.decisions, decision] : run.decisions,
        pilotEvidence: evidence,
        generatedModels: appendGeneratedModels(run, [
          ...evidence.detailModelIds,
          ...(evidence.overviewModelId ? [evidence.overviewModelId] : []),
        ]),
      }, controller.signal, current);
      if (!current()) return;
      imsPilotStatus.textContent = approve
        ? "Verksamhetsspecialistens G3-beslut sparat. Expansion är upplåst."
        : reject
          ? "G3-avslag och åtgärdslista sparade. Skrivningar är pausade tills korrigering uttryckligen återupptas."
          : submit
            ? "Pilotunderlaget sparat och inskickat. Invänta verksamhetsspecialistens beslut i Modeling Tool."
            : resume
              ? "Korrigering återupptagen. Fortsätt i chatten och spara nya evidensrevisioner."
              : "Pilotens arbetsläge sparades. Du kan återuppta det efter avbrott.";
      renderImsWorkflow(updated);
    } catch (error) {
      if (activeImsContext(projectId, run, generationAtStart, selection)) {
        imsPilotStatus.textContent = error.message === "workflow artifact conflict"
          ? "PILOT-DELIVERY.json ändrades samtidigt. Läs in projektet igen och stäm av revisionen."
          : error.message === "workflow artifact quota"
            ? "Projektets lagringskvot är full; pilotunderlaget sparades inte."
            : error.message === "checkpoint conflict"
              ? "Körningen ändrades i en annan vy. Öppna projektet igen innan du fortsätter."
              : "Pilotens checkpoint kunde inte sparas säkert. Kontrollera artefakt och körning innan nytt försök.";
      }
    } finally {
      if (pending === controller) pending = null;
      imsCheckpointPending = false;
      if (generationAtStart === generation) controls();
    }
  }

  async function persistImsEvidenceStage(config) {
    const run = imsActiveRun;
    if (pending || !run || run.phase !== config.expectedPhase) return false;
    if (!localImsWriteOrigin()) {
      config.statusElement.textContent = "Öppna JAIne via http://127.0.0.1 för att spara arbetsflödesdata.";
      return false;
    }
    const projectId = run.projectId;
    const generationAtStart = generation;
    const selection = imsRunSelection;
    const controller = new AbortController();
    pending = controller;
    imsCheckpointPending = true;
    controls();
    config.statusElement.textContent = "Sparar revisionsbunden evidens …";
    try {
      const current = () => activeImsContext(projectId, run, generationAtStart, selection);
      let gateEvidence = run.gateEvidence;
      for (const item of config.artifacts) {
        const artifact = await saveImsArtifact(
          projectId,
          item.name,
          JSON.stringify(item.value, null, 2),
          controller.signal,
          current,
        );
        if (!current()) return;
        gateEvidence = appendEvidence({...run, gateEvidence}, item.gate, artifact);
      }
      const updated = await saveImsCheckpoint(run, {
        phase: config.phase || run.phase,
        status: config.status,
        gateEvidence,
        decisions: [...run.decisions, ...(config.decisions || [])],
        generatedModels: appendGeneratedModels(run, config.modelIds || []),
      }, controller.signal, current);
      if (!current()) return false;
      config.statusElement.textContent = config.successText;
      renderImsWorkflow(updated);
      return true;
    } catch (error) {
      if (activeImsContext(projectId, run, generationAtStart, selection)) {
        config.statusElement.textContent = error.message === "workflow artifact conflict"
          ? "Evidensen ändrades samtidigt. Läs in körningen igen innan du försöker på nytt."
          : error.message === "workflow artifact quota"
            ? "Projektets lagringskvot är full; evidensen sparades inte."
            : error.message === "checkpoint conflict"
              ? "Körningen ändrades i en annan vy. Öppna projektet igen innan du fortsätter."
              : "Evidensen kunde inte bekräftas säkert. Kontrollera artefakt och körning innan nytt försök.";
      }
      return false;
    } finally {
      if (pending === controller) pending = null;
      imsCheckpointPending = false;
      if (generationAtStart === generation) controls();
    }
  }

  async function loadImsEvidenceStage(config) {
    const run = imsActiveRun;
    const evidence = run && workflowEvidence(run, config.gate, config.name);
    if (pending || !run || !evidence) return;
    const projectId = run.projectId;
    const generationAtStart = generation;
    const selection = imsRunSelection;
    const controller = new AbortController();
    pending = controller;
    controls();
    config.statusElement.textContent = "Läser sparad evidens …";
    try {
      const artifact = await readImsArtifact(projectId, evidence, controller.signal);
      if (!activeImsContext(projectId, run, generationAtStart, selection)) return;
      const value = JSON.parse(artifact.text);
      if (!config.valid(value, run)) throw new Error("invalid evidence");
      config.apply(value);
      config.statusElement.textContent = "Sparad evidens inläst. Kontrollera innehållet innan du fortsätter.";
    } catch {
      if (activeImsContext(projectId, run, generationAtStart, selection)) {
        config.statusElement.textContent = "Sparad evidens kunde inte läsas eller valideras.";
      }
    } finally {
      if (pending === controller) pending = null;
      controls();
    }
  }

  async function saveExpansionArea() {
    const run = imsActiveRun;
    const artifact = run && expansionArtifactFromForm(run, upsertExpansionArea(
      imsExpansionAreas.areas,
      expansionAreaFromForm(),
    ));
    if (!run || !artifact || !validExpansionArtifact(artifact, run) ||
        !artifact.plannedAreas.includes(imsExpansionAreaName.value.trim())) {
      imsExpansionStatus.textContent = "Kontrollera planerade områden, modell-ID:n och varje verktygsresultat eller dokumenterat undantag.";
      return;
    }
    if (artifact.areas.some(area => area.name === imsExpansionAreaName.value.trim()) &&
        !window.confirm("Ersätta områdets senast sparade checkpoint?")) return;
    const savedArea = artifact.areas.find(area => area.name === imsExpansionAreaName.value.trim());
    const saved = await persistImsEvidenceStage({
      expectedPhase: "expansion",
      phase: "expansion",
      status: "in_progress",
      artifacts: [{gate: "expansion", name: "IMS-EXPANSION.json", value: artifact}],
      modelIds: savedArea?.detailModelIds.concat(savedArea.overviewModelId || []) || [],
      statusElement: imsExpansionStatus,
      successText: "Områdets evidens sparad. Nästa område kan nu dokumenteras.",
    });
    if (!saved) return;
    imsExpansionAreas = {plannedAreas: artifact.plannedAreas, areas: artifact.areas};
    renderExpansionAreas();
  }

  async function approveExpansion() {
    const run = imsActiveRun;
    const artifact = run && expansionArtifactFromForm(run, imsExpansionAreas.areas);
    if (!run || !validExpansionArtifact(artifact, run) ||
        artifact.areas.length !== artifact.plannedAreas.length ||
        !workflowEvidence(run, "expansion", "IMS-EXPANSION.json")) {
      imsExpansionStatus.textContent = "Spara samtliga planerade områden innan expansionen kan godkännas.";
      return;
    }
    if (!window.confirm("Bekräfta att alla områden är slutförda eller uttryckligen avgränsade. Fortsätta till L0?")) return;
    await persistImsEvidenceStage({
      expectedPhase: "expansion",
      phase: "l0",
      status: "in_progress",
      artifacts: [],
      decisions: [newImsDecision("expansion", "consultant", "accepted")],
      statusElement: imsExpansionStatus,
      successText: "Expansionen är avstämd. Nästa steg är L0.",
    });
  }

  async function saveL0() {
    const run = imsActiveRun;
    const artifact = run && l0ArtifactFromForm(run);
    if (!run || !validL0Artifact(artifact, run)) {
      imsL0Status.textContent = "Ange L0-modellens UUID samt observerade breakdown- och navigationresultat. Undantag kräver förklaring.";
      return;
    }
    if (!window.confirm("Bekräfta konsultens L0-avstämning och fortsätt till Q4/Q5?")) return;
    await persistImsEvidenceStage({
      expectedPhase: "l0",
      phase: "q4_q5",
      status: "in_progress",
      artifacts: [{gate: "l0", name: "L0-DELIVERY.json", value: artifact}],
      decisions: [newImsDecision("l0", "consultant", "accepted")],
      modelIds: [artifact.modelId],
      statusElement: imsL0Status,
      successText: "L0-resultat och avstämning sparade. Fortsätt med Q4/Q5.",
    });
  }

  async function submitQ4Q5() {
    const run = imsActiveRun;
    const q4 = run && q4ArtifactFromForm(run);
    const q5 = run && q5ArtifactFromForm(run);
    if (!run || !validQ4Artifact(q4, run) || !validQ5Artifact(q5, run)) {
      imsQ4Q5Status.textContent = "Varje Q4-verktyg kräver ett resultat och godkänt eller dokumenterat undantag. SOURCE-MAP måste innehålla samtliga baslinje-ID:n.";
      return;
    }
    if (!window.confirm("Bekräfta att Q4-resultat och komplett SOURCE-MAP har stämts av?")) return;
    await persistImsEvidenceStage({
      expectedPhase: "q4_q5",
      phase: "acceptance",
      status: "in_progress",
      artifacts: [
        {gate: "q4", name: "Q4-VALIDATION.json", value: q4},
        {gate: "q5", name: "Q5-SOURCE-MAP.json", value: q5},
      ],
      decisions: [
        newImsDecision("q4", "consultant", "accepted"),
        newImsDecision("q5", "consultant", "accepted"),
      ],
      statusElement: imsQ4Q5Status,
      successText: "Q4/Q5 avstämt. Förbered slutrapport och kvarstående mänskliga uppgifter.",
    });
  }

  async function saveDelivery(action) {
    const run = imsActiveRun;
    const artifact = run && deliveryArtifactFromForm(run);
    const valid = run && validDeliveryArtifact(artifact, run);
    if (!valid) {
      imsDeliveryStatus.textContent = "Sammanfattningen och kvarstående mänskliga uppgifter måste vara dokumenterade.";
      return;
    }
    const submit = action === "submit";
    const reject = action === "reject";
    const approve = action === "approve";
    if (reject && !artifact.reviewNotes.trim()) {
      imsDeliveryStatus.textContent = "Avslag kräver en tydlig korrigeringsnotering.";
      return;
    }
    if ((reject || approve) &&
        !window.confirm(reject
          ? "Begära korrigering? Modellskrivningar förblir spärrade tills körningen återupptas."
          : "Godkänna leveransen och slutföra körningen? Efter godkännande blir den skrivskyddad.")) return;
    await persistImsEvidenceStage({
      expectedPhase: "acceptance",
      phase: "acceptance",
      status: approve ? "complete" : reject ? "needs_correction" : "waiting_for_user",
      artifacts: [{gate: "delivery", name: "IMS-DELIVERY.json", value: artifact}],
      decisions: reject || approve
        ? [newImsDecision("delivery", "business_specialist", approve ? "accepted" : "rejected")]
        : [],
      statusElement: imsDeliveryStatus,
      successText: approve
        ? "Leveransen är godkänd och körningen slutförd."
        : reject
          ? "Avslag sparat. Uppdatera rapporten och skicka in på nytt efter korrigering."
          : "Slutrapporten är inskickad för verksamhetsspecialistens granskning.",
    });
  }

  async function importImsSource() {
    if (pending || !imsActiveProject || (imsUploadAttempt && !sameImsUploadContext(imsUploadAttempt))) return;
    if (!localImsWriteOrigin()) {
      imsSourceStatus.textContent = "Öppna JAIne via http://127.0.0.1 för att importera källor.";
      return;
    }
    const generationAtStart = generation;
    const selection = imsRunSelection;
    const sourceSelection = imsSourceSelection;
    const file = imsUploadAttempt ? null : imsSourceFile.files && imsSourceFile.files[0];
    if (!imsUploadAttempt && (!file || imsSourceFile.files.length !== 1)) return;
    const controller = new AbortController();
    pending = controller;
    controls();
    let attempt = imsUploadAttempt;
    let imported = false;
    try {
      if (!attempt) {
        if (file.size > MAX_SOURCE_BYTES) throw new Error("file size");
        const bytes = new Uint8Array(await file.arrayBuffer());
        if (generation !== generationAtStart || imsRunSelection !== selection ||
            imsSourceSelection !== sourceSelection || imsActiveProject === null) return;
        if (bytes.length !== file.size || bytes.length > MAX_SOURCE_BYTES) throw new Error("file size");
        const text = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
        const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
        if (generation !== generationAtStart || imsRunSelection !== selection ||
            imsSourceSelection !== sourceSelection || imsActiveProject === null) return;
        attempt = {
          generation: generationAtStart, project: imsActiveProject, selection: sourceSelection,
          id: crypto.randomUUID(), bytes, text,
          sha256: Array.from(digest, byte => byte.toString(16).padStart(2, "0")).join(""),
          name: file.name, uncertain: false,
        };
      }
      if (!window.confirm(`Importera ${attempt.name} som en oföränderlig källa i projekt ${attempt.project}?\nKäll-ID: ${attempt.id}. Innehållet skickas inte till chatten eller 2c8.`)) return;
      if (!sameImsUploadContext(attempt)) return;
      imsUploadAttempt = attempt;
      attempt.uncertain = true;
      imsSourceStatus.textContent = `Importerar ${attempt.name} …`;
      const response = await api(
        `/v1/projects/${encodeURIComponent(attempt.project)}/sources/${encodeURIComponent(attempt.id)}`,
        { method: "PUT", headers: { "Content-Type": "text/plain; charset=utf-8" },
          body: attempt.bytes, signal: controller.signal },
      );
      if (!sameImsUploadContext(attempt)) return;
      if (response.status === 409) {
        attempt.uncertain = false;
        throw new Error("source conflict");
      }
      if (response.status === 507) {
        attempt.uncertain = false;
        throw new Error("source quota");
      }
      if (!response.ok) throw new Error("source write");
      const saved = await readJson(response, MAX_SOURCE_RECORD_BYTES);
      if (!sameImsUploadContext(attempt) || !saved || Object.keys(saved).length !== 5 ||
          saved.version !== 1 || saved.project_id !== attempt.project || saved.source_id !== attempt.id ||
          saved.sha256 !== attempt.sha256 || saved.text !== attempt.text) throw new Error("invalid source response");
      imsSourceNames.set(attempt.id, attempt.name);
      imsUploadAttempt = null;
      imported = true;
      imsSourceFile.value = "";
      imsSourceSelection += 1;
      await loadImsSources(attempt.project, controller);
      if (imsActiveProject === attempt.project) {
        imsSourceStatus.textContent = `Källa ${attempt.name} importerad (${attempt.id}). ${imsSources.size} källor inventerade.`;
      }
    } catch (error) {
      if (attempt && imsUploadAttempt === attempt && sameImsUploadContext(attempt)) {
        imsSourceStatus.textContent = error.message === "source conflict"
          ? `Käll-ID-konflikt för ${attempt.id}; inget innehåll har ersatts. Överge försöket och kontrollera källinventeringen.`
          : error.message === "source quota"
            ? "Projektets lagringskvot är full; filen importerades inte."
            : attempt.uncertain
              ? `Importens utfall är okänt för ${attempt.id}. Återuppta med samma ID och innehåll eller överge försöket efter kontroll.`
              : "Källan importerades inte. Kontrollera filens UTF-8-format och projektets lagring.";
      } else if (imported && generationAtStart === generation && imsActiveProject === attempt.project) {
        imsSourceStatus.textContent = `Källa ${attempt.name} importerades, men inventeringen kunde inte uppdateras. Uppdatera projektet för att kontrollera källan.`;
      } else if (error.message === "file size") {
        imsSourceStatus.textContent = "Källfilen överskrider gränsen på 4 MiB.";
      } else if (generationAtStart === generation) {
        imsSourceStatus.textContent = "Källfilen måste vara giltig UTF-8-text.";
      }
    } finally {
      if (pending === controller) pending = null;
      if (generationAtStart === generation) controls();
    }
  }

  async function loadImsSourceInventory() {
    if (pending || !imsActiveProject) return;
    const controller = new AbortController();
    pending = controller;
    controls();
    imsSourceStatus.textContent = "Läser källinventering …";
    try {
      await loadImsSources(imsActiveProject, controller);
    } catch {
      if (imsActiveProject) imsSourceStatus.textContent = "Källinventeringen kunde inte hämtas.";
    } finally {
      if (pending === controller) pending = null;
      controls();
    }
  }

  function rerunComparisonMatchesSelection() {
    if (!imsRerunComparison || !imsRerunSourceRun ||
        imsRerunComparison.sourceRunId !== imsRerunSourceRun.id ||
        imsRerunSource.value !== imsRerunSourceRun.id) return false;
    const sourceIds = [...imsSelectedSources].filter(id => id !== imsPlanSource.value).sort();
    return imsRerunComparison.planSourceId === imsPlanSource.value &&
      JSON.stringify(imsRerunComparison.sourceIds) === JSON.stringify(sourceIds) &&
      imsRerunComparison.targetRepositoryId === (imsTargetRepository.value.trim().toLowerCase() || null);
  }

  function phaseLabel(phase) {
    return ({
      g0: "G0 — börja om från början",
      g1: "G1 — analys och design",
      handoff: "Handoff-kontrakt",
      g2: "G2 — målrepository",
      pilot: "Pilot G3",
      expansion: "Områdesexpansion",
      l0: "L0 — navigering",
      q4_q5: "Q4/Q5 — konsolidering",
      acceptance: "Leveransacceptans",
    })[phase] || phase;
  }

  function priorGatesForPhase(phase) {
    const gates = {
      g0: [],
      g1: ["g0"],
      handoff: ["g0", "g1"],
      g2: ["g0", "g1"],
      pilot: ["g0", "g1", "g2"],
      expansion: ["g0", "g1", "g2", "g3"],
      l0: ["g0", "g1", "g2", "g3", "expansion"],
      q4_q5: ["g0", "g1", "g2", "g3", "expansion", "l0"],
      acceptance: ["g0", "g1", "g2", "g3", "expansion", "l0", "q4", "q5"],
    };
    return gates[phase] || null;
  }

  function canRerunAtPhase(run, phase) {
    const required = priorGatesForPhase(phase);
    if (!required || run.status === "blocked" || run.status === "needs_correction") return false;
    const ranks = ["g0", "g1", "handoff", "g2", "pilot", "expansion", "l0", "q4_q5", "acceptance"];
    if (ranks.indexOf(run.phase) < ranks.indexOf(phase)) return false;
    const actors = {g0: "consultant", g1: "business_specialist", g2: "consultant",
      g3: "business_specialist", expansion: "consultant", l0: "consultant",
      q4: "consultant", q5: "consultant"};
    return required.every(gate => {
      const decision = [...run.decisions].reverse().find(item => item.gate === gate);
      return decision?.outcome === "accepted" && decision.actor === actors[gate] &&
        run.gateEvidence.some(item => item.gate === gate);
    });
  }

  function renderRerunPhases(run, baselineMatches = false, targetMatches = false) {
    imsRerunPhase.replaceChildren();
    const phases = [["g0", phaseLabel("g0")]];
    if (baselineMatches && targetMatches) {
      for (const phase of ["g1", "handoff", "g2", "pilot", "expansion", "l0", "q4_q5", "acceptance"]) {
        if (canRerunAtPhase(run, phase)) phases.push([phase, phaseLabel(phase)]);
      }
    }
    for (const [value, label] of phases) {
      const option = document.createElement("option");
      option.value = value;
      option.textContent = label;
      imsRerunPhase.appendChild(option);
    }
    imsRerunPhase.value = "g0";
  }

  async function selectRerunSource(runId) {
    if (pending || !imsActiveProject) return;
    imsRerunSourceRun = null;
    imsRerunComparison = null;
    imsRerunConfirm.checked = false;
    imsRerunExpected.value = "";
    imsRerunCurrent.value = "";
    imsRerunSourceDiff.textContent = "";
    renderRerunPhases(null);
    if (!runId) {
      imsRerunStatus.textContent = "";
      controls();
      return;
    }
    const projectId = imsActiveProject;
    const selection = imsRunSelection;
    const generationAtStart = generation;
    const controller = new AbortController();
    pending = controller;
    imsRerunStatus.textContent = "Läser avstämd körning …";
    controls();
    try {
      const run = await readImsRun(projectId, runId, controller.signal);
      if (generationAtStart !== generation || selection !== imsRunSelection || imsActiveProject !== projectId) return;
      imsRerunSourceRun = run;
      imsTargetRepository.value = run.targetRepositoryId || "";
      imsRerunExpected.value = "";
      imsRerunCurrent.value = "";
      renderRerunPhases(run);
      imsRerunSourceDiff.textContent = `Vald baslinje: körning ${run.id}, fas ${phaseLabel(run.phase)}, ` +
        `plan ${run.plan.sourceId}, ${run.sourceBaseline.length} källor. Välj den nya plan- och källbaslinjen ovan och jämför.`;
      imsRerunStatus.textContent = "Historisk körning inläst skrivskyddat.";
    } catch {
      if (generationAtStart === generation && selection === imsRunSelection) {
        imsRerunSourceRun = null;
        imsRerunStatus.textContent = "Körningen kunde inte verifieras; ingen omkörning är förberedd.";
      }
    } finally {
      if (pending === controller) pending = null;
      controls();
    }
  }

  async function compareRerunBaseline() {
    if (pending || !imsActiveProject || !imsRerunSourceRun ||
        !imsSources.has(imsPlanSource.value)) return;
    const projectId = imsActiveProject;
    const sourceRun = imsRerunSourceRun;
    const selection = imsRunSelection;
    const generationAtStart = generation;
    const planSourceId = imsPlanSource.value;
    const sourceIds = [...imsSelectedSources].filter(id => id !== planSourceId).sort();
    const targetRepositoryId = imsTargetRepository.value.trim().toLowerCase() || null;
    if (sourceIds.length > 64 ||
        (targetRepositoryId !== null && !uuid.test(targetRepositoryId))) return;
    const controller = new AbortController();
    pending = controller;
    imsRerunComparison = null;
    imsRerunSourceDiff.textContent = "Verifierar valda källsnapshots och beräknar skillnader …";
    controls();
    try {
      const readSnapshot = async sourceId => {
        const response = await api(
          `/v1/projects/${encodeURIComponent(projectId)}/sources/${encodeURIComponent(sourceId)}`,
          { signal: controller.signal },
        );
        if (!response.ok) throw new Error("source unavailable");
        const source = await readJson(response, MAX_SOURCE_RECORD_BYTES);
        if (!source || source.version !== 1 || source.project_id !== projectId ||
            source.source_id !== sourceId || typeof source.text !== "string" ||
            typeof source.sha256 !== "string" || !/^[0-9a-f]{64}$/.test(source.sha256)) {
          throw new Error("invalid source");
        }
        const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(source.text)));
        const observed = Array.from(digest, byte => byte.toString(16).padStart(2, "0")).join("");
        if (observed !== source.sha256) throw new Error("source hash mismatch");
        return {sourceId, sha256: observed, text: source.text};
      };
      const [newPlan, ...newSources] = await Promise.all([planSourceId, ...sourceIds].map(readSnapshot));
      if (generationAtStart !== generation || selection !== imsRunSelection ||
          imsActiveProject !== projectId || imsRerunSourceRun !== sourceRun) return;
      const old = new Map([
        [sourceRun.plan.sourceId, sourceRun.plan.sha256],
        ...sourceRun.sourceBaseline.map(source => [source.sourceId, source.sha256]),
      ]);
      const current = new Map([
        [newPlan.sourceId, newPlan.sha256],
        ...newSources.map(source => [source.sourceId, source.sha256]),
      ]);
      const added = [...current.keys()].filter(id => !old.has(id)).sort();
      const removed = [...old.keys()].filter(id => !current.has(id)).sort();
      const changed = [...current.keys()].filter(id => old.has(id) && old.get(id) !== current.get(id)).sort();
      const planChanged = sourceRun.plan.sourceId !== newPlan.sourceId ||
        sourceRun.plan.sha256 !== newPlan.sha256;
      const lines = [
        `Plan: ${planChanged ? `${sourceRun.plan.sourceId} → ${newPlan.sourceId} (ändrad)` : `${newPlan.sourceId} (oförändrad)`}`,
        `Tillagda källor: ${added.join(", ") || "inga"}`,
        `Borttagna källor: ${removed.join(", ") || "inga"}`,
        `Ändrade innehållshashar med samma ID: ${changed.join(", ") || "inga"}`,
        `Baslinje: ${old.size === current.size && !planChanged && !added.length && !removed.length && !changed.length ? "exakt match" : "ändrad"}`,
      ];
      const baselineMatches = old.size === current.size && !planChanged && !added.length && !removed.length && !changed.length;
      const targetMatches = targetRepositoryId === sourceRun.targetRepositoryId;
      if (!baselineMatches || !targetMatches) {
        imsRerunPhase.value = "g0";
        renderRerunPhases(sourceRun, false, false);
        lines.push("Startfas begränsad till G0; tidigare grindar kan inte ärvas när baslinje eller målrepository ändras.");
      } else {
        renderRerunPhases(sourceRun, true, true);
      }
      imsRerunComparison = {
        sourceRunId: sourceRun.id,
        planSourceId,
        sourceIds,
        targetRepositoryId,
        baselineMatches,
        targetMatches,
        sourceChanges: lines.join("\n"),
      };
      imsRerunSourceDiff.textContent = imsRerunComparison.sourceChanges;
      imsRerunStatus.textContent = "Jämförelsen är klar. Kontrollera 2c8-läget separat innan du startar.";
    } catch {
      if (generationAtStart === generation && selection === imsRunSelection &&
          imsActiveProject === projectId && imsRerunSourceRun === sourceRun) {
        imsRerunComparison = null;
        imsRerunSourceDiff.textContent = "Källbaslinjen kunde inte verifieras.";
        imsRerunStatus.textContent = "Baslinjen kunde inte verifieras; ingen omkörning är förberedd.";
      }
    } finally {
      if (pending === controller) pending = null;
      controls();
    }
  }

  function prepareRerunPrompt() {
    if (pending || !imsRerunSourceRun || !rerunComparisonMatchesSelection() ||
        !sessionReady || !session || legacyTextOnly() || projectBinding !== imsActiveProject ||
        repository.value.trim().toLowerCase() !== imsTargetRepository.value.trim().toLowerCase()) return;
    message.value = `Perform a read-only 2c8 state review for repository ${imsTargetRepository.value.trim().toLowerCase()} before a new IMS run. Source run: ${
      imsRerunSourceRun.id
    }. Proposed starting phase: ${imsRerunPhase.value}. Compare the expected changes entered in the IMS rerun form with the current repository. Use read-only modelM8 calls only, including get_navigation_tree and get_process_overview where applicable. Do not replay old calls, propose or apply writes, or claim rollback. Report observed model IDs, navigation and differences; stop if the repository cannot be read or the target does not match.`;
    message.dispatchEvent?.(new Event("input", { bubbles: true }));
    message.focus?.();
    imsRerunStatus.textContent = "Skrivskyddad jämförelseinstruktion ifylld i den verifierat projektkopplade chatten. Läs igenom och skicka manuellt.";
  }

  async function createImsRerun() {
    if (pending || !imsActiveProject || !imsRerunSourceRun ||
        !rerunComparisonMatchesSelection() || !imsRerunConfirm.checked ||
        !imsRerunExpected.value.trim() || !imsRerunCurrent.value.trim()) return;
    if (!localImsWriteOrigin()) {
      imsRerunStatus.textContent = "Öppna JAIne via http://127.0.0.1 för att skapa en omkörning.";
      return;
    }
    const runId = crypto.randomUUID();
    const payload = {
      runId,
      planSourceId: imsPlanSource.value,
      sourceIds: [...imsSelectedSources].filter(id => id !== imsPlanSource.value).sort(),
      targetRepositoryId: imsTargetRepository.value.trim().toLowerCase() || null,
      sourceRunId: imsRerunSourceRun.id,
      startPhase: imsRerunPhase.value,
      rerunReview: {
        sourceChanges: imsRerunComparison.sourceChanges,
        expectedChanges: imsRerunExpected.value.trim(),
        observedCurrentState: imsRerunCurrent.value.trim(),
      },
    };
    if (!window.confirm(`Skapa en ny körning ${runId} från ${payload.sourceRunId} vid ${phaseLabel(payload.startPhase)}? Detta anropar inte modelM8 och återspelar inga 2c8-ändringar. Inga ändringar i 2c8 kan garanteras återställda; framtida skrivningar kräver separata godkännanden.`)) return;
    imsRunAttempt = {
      generation,
      project: imsActiveProject,
      payload,
    };
    await createImsRun();
  }

  async function createImsRun() {
    if (pending || !imsActiveProject || (imsActiveRun && imsActiveRun.status !== "complete")) return;
    if (!localImsWriteOrigin()) {
      imsWorkflowStatus.textContent = "Öppna JAIne via http://127.0.0.1 för att starta en körning.";
      return;
    }
    const projectId = imsActiveProject;
    const generationAtStart = generation;
    const selection = imsRunSelection;
    const controller = new AbortController();
    pending = controller;
    controls();
    let created = false;
    imsWorkflowStatus.textContent = imsRunAttempt
    ? `Återupptar körning ${imsRunAttempt.payload.runId} …`
      : "Kontrollerar plan och baslinje …";
    try {
      let attempt = imsRunAttempt;
      if (!attempt) {
        const planSourceId = imsPlanSource.value;
        const sourceIds = [...imsSelectedSources].filter(id => id !== planSourceId).sort();
        const target = imsTargetRepository.value.trim();
        if (!imsSources.has(planSourceId) || sourceIds.length > 64 ||
            (target && (!uuid.test(target) || target !== target.toLowerCase()))) {
          imsWorkflowStatus.textContent = "Välj en plan, högst 64 övriga källor och ett giltigt målrepository-UUID (eller lämna det tomt).";
          return;
        }
        const sourceResponse = await api(
          `/v1/projects/${encodeURIComponent(projectId)}/sources/${encodeURIComponent(planSourceId)}`,
          { signal: controller.signal },
        );
        if (generationAtStart !== generation || selection !== imsRunSelection || imsActiveProject !== projectId) return;
        if (!sourceResponse.ok) throw new Error("plan unavailable");
        const source = await readJson(sourceResponse, MAX_SOURCE_RECORD_BYTES);
        if (!source || source.version !== 1 || source.project_id !== projectId ||
            source.source_id !== planSourceId || typeof source.text !== "string" ||
            typeof source.sha256 !== "string" || !/^[0-9a-f]{64}$/.test(source.sha256)) {
          throw new Error("invalid plan");
        }
        const planBytes = new TextEncoder().encode(source.text);
        const planHash = new Uint8Array(await crypto.subtle.digest("SHA-256", planBytes));
        if (generationAtStart !== generation || selection !== imsRunSelection || imsActiveProject !== projectId) return;
        const observedHash = Array.from(planHash, byte => byte.toString(16).padStart(2, "0")).join("");
        if (observedHash !== source.sha256) throw new Error("invalid plan hash");
        const placeholders = source.text.match(/\{\{[^{}]+\}\}/g) || [];
        if (placeholders.length) {
          throw new Error(`placeholders:${placeholders.slice(0, 5).join(", ")}`);
        }
        attempt = {
          generation: generationAtStart,
          project: projectId,
          payload: {
            runId: crypto.randomUUID(), planSourceId, sourceIds,
            targetRepositoryId: target || null,
          },
        };
        if (!window.confirm(`Starta G0 med plan ${planSourceId} och ${sourceIds.length} källor? Målrepository: ${target || "ännu inte tilldelat"}. Detta skapar endast en lokal körningspost.`)) return;
        imsRunAttempt = attempt;
      } else if (!sameImsRunContext(attempt)) {
        return;
      }
      if (generationAtStart !== generation || selection !== imsRunSelection ||
          imsActiveProject !== projectId || !sameImsRunContext(attempt)) return;
      imsWorkflowStatus.textContent = `Skapar G0-körning ${attempt.payload.runId} …`;
      const response = await api(
        `/v1/projects/${encodeURIComponent(attempt.project)}/ims/runs`,
        { method: "POST", body: JSON.stringify(attempt.payload), signal: controller.signal },
      );
      if (!sameImsRunContext(attempt)) return;
      if (!response.ok) throw new Error("run create");
      const run = await readJson(response, 64 * 1024);
      if (!validImsRunRecord(run, attempt.project) || run.id !== attempt.payload.runId ||
          run.phase !== (attempt.payload.startPhase || "g0") || run.revision !== 1) {
        throw new Error("invalid run response");
      }
      imsRunAttempt = null;
      created = true;
      imsWorkflowStatus.textContent = run.forkedFromRunId
        ? `Ny omkörning skapades från ${run.forkedFromRunId} vid ${phaseLabel(run.phase)}. Ingen modellåtgärd återspelades.`
        : "G0-körningen skapades. Fortsätt med konsultens förberedelsechecklista.";
      renderImsWorkflow(run);
    } catch (error) {
      if (generationAtStart === generation && selection === imsRunSelection && imsActiveProject === projectId) {
        imsWorkflowStatus.textContent = error.message.startsWith("placeholders:")
          ? `Planen innehåller mallplatshållare (${error.message.slice("placeholders:".length)}). Importera en ifylld plan; ingen körning skapades.`
          : error.message === "plan unavailable" || error.message === "invalid plan" || error.message === "invalid plan hash"
            ? "Planens källa kunde inte verifieras; ingen körning startades."
            : imsRunAttempt
              ? `Körningens utfall kan vara okänt. Återuppta med samma ID ${imsRunAttempt.payload.runId}, eller kontrollera historiken innan du överger försöket.`
              : "Körningen kunde inte startas. Kontrollera plan, källor och projektlagring.";
      }
    } finally {
      if (pending === controller) pending = null;
      controls();
    }
    if (created && generationAtStart === generation && imsActiveProject === projectId) {
      await openImsProject(projectId);
    }
  }

  function renderImsRuns(project, runs) {
    const phases = {
      g0: "G0 — Förbered", g1: "G1 — Analys och design", handoff: "Handoff-kontrakt",
      g2: "G2 — Målrepository", pilot: "Pilot", expansion: "Områdesexpansion",
      l0: "L0 — Navigering", q4_q5: "Q4–Q5 — Konsolidering", acceptance: "Leveransgodkännande",
    };
    const statuses = {
      in_progress: "Pågår", waiting_for_user: "Väntar på användare",
      needs_correction: "Behöver korrigeras", blocked: "Blockerad", complete: "Klar",
    };
    imsProjectTitle.textContent = project.definition.name;
    imsProjectDetail.hidden = false;
    imsWorkspace.hidden = false;
    imsRuns.replaceChildren();
    imsRerunSource.replaceChildren();
    const rerunPlaceholder = document.createElement("option");
    rerunPlaceholder.value = "";
    rerunPlaceholder.textContent = "Välj en tidigare körning";
    imsRerunSource.appendChild(rerunPlaceholder);
    imsRerunSourceRun = null;
    imsRerunComparison = null;
    imsRerunSource.value = "";
    imsRerunExpected.value = "";
    imsRerunCurrent.value = "";
    imsRerunConfirm.checked = false;
    imsRerunSourceDiff.textContent = "";
    imsRerunStatus.textContent = "";
    renderRerunPhases(null);
    if (runs.length === 0) {
      imsActiveRun = null;
      imsG0Stage.hidden = true;
      imsG1Stage.hidden = true;
      imsG2Stage.hidden = true;
      imsPilotStage.hidden = true;
      imsProjectSummary.textContent = `Projekt-ID: ${project.id} · Inga arbetskörningar ännu.`;
      imsProjectNext.textContent = "Nästa steg: importera planen och källunderlaget, välj baslinje och starta G0.";
      imsRunStatus.textContent = "Inga arbetskörningar sparade ännu.";
      imsWorkflowStatus.textContent = "Välj en plan bland projektets källor för att starta en beständig G0-körning.";
      controls();
      return;
    }
    const latest = runs[0];
    imsProjectSummary.textContent = `Projekt-ID: ${project.id} · Senaste fas: ${phases[latest.phase]} · Status: ${statuses[latest.status]} · Målrepository: ${latest.targetRepositoryId || "Ej angivet"}`;
    imsProjectNext.textContent = `Senaste baslinje: plan ${latest.planSourceId}, ${latest.sourceCount} källor.`;
    for (const [index, run] of runs.entries()) {
      const item = document.createElement("li");
      const card = document.createElement("article");
      card.className = "ims-run-card";
      const heading = document.createElement("h4");
      heading.textContent = `${index === 0 ? "Senaste körning · " : ""}${phases[run.phase]} — ${statuses[run.status]}`;
      const created = document.createElement("p");
      created.textContent = `Skapad: ${new Date(run.createdAtMs).toLocaleString()}`;
      const target = document.createElement("p");
      target.textContent = `Målrepository: ${run.targetRepositoryId || "Ej angivet"}`;
      const baseline = document.createElement("p");
      baseline.textContent = `Plan: ${run.planSourceId} · Källor: ${run.sourceCount} · SHA-256: ${run.baselineSha256}`;
      const identity = document.createElement("p");
      identity.textContent = `Körnings-ID: ${run.id}`;
      const rerunOption = document.createElement("option");
      rerunOption.value = run.id;
      rerunOption.textContent = `${phases[run.phase]} · ${run.id}`;
      imsRerunSource.appendChild(rerunOption);
      const rerunButton = document.createElement("button");
      rerunButton.type = "button";
      rerunButton.textContent = "Granska som omkörningsbas";
      rerunButton.addEventListener("click", () => {
        imsRerunSource.value = run.id;
        return selectRerunSource(run.id);
      });
      card.appendChild(heading);
      card.appendChild(created);
      card.appendChild(target);
      card.appendChild(baseline);
      card.appendChild(identity);
      card.appendChild(rerunButton);
      item.appendChild(card);
      imsRuns.appendChild(item);
    }
    imsRunStatus.textContent = `Visar ${runs.length} arbetskörning${runs.length === 1 ? "" : "ar"}${runs.length >= 1000 ? " (lagringens historikgräns nådd)." : "."}`;
    controls();
  }

  async function openImsProject(projectId) {
    if (pending || !token.value || !imsLibraryProjects.has(projectId)) return;
    const project = imsLibraryProjects.get(projectId);
    const generationAtStart = generation;
    const selection = ++imsRunSelection;
    imsActiveProject = projectId;
    imsActiveGeneration = generationAtStart;
    imsActiveRun = null;
    imsSources = new Set();
    imsSelectedSources = new Set();
    imsTargetRepository.value = "";
    imsPlanSource.replaceChildren();
    imsSourceChoices.replaceChildren();
    imsSourceStatus.textContent = "";
    imsWorkflowStatus.textContent = "Hämtar projektets källor och körningshistorik …";
    imsWorkspace.hidden = false;
    if (imsUploadAttempt && imsUploadAttempt.project !== projectId) {
      imsSourceStatus.textContent = `Importförsöket för projekt ${imsUploadAttempt.project} måste återupptas där eller överges uttryckligen.`;
    }
    if (imsRunAttempt && imsRunAttempt.project !== projectId) {
      imsWorkflowStatus.textContent = `Körningsförsöket för projekt ${imsRunAttempt.project} måste återupptas där eller överges uttryckligen.`;
    }
    const controller = new AbortController();
    pending = controller;
    imsProjectDetail.hidden = false;
    imsProjectTitle.textContent = project.definition.name;
    imsProjectSummary.textContent = `Projekt-ID: ${projectId}`;
    imsProjectNext.textContent = "";
    imsRuns.replaceChildren();
    imsProjectStatus.textContent = "";
    imsRunStatus.textContent = "Hämtar körningshistorik …";
    controls();
    const runs = [];
    let after = null;
    try {
      do {
        const query = `limit=100${after === null ? "" : `&after=${encodeURIComponent(after)}`}`;
        const response = await api(`/v1/projects/${encodeURIComponent(projectId)}/ims/runs?${query}`, {
          signal: controller.signal,
        });
        if (!response.ok) throw new Error("run history failed");
        const page = await readJson(response);
        if (generationAtStart !== generation || selection !== imsRunSelection) return;
        if (!Array.isArray(page.runs) || page.runs.length > 100 || !("nextCursor" in page)) {
          throw new Error("invalid run page");
        }
        let previous = after;
        for (const run of page.runs) {
          if (!validImsRun(run, projectId, previous)) throw new Error("invalid run");
          previous = run.id;
        }
        if (page.nextCursor !== null &&
            (page.runs.length !== 100 || page.nextCursor !== previous)) {
          throw new Error("invalid run cursor");
        }
        runs.push(...page.runs);
        if (runs.length > 1000) throw new Error("run history limit exceeded");
        after = page.nextCursor;
      } while (after !== null);
      if (generationAtStart !== generation || selection !== imsRunSelection) return;
      runs.sort((left, right) => right.createdAtMs - left.createdAtMs || right.id.localeCompare(left.id));
      renderImsRuns(project, runs);
      await loadImsSources(projectId, controller);
      if (runs.length) {
        const run = await readImsRun(projectId, runs[0].id, controller.signal);
        if (generationAtStart !== generation || selection !== imsRunSelection) return;
        renderImsWorkflow(run);
      }
    } catch {
      controller.abort();
      if (generationAtStart === generation && selection === imsRunSelection) {
        imsRunStatus.textContent = "Körningshistoriken kunde inte hämtas. Projektet har inte ändrats.";
      }
    } finally {
      if (generationAtStart === generation && pending === controller) {
        pending = null;
        controls();
      }
    }
  }

  loadImsProjects.addEventListener("click", () => loadImsProjectPage(null));
  moreImsProjects.addEventListener("click", () => {
    if (imsProjectPageCursor !== null && imsLibraryProjects.size < 5000) {
      return loadImsProjectPage(imsProjectPageCursor);
    }
  });
  imsSourceFile.addEventListener("change", () => {
    imsSourceSelection += 1;
    if (imsUploadAttempt && !imsUploadAttempt.uncertain) imsUploadAttempt = null;
    imsSourceStatus.textContent = imsUploadAttempt
      ? `Importens utfall är okänt för ${imsUploadAttempt.id}; återuppta samma fil eller överge försöket.`
      : "";
    controls();
  });
  imsImportSource.addEventListener("click", importImsSource);
  imsAbandonSource.addEventListener("click", () => {
    const attempt = imsUploadAttempt;
    if (pending || !attempt ||
        !window.confirm(`Överge importförsöket ${attempt.id}? Källan kan redan finnas. Kontrollera projektets källinventering först.`)) return;
    imsUploadAttempt = null;
    imsSourceFile.value = "";
    imsSourceSelection += 1;
    imsSourceStatus.textContent = `Försöket övergavs. Kontrollera om ${attempt.id} redan finns innan du importerar igen.`;
    controls();
  });
  imsLoadSources.addEventListener("click", loadImsSourceInventory);
  imsPlanSource.addEventListener("change", invalidateRerunComparison);
  imsTargetRepository.addEventListener("input", invalidateRerunComparison);
  imsCreateRun.addEventListener("click", createImsRun);
  imsRerunSource.addEventListener("change", () => selectRerunSource(imsRerunSource.value));
  imsRerunPhase.addEventListener("change", () => {
    imsRerunConfirm.checked = false;
    controls();
  });
  imsRerunCompare.addEventListener("click", compareRerunBaseline);
  imsRerunPrompt.addEventListener("click", prepareRerunPrompt);
  imsRerunExpected.addEventListener("input", controls);
  imsRerunCurrent.addEventListener("input", controls);
  imsRerunConfirm.addEventListener("change", controls);
  imsCreateRerun.addEventListener("click", createImsRerun);
  imsAbandonRun.addEventListener("click", () => {
    const attempt = imsRunAttempt;
    if (pending || !attempt ||
        !window.confirm(`Överge körningsförsöket ${attempt.payload.runId}? Det kan redan finnas. Kontrollera historiken innan du startar en ny körning.`)) return;
    imsRunAttempt = null;
    imsWorkflowStatus.textContent = `Försöket övergavs. Kontrollera historiken för ${attempt.payload.runId} innan en ny körning skapas.`;
    controls();
  });
  for (const checkbox of [imsG0Parameters, imsG0Extract, imsG0Methodology, imsG0Repositories]) {
    checkbox.addEventListener("change", controls);
  }
  imsG0Notes.addEventListener("input", controls);
  imsSaveG0.addEventListener("click", () => saveG0(false));
  imsSubmitG0.addEventListener("click", () => saveG0(true));
  imsG1Design.addEventListener("input", controls);
  imsSaveG1.addEventListener("click", () => saveG1Design(null));
  imsApproveG1.addEventListener("click", () => saveG1Design("accepted"));
  imsRejectG1.addEventListener("click", () => saveG1Design("rejected"));
  imsG2TargetRepository.addEventListener("input", controls);
  for (const input of [
    imsG2RepositoryConfirmed, imsG2EmptyConfirmed, imsG2ScopeLocked,
    imsG2SmokeLinked, imsG2AllLanguages, imsG2FixtureRemoved,
  ]) input.addEventListener("change", controls);
  for (const input of [imsG2Languages, imsG2RootKey, imsG2RootValue, imsG2SmokeSymbol]) {
    input.addEventListener("input", controls);
  }
  imsBindChat.addEventListener("click", bindImsChat);
  imsG2Prompt.addEventListener("click", prepareG2Prompt);
  imsStartG2.addEventListener("click", () => saveG2("start"));
  imsSaveG2.addEventListener("click", () => saveG2("draft"));
  imsApproveG2.addEventListener("click", () => saveG2("approve"));
  for (const input of [
    imsPilotArea, imsPilotDetails, imsPilotOverview, imsPilotReviewNotes,
  ]) input.addEventListener("input", controls);
  for (const input of [
    imsPilotModelsReviewed, imsPilotFindingsResolved, imsPilotBreakdownsLinked,
    imsPilotTranslations, imsPilotDocuments, imsPilotHandoffs,
    imsPilotClientReviewed, imsPilotSourceFidelity,
  ]) input.addEventListener("change", controls);
  imsPilotPrompt.addEventListener("click", preparePilotPrompt);
  imsSavePilot.addEventListener("click", () => savePilot("save"));
  imsSubmitPilot.addEventListener("click", () => savePilot("submit"));
  imsResumePilot.addEventListener("click", () => savePilot("resume"));
  imsRejectPilot.addEventListener("click", () => savePilot("reject"));
  imsApprovePilot.addEventListener("click", () => savePilot("approve"));
  for (const input of [
    imsExpansionPlannedAreas, imsExpansionAreaName, imsExpansionDetails,
    imsExpansionOverview, imsExpansionReason,
    ...imsExpansionChecks.flatMap(check => [check.result, check.exception]),
  ]) input.addEventListener("input", controls);
  imsExpansionDisposition.addEventListener("change", controls);
  for (const check of imsExpansionChecks) check.passed.addEventListener("change", controls);
  imsLoadExpansion.addEventListener("click", () => loadImsEvidenceStage({
    gate: "expansion",
    name: "IMS-EXPANSION.json",
    statusElement: imsExpansionStatus,
    valid: validExpansionArtifact,
    apply: artifact => {
      imsExpansionAreas = {plannedAreas: artifact.plannedAreas, areas: artifact.areas};
      imsExpansionPlannedAreas.value = artifact.plannedAreas.join("\n");
      renderExpansionAreas();
    },
  }));
  imsSaveExpansionArea.addEventListener("click", saveExpansionArea);
  imsApproveExpansion.addEventListener("click", approveExpansion);
  imsExpansionPrompt.addEventListener("click", () => prepareImsStagePrompt("expansion"));
  for (const input of [
    imsL0Model, imsL0Breakdowns, imsL0BreakdownsException,
    imsL0Navigation, imsL0NavigationException,
  ]) input.addEventListener("input", controls);
  for (const input of [imsL0BreakdownsPassed, imsL0NavigationPassed]) {
    input.addEventListener("change", controls);
  }
  imsL0Prompt.addEventListener("click", () => prepareImsStagePrompt("l0"));
  imsLoadL0.addEventListener("click", () => loadImsEvidenceStage({
    gate: "l0",
    name: "L0-DELIVERY.json",
    statusElement: imsL0Status,
    valid: validL0Artifact,
    apply: artifact => {
      imsL0Model.value = artifact.modelId;
      imsL0BreakdownsPassed.checked = artifact.breakdowns.passed;
      imsL0Breakdowns.value = artifact.breakdowns.result;
      imsL0BreakdownsException.value = artifact.breakdowns.exception || "";
      imsL0NavigationPassed.checked = artifact.navigation.passed;
      imsL0Navigation.value = artifact.navigation.result;
      imsL0NavigationException.value = artifact.navigation.exception || "";
    },
  }));
  imsSaveL0.addEventListener("click", saveL0);
  for (const input of [
    imsQ5SourceMap, ...imsQ4Checks.flatMap(check => [check.result, check.exception]),
  ]) input.addEventListener("input", controls);
  for (const check of imsQ4Checks) check.passed.addEventListener("change", controls);
  imsQ4Q5Prompt.addEventListener("click", () => prepareImsStagePrompt("q4_q5"));
  imsLoadQ4Q5.addEventListener("click", async () => {
    await loadImsEvidenceStage({
      gate: "q4",
      name: "Q4-VALIDATION.json",
      statusElement: imsQ4Q5Status,
      valid: validQ4Artifact,
      apply: artifact => {
        for (const check of imsQ4Checks) {
          const saved = artifact.checks.find(item => item.tool === check.tool);
          if (!saved) continue;
          check.passed.checked = saved.passed;
          check.result.value = saved.result;
          check.exception.value = saved.exception || "";
        }
      },
    });
    await loadImsEvidenceStage({
      gate: "q5",
      name: "Q5-SOURCE-MAP.json",
      statusElement: imsQ4Q5Status,
      valid: validQ5Artifact,
      apply: artifact => { imsQ5SourceMap.value = artifact.sourceMap; },
    });
  });
  imsSubmitQ4Q5.addEventListener("click", submitQ4Q5);
  for (const input of [imsDeliverySummary, imsDeliveryHumanTasks, imsDeliveryReviewNotes]) {
    input.addEventListener("input", controls);
  }
  imsLoadDelivery.addEventListener("click", () => loadImsEvidenceStage({
    gate: "delivery",
    name: "IMS-DELIVERY.json",
    statusElement: imsDeliveryStatus,
    valid: validDeliveryArtifact,
    apply: artifact => {
      imsDeliverySummary.value = artifact.summary;
      imsDeliveryHumanTasks.value = artifact.humanTasks;
      imsDeliveryReviewNotes.value = artifact.reviewNotes;
    },
  }));
  imsSubmitDelivery.addEventListener("click", () => saveDelivery("submit"));
  imsRejectDelivery.addEventListener("click", () => saveDelivery("reject"));
  imsApproveDelivery.addEventListener("click", () => saveDelivery("approve"));
  readModel.addEventListener("click", async () => {
    if (pending || !sessionReady || !session) return;
    const generationAtStart = generation;
    const id = session;
    const controller = new AbortController();
    pending = controller;
    currentModel.textContent = "Aktuell modell: läser …";
    modelStatus.textContent = "";
    controls();
    const timer = setTimeout(() => controller.abort(), 20000);
    try {
      const current = await readCurrentModel(id, controller.signal);
      if (generationAtStart !== generation) return;
      if (controller.signal.aborted) throw new Error("aborted");
      currentModel.textContent = current;
    } catch {
      controller.abort();
      if (generationAtStart === generation) {
        currentModel.textContent = "Aktuell modell: okänd";
        modelStatus.textContent = "Sessionens modellval kunde inte läsas.";
      }
    } finally {
      clearTimeout(timer);
      if (generationAtStart === generation && pending === controller) {
        pending = null;
        controls();
      }
    }
  });
  loadModels.addEventListener("click", async () => {
    if (pending || !sessionReady || (copilotPatSession && sessionPat === null)) return;
    const generationAtStart = generation;
    const id = session;
    const controller = new AbortController();
    pending = controller;
    availableModels = new Set();
    models.replaceChildren();
    controls();
    modelStatus.textContent = "Hämtar modeller …";
    try {
      const provider = copilotProvider || "ollama";
      const response = await api(`/v1/providers/${encodeURIComponent(provider)}/models`, {
        ...(copilotPatSession ? { method: "POST", body: "{}", headers: { "X-JAIne-Copilot-PAT": sessionPat } } : {}),
        signal: controller.signal,
      });
      if (!response.ok) throw new Error("provider lookup failed");
      const result = await readJson(response);
      if (generationAtStart !== generation) return;
      if (!Array.isArray(result.models) || result.models.length > 1000 ||
          result.models.some(item => !item || typeof item.id !== "string" || !item.id ||
            item.id.length > 512 || /[\u0000-\u001f\u007f]/.test(item.id) ||
            (sessionPat && item.id.includes(sessionPat)) || (token.value && item.id.includes(token.value)))) {
        throw new Error("unavailable provider");
      }
      const current = await readCurrentModel(id, controller.signal);
      if (generationAtStart !== generation) return;
      availableModels = new Set(result.models.map(item => item.id));
      for (const name of availableModels) {
        const option = document.createElement("option");
        option.value = name;
        option.textContent = name;
        models.appendChild(option);
      }
      currentModel.textContent = current;
      modelStatus.textContent = availableModels.size ? "" : "Inga modeller är tillgängliga.";
    } catch {
      controller.abort();
      if (generationAtStart === generation) {
        currentModel.textContent = "Aktuell modell: okänd";
        modelStatus.textContent = "Modellerna eller sessionens modell kunde inte hämtas.";
      }
    } finally {
      if (generationAtStart === generation) {
        pending = null;
        controls();
      }
    }
  });
  selectModel.addEventListener("click", async () => {
    if (pending || !sessionReady || (copilotPatSession && sessionPat === null) || !availableModels.has(models.value)) return;
    const generationAtStart = generation;
    const id = session;
    const controller = new AbortController();
    pending = controller;
    controls();
    modelStatus.textContent = "Väljer modell …";
    try {
      let accepted = null;
      try {
        const response = await api("/v1/session/model", {
          method: "POST",
          headers: copilotPatSession ? { "X-JAIne-Copilot-PAT": sessionPat } : {},
          body: JSON.stringify({ sessionId: id, provider: copilotProvider || "ollama", model: models.value }),
          signal: controller.signal,
        });
        if (response.ok) accepted = true;
        else if (response.status < 500) accepted = false;
      } catch {
        // The server may have applied the selection before the response was lost.
      }
      if (generationAtStart !== generation) return;
      const current = await readCurrentModel(id, controller.signal);
      if (generationAtStart !== generation) return;
      currentModel.textContent = current;
      modelStatus.textContent = accepted === true ? "" : accepted === false
        ? "Valet avvisades. Den aktuella modellen har lästs om."
        : "Valets utfall var osäkert. Den aktuella modellen har lästs om.";
    } catch {
      controller.abort();
      if (generationAtStart === generation) {
        currentModel.textContent = "Aktuell modell: okänd";
        modelStatus.textContent = "Modellvalets utfall är okänt. Hämta modeller igen för att läsa aktuell modell.";
      }
    } finally {
      if (generationAtStart === generation) {
        pending = null;
        controls();
      }
    }
  });
  async function loadProjectPage(after) {
    if (pending || !sessionReady || legacyTextOnly()) return;
    const generationAtStart = generation;
    const id = session;
    const controller = new AbortController();
    pending = controller;
    if (after === null) {
      availableProjects = new Set();
      projectCursor = null;
      projects.replaceChildren();
      showProjectBinding(undefined);
    }
    controls();
    projectStatus.textContent = "Hämtar projekt …";
    try {
      const query = `limit=10${after === null ? "" : `&after=${encodeURIComponent(after)}`}`;
      const response = await api(`/v1/project-pages?${query}`, { signal: controller.signal });
      if (!response.ok) throw new Error("project list failed");
      const result = await readJson(response);
      if (generationAtStart !== generation) return;
      if (!Array.isArray(result.projects) || result.projects.length > 10 || !("nextCursor" in result)) {
        throw new Error("invalid project page");
      }
      let previous = after;
      const encoder = new TextEncoder();
      for (const project of result.projects) {
        if (!project || project.version !== 1 || typeof project.id !== "string" ||
            !uuid.test(project.id) || project.id !== project.id.toLowerCase() ||
            (previous !== null && project.id <= previous) || !project.definition ||
            typeof project.definition.name !== "string" || !project.definition.name.trim() ||
            encoder.encode(project.definition.name).length > 256 ||
            typeof project.definition.description !== "string" ||
            encoder.encode(project.definition.description).length > 8192) {
          throw new Error("invalid project");
        }
        previous = project.id;
      }
      if (result.nextCursor !== null &&
          (result.projects.length !== 10 || result.nextCursor !== previous)) {
        throw new Error("invalid project cursor");
      }
      const binding = await readCurrentProject(id, controller.signal);
      if (generationAtStart !== generation) return;
      for (const project of result.projects) {
        const option = document.createElement("option");
        option.value = project.id;
        option.textContent = `${project.definition.name} (${project.id})`;
        projects.appendChild(option);
        availableProjects.add(project.id);
      }
      projectCursor = result.nextCursor;
      showProjectBinding(binding);
      projectStatus.textContent = availableProjects.size >= 5000 && projectCursor
        ? "Visningen är begränsad till 5 000 projekt."
        : availableProjects.size ? "" : "Inga projekt hittades.";
    } catch {
      controller.abort();
      if (generationAtStart === generation) {
        projectCursor = null;
        showProjectBinding(undefined);
        projectStatus.textContent = "Projekt eller sessionskoppling kunde inte hämtas.";
      }
    } finally {
      if (generationAtStart === generation) {
        pending = null;
        controls();
      }
    }
  }
  loadProjects.addEventListener("click", () => loadProjectPage(null));
  moreProjects.addEventListener("click", () => {
    if (projectCursor !== null && availableProjects.size < 5000) return loadProjectPage(projectCursor);
  });
  selectProject.addEventListener("click", async () => {
    if (pending || legacyTextOnly() || !sessionReady || projectBinding !== null || !availableProjects.has(projects.value)) return;
    const generationAtStart = generation;
    const id = session;
    const projectId = projects.value;
    const controller = new AbortController();
    pending = controller;
    controls();
    projectStatus.textContent = "Kopplar projekt …";
    try {
      let accepted = null;
      try {
        const response = await api("/v1/session/project", {
          method: "POST",
          body: JSON.stringify({ sessionId: id, projectId }),
          signal: controller.signal,
        });
        if (response.ok) accepted = true;
        else if (response.status < 500) accepted = false;
      } catch {
        // The server may have applied the binding before the response was lost.
      }
      if (generationAtStart !== generation) return;
      const binding = await readCurrentProject(id, controller.signal);
      if (generationAtStart !== generation) return;
      showProjectBinding(binding);
      projectStatus.textContent = accepted === true && binding === projectId ? "" : accepted === true
        ? "Kopplingen kunde inte bekräftas. Den aktuella kopplingen har lästs om."
        : accepted === false
        ? "Kopplingen avvisades. Den aktuella kopplingen har lästs om."
        : "Kopplingens utfall var osäkert. Den aktuella kopplingen har lästs om.";
    } catch {
      controller.abort();
      if (generationAtStart === generation) {
        showProjectBinding(undefined);
        projectStatus.textContent = "Kopplingens utfall är okänt. Hämta projekt igen.";
      }
    } finally {
      if (generationAtStart === generation) {
        pending = null;
        controls();
      }
    }
  });
  async function loadArtifactPage(after) {
    if (pending || legacyTextOnly() || !sessionReady || typeof projectBinding !== "string") return;
    const generationAtStart = generation;
    const id = session;
    const project = projectBinding;
    const controller = new AbortController();
    pending = controller;
    if (after === null) clearArtifacts();
    controls();
    artifactStatus.textContent = "Hämtar artefakter …";
    try {
      const current = await readCurrentProject(id, controller.signal);
      if (generationAtStart !== generation) return;
      if (current !== project) throw new Error("project binding changed");
      const query = `limit=50${after === null ? "" : `&after=${encodeURIComponent(after)}`}`;
      const response = await api(`/v1/projects/${project}/artifact-pages?${query}`, { signal: controller.signal });
      if (!response.ok) throw new Error("artifact discovery failed");
      const result = await readJson(response);
      if (generationAtStart !== generation) return;
      if (!Array.isArray(result.artifacts) || result.artifacts.length > 50 || !("next_cursor" in result)) {
        throw new Error("invalid artifact page");
      }
      let previous = after;
      for (const artifact of result.artifacts) {
        if (!artifact || typeof artifact.name !== "string" ||
            !/^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/.test(artifact.name) ||
            typeof artifact.revision !== "string" || !uuid.test(artifact.revision) ||
            artifact.revision !== artifact.revision.toLowerCase() ||
            (previous !== null && artifact.name <= previous)) throw new Error("invalid artifact");
        previous = artifact.name;
      }
      if (result.next_cursor !== null &&
          (result.artifacts.length !== 50 || result.next_cursor !== previous)) {
        throw new Error("invalid artifact cursor");
      }
      for (const artifact of result.artifacts) {
        const option = document.createElement("option");
        option.value = artifact.name;
        option.textContent = `${artifact.name} (${artifact.revision})`;
        artifacts.appendChild(option);
        availableArtifacts.set(artifact.name, artifact.revision);
      }
      artifactCursor = result.next_cursor;
      artifactStatus.textContent = availableArtifacts.size >= 5000 && artifactCursor
        ? "Visningen är begränsad till 5 000 artefakter."
        : availableArtifacts.size ? "" : "Inga artefakter hittades.";
    } catch {
      controller.abort();
      if (generationAtStart === generation) {
        showProjectBinding(undefined);
        artifactStatus.textContent = "Artefakterna eller projektkopplingen kunde inte hämtas.";
      }
    } finally {
      if (generationAtStart === generation) {
        pending = null;
        controls();
      }
    }
  }
  loadArtifacts.addEventListener("click", () => loadArtifactPage(null));
  moreArtifacts.addEventListener("click", () => {
    if (artifactCursor !== null && availableArtifacts.size < 5000) return loadArtifactPage(artifactCursor);
  });
  artifacts.addEventListener("change", () => {
    clearRevisions();
    controls();
  });
  artifactEditName.addEventListener("input", () => {
    artifactEditSelection += 1;
    controls();
  });
  artifactDraftText.addEventListener("input", () => {
    if (artifactDraft && artifactDraft.state !== "suspended" && !pending) {
      artifactDraft.text = artifactDraftText.value;
    } else if (artifactDraft) {
      artifactDraftText.value = artifactDraft.state === "suspended" ? "" : artifactDraft.text;
    }
  });

  function artifactDraftRecord(name, revision, text) {
    return { generation, session, project: projectBinding, name, revision, text,
      state: "ready", comparison: null, uncertain: false };
  }

  function validArtifactText(text) {
    if (typeof text !== "string") return false;
    const bytes = new TextEncoder().encode(text);
    return bytes.length <= MAX_ARTIFACT_BYTES &&
      new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes) === text;
  }

  function parseArtifact(result, project, name) {
    if (!result || (result.version !== 1 && result.version !== 2) ||
        result.project_id !== project || result.name !== name ||
        typeof result.revision !== "string" || !uuid.test(result.revision) ||
        result.revision !== result.revision.toLowerCase() || !validArtifactText(result.text)) {
      throw new Error("invalid artifact");
    }
    return result;
  }

  async function editArtifact(name) {
    if (pending || artifactDraft || legacyTextOnly() || !sessionReady ||
        typeof projectBinding !== "string" || !validArtifactName(name)) return;
    const currentGeneration = generation;
    const selection = artifactEditSelection;
    const selected = artifactSelection;
    const id = session;
    const project = projectBinding;
    const controller = new AbortController();
    pending = controller;
    controls();
    artifactEditStatus.textContent = "Läser aktuellt huvud …";
    const timer = setTimeout(() => controller.abort(), 20000);
    try {
      const binding = await readCurrentProject(id, controller.signal);
      if (currentGeneration !== generation || selection !== artifactEditSelection || selected !== artifactSelection) return;
      if (controller.signal.aborted) throw new Error("aborted");
      if (binding !== project) {
        showProjectBinding(undefined);
        artifactEditStatus.textContent = "Projektkopplingen kunde inte läsas eller har ändrats; öppna projektet igen.";
        return;
      }
      const response = await api(`/v1/projects/${project}/artifacts/${encodeURIComponent(name)}`, { signal: controller.signal });
      if (currentGeneration !== generation || selection !== artifactEditSelection || selected !== artifactSelection) return;
      if (controller.signal.aborted || !response.ok) throw new Error("read");
      const result = parseArtifact(await readJson(response, MAX_ARTIFACT_RECORD_BYTES), project, name);
      if (currentGeneration !== generation || selection !== artifactEditSelection || selected !== artifactSelection) return;
      if (controller.signal.aborted) throw new Error("aborted");
      artifactDraft = artifactDraftRecord(name, result.revision, result.text);
      artifactEditName.value = name;
      artifactDraftText.value = result.text;
      artifactDraft.normalized = artifactDraftText.value !== result.text;
      artifactDraft.text = artifactDraftText.value;
      artifactEditStatus.textContent = `Redigerar ${name}, revision ${result.revision}.` +
        (artifactDraft.normalized ? " Webbläsaren normaliserade radslut i utkastet; kontrollera före sparande." : "");
    } catch {
      controller.abort();
      if (currentGeneration === generation && selection === artifactEditSelection && selected === artifactSelection) {
        artifactEditStatus.textContent = "Aktuellt huvud eller projektkopplingen kunde inte läsas. 404 kan betyda att projektet eller artefakten saknas.";
      }
    } finally {
      clearTimeout(timer);
      if (currentGeneration === generation && pending === controller) {
        pending = null;
        controls();
      }
    }
  }
  artifactEditSelected.addEventListener("click", () => {
    if (availableArtifacts.has(artifacts.value)) return editArtifact(artifacts.value);
  });
  artifactEditOpen.addEventListener("click", () => editArtifact(artifactEditName.value));
  artifactEditNew.addEventListener("click", () => {
    if (pending || artifactDraft || legacyTextOnly() || !sessionReady ||
        typeof projectBinding !== "string" || !validArtifactName(artifactEditName.value)) return;
    artifactDraft = artifactDraftRecord(artifactEditName.value, "new", "");
    artifactDraftText.value = "";
    artifactEditStatus.textContent = `Nytt utkast för ${artifactDraft.name}; sparandet avvisas om namnet redan finns.`;
    controls();
  });
  artifactDiscard.addEventListener("click", () => {
    if (pending || !artifactDraft ||
        !window.confirm("Överge utkastet? En tidigare osäker skrivning kan redan ha genomförts.")) return;
    artifactDraft = null;
    artifactDraftText.value = "";
    artifactComparison.textContent = "";
    artifactEditName.value = "";
    artifactEditStatus.textContent = "Utkastet övergavs. Kontrollera lagringen om ett sparande hade okänt utfall.";
    controls();
  });
  artifactShowDraft.addEventListener("click", () => {
    if (pending || legacyTextOnly() || !artifactDraft || artifactDraft.state !== "suspended" ||
        !window.confirm("Visa det tidigare utkastet för kopiering? Det hör inte till den aktuella sessionen.")) return;
    artifactDraftText.value = artifactDraft.text;
    artifactEditStatus.textContent = `Tidigare utkast för ${artifactDraft.name} i projekt ${artifactDraft.project} visas endast för kopiering; det kan inte sparas i denna kontext.`;
    controls();
  });
  artifactSave.addEventListener("click", async () => {
    const draft = artifactDraft;
    if (pending || !sameArtifactDraftContext(draft) || draft.state !== "ready") return;
    if (location.protocol !== "http:" || location.hostname !== "127.0.0.1") {
      artifactEditStatus.textContent = "Öppna JAIne via http://127.0.0.1 före sparande.";
      return;
    }
    if (!validArtifactText(draft.text)) {
      artifactEditStatus.textContent = "Utkastet måste vara giltig UTF-8 och högst 512 KiB.";
      return;
    }
    if (!window.confirm(`Spara ${draft.name} lokalt i projekt ${draft.project} med revision ${draft.revision}? Ingen modell eller 2c8 används.` +
        (draft.normalized ? "\nRadsluten normaliserades i utkastet." : ""))) return;
    if (!sameArtifactDraftContext(draft)) return;
    const controller = new AbortController();
    const currentGeneration = generation;
    const submitted = draft.text;
    const revision = draft.revision;
    pending = controller;
    controls();
    artifactEditStatus.textContent = "Kontrollerar sessionens projekt …";
    let timer = setTimeout(() => controller.abort(), 20000);
    try {
      const binding = await readCurrentProject(draft.session, controller.signal);
      if (!sameArtifactDraftContext(draft) || artifactDraft !== draft) return;
      if (controller.signal.aborted) throw new Error("aborted");
      if (binding !== draft.project) {
        showProjectBinding(undefined);
        throw new Error("binding");
      }
      clearTimeout(timer);
      timer = setTimeout(() => controller.abort(), 20000);
      draft.state = "reconcile";
      draft.uncertain = true;
      draft.comparison = null;
      artifactComparison.textContent = "";
      artifactEditStatus.textContent = "Sparar lokalt …";
      const response = await api(`/v1/projects/${draft.project}/artifacts/${encodeURIComponent(draft.name)}`, {
        method: "PUT", body: JSON.stringify({ revision, text: submitted }), signal: controller.signal,
      });
      if (!sameArtifactDraftContext(draft) || artifactDraft !== draft) return;
      if (controller.signal.aborted) throw new Error("aborted");
      if (response.status === 409) {
        draft.uncertain = false;
        artifactEditStatus.textContent = "Revisionskonflikt. Utkastet är kvar; läs aktuellt huvud och stäm av manuellt.";
        return;
      }
      if (response.status === 507) {
        draft.uncertain = false;
        draft.state = "ready";
        artifactEditStatus.textContent = "Projektets lokala lagringsutrymme är fullt (HTTP 507); utkastet är inte sparat.";
        return;
      }
      if (!response.ok) throw new Error("write");
      const result = parseArtifact(await readJson(response, MAX_ARTIFACT_RECORD_BYTES), draft.project, draft.name);
      if (!sameArtifactDraftContext(draft) || artifactDraft !== draft) return;
      if (controller.signal.aborted || result.text !== submitted || result.revision === revision) throw new Error("write");
      draft.revision = result.revision;
      draft.state = "ready";
      draft.uncertain = false;
      artifactEditStatus.textContent = `Sparad lokalt som revision ${result.revision}.`;
    } catch {
      controller.abort();
      if (sameArtifactDraftContext(draft) && artifactDraft === draft) {
        artifactEditStatus.textContent = draft.uncertain
          ? "Sparandets utfall är okänt. Utkastet är kvar; läs aktuellt huvud och stäm av manuellt innan ett nytt sparande."
          : "Projektkopplingen kunde inte kontrolleras; ingen skrivning skickades. Utkastet är kvar.";
      }
    } finally {
      clearTimeout(timer);
      if (currentGeneration === generation && pending === controller) {
        pending = null;
        controls();
      }
    }
  });
  artifactReconcile.addEventListener("click", async () => {
    const draft = artifactDraft;
    if (pending || !sameArtifactDraftContext(draft) || draft.state !== "reconcile") return;
    const controller = new AbortController();
    const currentGeneration = generation;
    pending = controller;
    draft.comparison = null;
    artifactComparison.textContent = "";
    artifactEditStatus.textContent = "Läser aktuellt huvud för avstämning …";
    controls();
    const timer = setTimeout(() => controller.abort(), 20000);
    try {
      const binding = await readCurrentProject(draft.session, controller.signal);
      if (!sameArtifactDraftContext(draft) || artifactDraft !== draft) return;
      if (controller.signal.aborted) throw new Error("aborted");
      if (binding !== draft.project) {
        showProjectBinding(undefined);
        throw new Error("binding");
      }
      const response = await api(`/v1/projects/${draft.project}/artifacts/${encodeURIComponent(draft.name)}`, { signal: controller.signal });
      if (!sameArtifactDraftContext(draft) || artifactDraft !== draft) return;
      if (controller.signal.aborted) throw new Error("aborted");
      if (response.status === 404) {
        draft.comparison = { revision: "new" };
        artifactComparison.textContent = "404: projektet eller artefakten saknas. Ett nytt sparande med new skapar aldrig över en befintlig artefakt.";
      } else {
        if (!response.ok) throw new Error("read");
        const result = parseArtifact(await readJson(response, MAX_ARTIFACT_RECORD_BYTES), draft.project, draft.name);
        if (!sameArtifactDraftContext(draft) || artifactDraft !== draft) return;
        if (controller.signal.aborted) throw new Error("aborted");
        draft.comparison = { revision: result.revision };
        artifactComparison.textContent = `Aktuell revision ${result.revision}:\n${result.text}`;
      }
      artifactEditStatus.textContent = "Jämför aktuellt huvud med utkastet. Samma text bevisar inte vilket försök som skrev den.";
    } catch {
      controller.abort();
      if (sameArtifactDraftContext(draft) && artifactDraft === draft) {
        artifactEditStatus.textContent = "Aktuellt huvud eller projektkopplingen kunde inte läsas. Utkastet är kvar och sparandet spärrat.";
      }
    } finally {
      clearTimeout(timer);
      if (currentGeneration === generation && pending === controller) {
        pending = null;
        controls();
      }
    }
  });
  artifactAcceptHead.addEventListener("click", () => {
    const draft = artifactDraft;
    if (pending || !sameArtifactDraftContext(draft) || draft.state !== "reconcile" || !draft.comparison ||
        !window.confirm("Har du jämfört utkastet med aktuellt huvud och själv avgjort hur det ska förenas? Ett tidigare osäkert sparande kan fortfarande ha genomförts.")) return;
    draft.revision = draft.comparison.revision;
    draft.comparison = null;
    draft.state = "ready";
    draft.uncertain = false;
    artifactComparison.textContent = "";
    artifactEditStatus.textContent = "Avstämningen bekräftades. Spara kräver ett separat uttryckligt val.";
    controls();
  });
  revisions.addEventListener("change", () => {
    artifactSelection += 1;
    artifactContent.textContent = "";
    artifactStatus.textContent = "";
    controls();
  });

  async function loadRevisionPage(before) {
    if (pending || legacyTextOnly() || !sessionReady || typeof projectBinding !== "string" ||
        !availableArtifacts.has(artifacts.value) ||
        (before !== null && (historyArtifact !== artifacts.value || before !== revisionCursor ||
          availableRevisions.size >= 5000))) return;
    const generationAtStart = generation;
    const id = session;
    const project = projectBinding;
    const name = artifacts.value;
    if (before === null) {
      clearRevisions();
      historyArtifact = name;
    }
    const selectionAtStart = artifactSelection;
    const controller = new AbortController();
    pending = controller;
    controls();
    artifactStatus.textContent = "Hämtar revisionshistorik …";
    try {
      const current = await readCurrentProject(id, controller.signal);
      if (generationAtStart !== generation || selectionAtStart !== artifactSelection) return;
      if (current !== project) throw new Error("project binding changed");
      const query = `limit=50${before === null ? "" : `&before=${encodeURIComponent(before)}`}`;
      const response = await api(`/v1/projects/${project}/artifacts/${encodeURIComponent(name)}/revisions?${query}`, {
        signal: controller.signal,
      });
      if (!response.ok) throw new Error("revision discovery failed");
      const result = await readJson(response);
      if (generationAtStart !== generation || selectionAtStart !== artifactSelection) return;
      if (!Array.isArray(result.revisions) || result.revisions.length === 0 ||
          result.revisions.length > 50 || !("next_cursor" in result)) throw new Error("invalid revision page");
      const seen = new Set(availableRevisions);
      for (const revision of result.revisions) {
        if (typeof revision !== "string" || !uuid.test(revision) ||
            revision !== revision.toLowerCase() || seen.has(revision) || revision === before) {
          throw new Error("invalid revision");
        }
        seen.add(revision);
      }
      if (result.next_cursor !== null &&
          (result.revisions.length !== 50 || result.next_cursor !== result.revisions[result.revisions.length - 1])) {
        throw new Error("invalid revision cursor");
      }
      for (const revision of result.revisions) {
        const option = document.createElement("option");
        option.value = revision;
        option.textContent = revision;
        revisions.appendChild(option);
        availableRevisions.add(revision);
      }
      revisionCursor = result.next_cursor;
      artifactStatus.textContent = availableRevisions.size >= 5000 && revisionCursor
        ? "Visningen är begränsad till 5 000 revisioner." : "";
    } catch {
      controller.abort();
      if (generationAtStart === generation && selectionAtStart === artifactSelection) {
        showProjectBinding(undefined);
        artifactStatus.textContent = "Revisionshistoriken eller projektkopplingen kunde inte hämtas.";
      }
    } finally {
      if (generationAtStart === generation) {
        pending = null;
        controls();
      }
    }
  }
  loadRevisions.addEventListener("click", () => loadRevisionPage(null));
  moreRevisions.addEventListener("click", () => {
    if (revisionCursor !== null) return loadRevisionPage(revisionCursor);
  });

  async function readArtifactRevision(revision) {
    if (pending || legacyTextOnly() || !sessionReady || typeof projectBinding !== "string" ||
        !availableArtifacts.has(artifacts.value)) return;
    const generationAtStart = generation;
    const selectionAtStart = artifactSelection;
    const id = session;
    const project = projectBinding;
    const name = artifacts.value;
    const controller = new AbortController();
    pending = controller;
    artifactContent.textContent = "";
    controls();
    artifactStatus.textContent = "Hämtar artefakt …";
    try {
      const current = await readCurrentProject(id, controller.signal);
      if (generationAtStart !== generation || selectionAtStart !== artifactSelection) return;
      if (current !== project) throw new Error("project binding changed");
      const response = await api(`/v1/projects/${project}/artifacts/${encodeURIComponent(name)}/revisions/${revision}`, {
        signal: controller.signal,
      });
      if (!response.ok) throw new Error("artifact read failed");
      const result = await readJson(response);
      if (generationAtStart !== generation || selectionAtStart !== artifactSelection) return;
      if ((result.version !== 1 && result.version !== 2) ||
          result.project_id !== project || result.name !== name ||
          result.revision !== revision || typeof result.text !== "string" ||
          new TextEncoder().encode(result.text).length > MAX_ARTIFACT_BYTES) throw new Error("invalid artifact");
      artifactContent.textContent = result.text;
      artifactStatus.textContent = `Visar revision ${revision}.`;
    } catch {
      controller.abort();
      if (generationAtStart === generation && selectionAtStart === artifactSelection) {
        showProjectBinding(undefined);
        artifactStatus.textContent = "Artefakten eller projektkopplingen kunde inte läsas.";
      }
    } finally {
      if (generationAtStart === generation) {
        pending = null;
        controls();
      }
    }
  }
  viewArtifact.addEventListener("click", () => readArtifactRevision(availableArtifacts.get(artifacts.value)));
  viewRevision.addEventListener("click", () => {
    if (historyArtifact === artifacts.value && availableRevisions.has(revisions.value)) {
      return readArtifactRevision(revisions.value);
    }
  });
  async function loadSourcePage(after) {
    if (pending || legacyTextOnly() || !sessionReady || typeof projectBinding !== "string" ||
        (after !== null && (after !== sourceCursor || availableSources.size >= 5000))) return;
    const generationAtStart = generation;
    const id = session;
    const project = projectBinding;
    if (after === null) clearSources();
    const selectionAtStart = sourceSelection;
    const controller = new AbortController();
    pending = controller;
    controls();
    sourceStatus.textContent = "Hämtar källor …";
    try {
      const current = await readCurrentProject(id, controller.signal);
      if (generationAtStart !== generation || selectionAtStart !== sourceSelection) return;
      if (current !== project) throw new Error("project binding changed");
      const query = `limit=100${after === null ? "" : `&after=${encodeURIComponent(after)}`}`;
      const response = await api(`/v1/projects/${project}/sources?${query}`, { signal: controller.signal });
      if (!response.ok) throw new Error("source discovery failed");
      const result = await readJson(response, 16 * 1024);
      if (generationAtStart !== generation || selectionAtStart !== sourceSelection) return;
      if (!result || Object.keys(result).length !== 2 ||
          !Array.isArray(result.sources) || result.sources.length > 100 || !("next_cursor" in result)) {
        throw new Error("invalid source page");
      }
      let previous = after;
      for (const source of result.sources) {
        if (typeof source !== "string" || !uuid.test(source) || source !== source.toLowerCase() ||
            (previous !== null && source <= previous)) throw new Error("invalid source");
        previous = source;
      }
      if (result.next_cursor !== null &&
          (result.sources.length !== 100 || result.next_cursor !== previous)) throw new Error("invalid source cursor");
      if (after === null) {
        const placeholder = document.createElement("option");
        placeholder.value = "";
        placeholder.textContent = "Välj en källa";
        sources.appendChild(placeholder);
      }
      for (const source of result.sources) {
        const option = document.createElement("option");
        option.value = source;
        option.textContent = source;
        sources.appendChild(option);
        availableSources.add(source);
      }
      sourceCursor = result.next_cursor;
      sourceStatus.textContent = availableSources.size >= 5000 && sourceCursor
        ? "Visningen är begränsad till 5 000 källor."
        : availableSources.size ? "" : "Inga källor hittades.";
    } catch {
      controller.abort();
      if (generationAtStart === generation && selectionAtStart === sourceSelection) {
        showProjectBinding(undefined);
        sourceStatus.textContent = "Källorna eller projektkopplingen kunde inte hämtas.";
      }
    } finally {
      if (generationAtStart === generation) {
        pending = null;
        controls();
      }
    }
  }
  loadSources.addEventListener("click", () => loadSourcePage(null));
  moreSources.addEventListener("click", () => {
    if (sourceCursor !== null) return loadSourcePage(sourceCursor);
  });
  sources.addEventListener("change", () => {
    sourceSelection += 1;
    includeSource.checked = false;
    sourceContent.textContent = "";
    sourceStatus.textContent = "";
    controls();
  });
  sourceId.addEventListener("input", () => {
    sourceSelection += 1;
    sourceContent.textContent = "";
    sourceStatus.textContent = "";
    controls();
  });
  async function readSource(source) {
    if (pending || legacyTextOnly() || !sessionReady || typeof projectBinding !== "string" ||
        typeof source !== "string" || !uuid.test(source) || source !== source.toLowerCase()) return;
    const generationAtStart = generation;
    const selectionAtStart = sourceSelection;
    const id = session;
    const project = projectBinding;
    const controller = new AbortController();
    pending = controller;
    sourceContent.textContent = "";
    controls();
    sourceStatus.textContent = "Hämtar källa …";
    try {
      const current = await readCurrentProject(id, controller.signal);
      if (generationAtStart !== generation || selectionAtStart !== sourceSelection) return;
      if (current !== project) throw new Error("project binding changed");
      const response = await api(`/v1/projects/${project}/sources/${source}`, { signal: controller.signal });
      if (!response.ok) throw new Error("source read failed");
      const result = await readJson(response, MAX_SOURCE_RECORD_BYTES);
      if (generationAtStart !== generation || selectionAtStart !== sourceSelection) return;
      if (!result || Object.keys(result).length !== 5 || result.version !== 1 ||
          result.project_id !== project || result.source_id !== source ||
          typeof result.sha256 !== "string" || !/^[0-9a-f]{64}$/.test(result.sha256) ||
          typeof result.text !== "string") throw new Error("invalid source");
      const bytes = new TextEncoder().encode(result.text);
      if (bytes.length > MAX_SOURCE_BYTES ||
          new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes) !== result.text) {
        throw new Error("invalid source text");
      }
      const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
      if (generationAtStart !== generation || selectionAtStart !== sourceSelection) return;
      if (Array.from(digest, byte => byte.toString(16).padStart(2, "0")).join("") !== result.sha256) {
        throw new Error("invalid source digest");
      }
      sourceContent.textContent = result.text;
      sourceStatus.textContent = `Visar källa ${source}.`;
    } catch {
      controller.abort();
      if (generationAtStart === generation && selectionAtStart === sourceSelection) {
        showProjectBinding(undefined);
        sourceStatus.textContent = `Källan eller projektkopplingen kunde inte läsas. Käll-ID: ${source}.`;
      }
    } finally {
      if (generationAtStart === generation) {
        pending = null;
        controls();
      }
    }
  }
  viewSource.addEventListener("click", () => {
    if (availableSources.has(sources.value)) return readSource(sources.value);
  });
  viewSourceId.addEventListener("click", () => readSource(sourceId.value));
  async function loadSessionPage(after) {
    if (pending || !token.value || !uuid.test(repository.value)) return;
    const generationAtStart = generation;
    const repo = repository.value.toLowerCase();
    const controller = new AbortController();
    pending = controller;
    if (after === null) {
      availableSessions = new Set();
      sessionCursor = null;
      sessions.replaceChildren();
      clearHistory();
    }
    controls();
    historyStatus.textContent = "Hämtar sessioner …";
    try {
      const query = `repositoryId=${encodeURIComponent(repo)}` +
        (after === null ? "" : `&after=${encodeURIComponent(after)}`);
      const response = await api(`/v1/session/repository-sessions?${query}`, { signal: controller.signal });
      if (!response.ok) throw new Error("session discovery failed");
      const result = await readJson(response);
      if (generationAtStart !== generation) return;
      if (result.repositoryId !== repo || !Array.isArray(result.sessionIds) ||
          result.sessionIds.length > 100 || !("nextCursor" in result)) {
        throw new Error("invalid session page");
      }
      let previous = after;
      for (const id of result.sessionIds) {
        if (typeof id !== "string" || !uuid.test(id) || id !== id.toLowerCase() ||
            (previous !== null && id <= previous)) throw new Error("invalid session id");
        previous = id;
      }
      if (result.nextCursor !== null &&
          (result.sessionIds.length !== 100 || result.nextCursor !== previous)) {
        throw new Error("invalid session cursor");
      }
      for (const id of result.sessionIds) {
        const option = document.createElement("option");
        option.value = id;
        option.textContent = id;
        sessions.appendChild(option);
        availableSessions.add(id);
      }
      sessionCursor = result.nextCursor;
      historyStatus.textContent = availableSessions.size >= 5000 && sessionCursor
        ? "Visningen är begränsad till 5 000 sessioner."
        : availableSessions.size ? "" : "Inga sessioner hittades.";
    } catch {
      controller.abort();
      if (generationAtStart === generation) {
        sessionCursor = null;
        historyStatus.textContent = "Sessionslistan kunde inte hämtas.";
      }
    } finally {
      if (generationAtStart === generation) {
        pending = null;
        controls();
      }
    }
  }
  loadSessions.addEventListener("click", () => loadSessionPage(null));
  function changeHistorySelection() {
    const oldController = historyController;
    clearHistory();
    if (oldController && pending === oldController) pending = null;
    historyStatus.textContent = "";
    controls();
  }
  historyId.addEventListener("input", changeHistorySelection);
  sessions.addEventListener("change", changeHistorySelection);
  moreSessions.addEventListener("click", () => {
    if (sessionCursor !== null && availableSessions.size < 5000) return loadSessionPage(sessionCursor);
  });
  function selectedHistoryId() {
    return historyId.value.trim() || sessions.value;
  }
  function sameHistoryContext(read) {
    return read.selection === historySelection && read.generation === generation &&
      read.token === token.value && read.repository === repository.value &&
      read.activeSession === session && read.id === selectedHistoryId();
  }
  function historyTurnsValid(turns) {
    return Array.isArray(turns) && turns.length <= 16 &&
      turns.every(turn => turn && ["user", "assistant"].includes(turn.role) &&
        typeof turn.content === "string" &&
        turn.content.replace(/\n…\[truncated\]$/, "").length <= 6000);
  }
  async function loadHistoryPage(read, after) {
    if (pending) return;
    if (!sameHistoryContext(read)) {
      clearHistory();
      historyStatus.textContent = "";
      controls();
      return;
    }
    const controller = new AbortController();
    pending = controller;
    historyController = controller;
    controls();
    historyStatus.textContent = "Hämtar historik …";
    const current = () => sameHistoryContext(read) && pending === controller &&
      historyController === controller;
    try {
      const query = `sessionId=${encodeURIComponent(read.id)}&repositoryId=${encodeURIComponent(read.repo)}`;
      const pageQuery = query + (after === null ? "" : `&after=${encodeURIComponent(after)}`);
      let response = await api(`/v1/session/repository-history-pages?${pageQuery}`, { signal: controller.signal });
      if (!current()) return;
      let legacy = false;
      if (after === null && response.status === 404) {
        response = await api(`/v1/session/repository-history?${query}`, { signal: controller.signal });
        if (!current()) return;
        legacy = true;
      }
      if (!response.ok) {
        if (!legacy && after !== null && (response.status === 400 || response.status === 404)) {
          throw new Error("expired");
        }
        if (legacy && response.status === 404) throw new Error("missing");
        throw new Error("unavailable");
      }
      const result = await readJson(response);
      if (!current()) return;
      if (!result || result.sessionId !== read.id || result.repositoryId !== read.repo ||
          !historyTurnsValid(result.turns) || (after !== null && result.turns.length === 0)) {
        throw new Error("invalid");
      }
      const end = read.count + result.turns.length;
      if (end > 256) throw new Error("invalid");
      let next = null;
      if (!legacy) {
        if (!("nextCursor" in result)) throw new Error("invalid");
        next = result.nextCursor;
        if (next !== null) {
          if (typeof next !== "string") throw new Error("invalid");
          const match = /^([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}):([1-9][0-9]*)$/.exec(next);
          if (!match || result.turns.length !== 16 || match[2] !== String(end) ||
              (after !== null && match[1] !== after.split(":")[0])) throw new Error("invalid");
        }
      }
      for (const turn of result.turns) {
        const item = document.createElement("p");
        item.textContent = `${turn.role === "user" ? "Du" : "JAIne"}: ${turn.content}`;
        history.appendChild(item);
      }
      read.count = end;
      read.cursor = next;
      historyRead = read;
      historyStatus.textContent = legacy
        ? "Äldre historik-API: högst de senaste 16 meddelandena visas."
        : end >= 256 && next !== null ? "Visningen är begränsad till 256 meddelanden. Sidorna är inte en gemensam ögonblicksbild."
        : end === 0 ? "Historiken är tom."
        : "Sidorna är inte en gemensam ögonblicksbild; starta om läsningen för en ny genomgång.";
    } catch (error) {
      controller.abort();
      if (current()) {
        clearHistory();
        historyStatus.textContent = error.message === "expired"
          ? "Sessionen kan ha förfallit eller markören blivit ogiltig. Börja om historikläsningen."
          : error.message === "missing"
          ? "Sessionen saknas, har förfallit, tillhör ett annat repo eller agenten saknar repoverifierad historik."
          : error.message === "invalid"
          ? "Historiken kunde inte hämtas: ogiltig historiksida eller markör. Börja om."
          : "Historiken kunde inte hämtas. Börja om historikläsningen.";
      }
    } finally {
      if (pending === controller && historyController === controller && !sameHistoryContext(read)) {
        clearHistory();
        historyStatus.textContent = "";
      }
      if (historyController === controller) historyController = null;
      if (pending === controller) {
        pending = null;
        controls();
      }
    }
  }
  viewHistory.addEventListener("click", () => {
    if (pending || !token.value || !uuid.test(repository.value)) return;
    const repo = repository.value.toLowerCase();
    const manual = historyId.value.trim();
    const selected = manual || sessions.value;
    if (!selected || selected.length > 256 || /[\u0000-\u001f\u007f]/.test(selected) ||
        (!manual && !availableSessions.has(selected))) {
      historyStatus.textContent = "Ange eller välj ett giltigt sessions-ID.";
      return;
    }
    clearHistory();
    const read = { id: selected, repo, repository: repository.value, token: token.value,
      activeSession: session, generation, selection: historySelection, count: 0, cursor: null };
    return loadHistoryPage(read, null);
  });
  moreHistory.addEventListener("click", () => {
    if (historyRead && historyRead.cursor !== null && historyRead.count < 256) {
      return loadHistoryPage(historyRead, historyRead.cursor);
    }
  });
  form.addEventListener("submit", async event => {
    event.preventDefault();
    if (pending) return;
    if (location.protocol !== "http:" || location.hostname !== "127.0.0.1") {
      status.textContent = "Öppna JAIne via http://127.0.0.1 och försök igen.";
      return;
    }
    if (!token.value || !uuid.test(repository.value) || !message.value.trim()) {
      status.textContent = "Ange agenttoken, giltigt repository-UUID och ett meddelande.";
      return;
    }
    if (copilotPatSession && sessionPat === null) {
      status.textContent = "PAT har rensats. Avsluta sessionen och starta en ny.";
      return;
    }
    const text = message.value;
    const useSource = includeSource.checked && !legacyTextOnly();
    const sourceProject = projectBinding;
    const selectedSource = sources.value;
    if (useSource && (typeof sourceProject !== "string" || !availableSources.has(selectedSource))) {
      includeSource.checked = false;
      status.textContent = "Välj en listad källa i det kopplade projektet innan du skickar.";
      controls();
      return;
    }
    const sourceSelectionAtStart = sourceSelection;
    if (copilotPatSession && text.includes(sessionPat)) {
      status.textContent = "Meddelandet innehåller en autentiseringsuppgift och skickades inte.";
      return;
    }
    if (!session) {
      clearHistory();
      historyStatus.textContent = "";
      session = crypto.randomUUID();
      if (creation) {
        generation += 1;
        creationStatus.textContent = "Ett tidigare projektskapande har okänt utfall. Sessionen har ändrats; överge uttryckligen innan ett nytt försök. Det kan skapa en dubblett.";
      }
    }
    const current = generation;
    const currentSession = session;
    const controller = new AbortController();
    pending = controller;
    includeSource.checked = false;
    controls();
    message.value = "";
    addTurn("Du", text);
    status.textContent = "Väntar på agenten …";
    // Kept for the whole turn: leaving the page clears the field before the denial is sent.
    const authorization = { "Authorization": `Bearer ${token.value}` };
    const approved = [];
    let completed = false;
    let automatic = Boolean(approvalGrant);
    // A rejected request never started.
    let rejected = false;
    let failure = null;
    const grant = { session: currentSession, authorization };
    // Follows what the agent reports, as long as the session is still shown.
    const follow = body => {
      if (current === generation && typeof body?.sessionApproval === "boolean") {
        showSessionApproval(body.sessionApproval ? grant : null);
      }
    };
    // The legacy text chat cannot be stopped.
    const chat = legacyTextOnly() ? null : { session: currentSession, authorization };
    activeChat = chat;
    controls();
    const endProgress = chat ? watchProgress(chat, current) : () => {};
    try {
      let response = await api("/v1/chat", {
        method: "POST",
        headers: copilotPatSession ? { "X-JAIne-Copilot-PAT": sessionPat } : {},
        body: JSON.stringify({ sessionId: currentSession, message: text, context: { repositoryId: repository.value },
          ...(useSource ? { projectSource: { projectId: sourceProject, sourceId: selectedSource } } : {}),
          ...(copilotProvider ? { expectedProvider: copilotProvider } : {}),
          ...(legacyTextOnly() ? {} : { interactiveApproval: true }) }),
        signal: controller.signal,
      });
      let answered = null;
      // A change to 2c8 pauses the turn until the user has answered.
      while (response.ok) {
        answered = await readJson(response);
        follow(answered);
        if (answered.approval === undefined) break;
        const { approval } = answered;
        if (answered.sessionId !== currentSession || !validApproval(approval)) throw new Error("invalid approval");
        let answer = false;
        if (current === generation && !chat?.stopRequested) {
          status.textContent = "Väntar på din bekräftelse.";
          answer = await askApproval(approval);
        }
        const stale = current !== generation;
        if (!stale) status.textContent = "Väntar på agenten …";
        const approve = answer !== false && !stale;
        const forSession = answer === "session" && !stale;
        if (approve) approved.push(approval.tool);
        if (forSession) {
          // Shown at once, so it can be revoked while the turn runs.
          automatic = true;
          showSessionApproval(grant);
        }
        // A denial is delivered even after leaving the session, so the turn can finish.
        response = await api(`/v1/approvals/${encodeURIComponent(approval.id)}`, {
          method: "POST",
          headers: authorization,
          body: JSON.stringify({ sessionId: currentSession, approve,
            ...(forSession ? { forSession: true } : {}) }),
          // A denial must still arrive when the page is closing.
          keepalive: !approve,
          ...(stale ? {} : { signal: controller.signal }),
        });
        if (response.status === 404 && current === generation) {
          status.textContent = "Bekräftelsen har gått ut eller är redan besvarad. Kontrollera i 2c8 vad som har ändrats.";
          return;
        }
      }
      rejected = [400, 401, 409].includes(response.status);
      // A failed turn still reports what was approved during it.
      if (response.status === 503) {
        failure = await readJson(response, 16 * 1024).catch(() => null);
        follow(failure);
      }
      if (current !== generation || (useSource && (sourceSelectionAtStart !== sourceSelection ||
          sourceProject !== projectBinding || selectedSource !== sources.value))) return;
      if (response.status === 401) {
        status.textContent = "Agenten avvisade token.";
        return;
      }
      if (useSource && response.status === 400) {
        status.textContent = "Meddelandet med källa avvisades. Kontrollera källvalet och providern; välj källan på nytt för ett nytt försök.";
        return;
      }
      if (response.status === 400 || response.status === 409) {
        status.textContent = "Agenten avvisade begäran eller sessionskontexten. Kontrollera inmatningen eller starta en ny session.";
        return;
      }
      if (response.status === 404 && useSource) {
        status.textContent = "Den valda källan kunde inte hittas. Inget svar skapades.";
        return;
      }
      if (response.status === 503 && useSource) {
        status.textContent = "Meddelandet med källa misslyckades. Utfallet kan vara okänt; välj källan på nytt för ett nytt försök.";
        return;
      }
      if (response.status === 503 && copilotProvider === "copilot-2c8-grounded") {
        const messages = {
          session_storage: "Sessionslagringen misslyckades. Kontrollera lagring och åtkomst; kontrollera historiken innan du försöker igen.",
          modelm8: "modelM8 kunde inte leverera giltigt underlag. Kontrollera modelM8 och dess anslutning.",
          planner_unavailable: "Copilot-runtime är inte tillgänglig. Kontrollera CLI-installationen och konfigurationen.",
          planner_failed: "Copilot-planeringen misslyckades. Kontrollera runtime, autentisering och modellåtkomst; orsaken är inte verifierad.",
          planner_timeout: "Copilot-planeringen tog för lång tid. Kontrollera runtime och modellåtkomst.",
          planner_quota: "Copilot-kontots månadskvot är slut. Vänta på ny kvot, eller byt konto eller provider.",
          planner_invalid: "Copilot returnerade ingen giltig plan. Formulera om frågan och försök igen.",
          safety_blocked: "En säkerhetskontroll stoppade begäran. Ta bort eventuella nycklar och förkorta frågan.",
          runtime_cleanup: "Copilot-runtime kunde inte städas säkert. Avbryt användningen och kontrollera runtime-miljön.",
          internal: "Copilot 2c8 avbröts oväntat. Utfallet är okänt; kontrollera sessionshistoriken.",
        };
        const body = failure;
        if (!body) throw new Error("unreadable failure");
        if (current !== generation) return;
        status.textContent = (Object.hasOwn(messages, body.errorCode)
          ? messages[body.errorCode]
          : "Copilot 2c8 misslyckades. Utfallet kan vara okänt; kontrollera sessionshistoriken.") +
          " Ändringar kan redan ha utförts; kontrollera 2c8 före ett nytt försök.";
        return;
      }
      if (!response.ok) throw new Error("request failed");
      const result = answered;
      if (result.sessionId !== currentSession || typeof result.reply !== "string" || result.error) {
        throw new Error("invalid response");
      }
      if (current !== generation || (useSource && (sourceSelectionAtStart !== sourceSelection ||
          sourceProject !== projectBinding || selectedSource !== sources.value))) return;
      addTurn("JAIne", result.reply);
      if (result.toolsUsed !== undefined) {
        const names = result.toolsUsed;
        if (!Array.isArray(names) || names.length > 100 || names.some(name =>
          typeof name !== "string" || !/^[a-zA-Z0-9_.-]{1,128}$/.test(name) ||
          (token.value && name.includes(token.value)) || (sessionPat && name.includes(sessionPat)))) {
          addTurn("Agenten", "Verktygsinformationen kunde inte visas.");
        } else if (names.length) {
          addTurn("Agenten rapporterar verktyg", names.join(", "));
        }
      }
      if (result.approvals !== undefined) addTurn("Bekräftelser", decisionSummary(result.approvals));
      completed = true;
      sessionReady = true;
      status.textContent = "";
    } catch {
      controller.abort();
      if (current === generation) {
        status.textContent = "Svar kunde inte läsas. Utfallet kan vara okänt; en redan skickad begäran kan ha slutförts.";
      }
    } finally {
      endProgress();
      // The session was left while an approval for it was still being delivered.
      if (current !== generation && automatic) endApproval(grant).catch(() => {});
      const reported = Array.isArray(failure?.approvals) ? failure.approvals
        .filter(item => item?.decision === "approved" && /^[a-zA-Z0-9_.-]{1,128}$/.test(item.tool))
        .map(item => item.tool) : [];
      const ran = [...new Set([...approved, ...reported])];
      // Without a report from the agent, automatic approvals may have run unseen.
      // A turn with a selected source runs no tools.
      const unseen = automatic && !rejected && !useSource &&
        typeof failure?.sessionApproval !== "boolean";
      if (current === generation && !completed && (ran.length || unseen)) {
        addTurn("Kontrollera i 2c8", [
          ran.length ? `Svaret misslyckades, men godkända anrop kan redan ha utförts: ${ran.join(", ")}.` : "",
          unseen ? "Ändringar som godkänts för sessionen kan också ha utförts." : "",
        ].filter(Boolean).join(" "));
      }
      if (current === generation && !completed && automatic) {
        refreshApproval(grant, current).catch(() => {});
      }
      if (current === generation) {
        pending = null;
        activeChat = null;
        controls();
      }
    }
  });
  revokeApproval.addEventListener("click", async () => {
    const grant = approvalGrant;
    if (!grant) return;
    revokeApproval.disabled = true;
    let revoked = false;
    try {
      revoked = (await endApproval(grant)).ok;
    } catch {}
    if (approvalGrant?.session !== grant.session) return;
    if (revoked) {
      showSessionApproval(null);
    } else {
      status.textContent = "Godkännandet för sessionen kunde inte stängas av.";
      revokeApproval.disabled = false;
    }
  });
  stopChat.addEventListener("click", async () => {
    const chat = activeChat;
    if (!chat) return;
    chat.stopRequested = true;
    stopChat.disabled = true;
    status.textContent = "Avbryter …";
    let stopped = false;
    try {
      stopped = (await stopTurn(chat)).ok;
    } catch {}
    if (activeChat !== chat) return;
    if (!stopped) {
      chat.stopRequested = false;
      status.textContent = "Svaret kunde inte avbrytas.";
      stopChat.disabled = false;
      return;
    }
    // The stopped turn no longer waits for the question shown.
    if (openDecision) openDecision(false);
  });
  if (location.hash) {
    const fragment = location.hash.slice(1);
    window.history.replaceState(null, "", location.pathname);
    let handoff;
    try {
      handoff = JSON.parse(decodeURIComponent(fragment));
      if (!handoff || typeof handoff.token !== "string" || !handoff.token ||
          handoff.token.length > 4096 || !uuid.test(handoff.sessionId) ||
          !uuid.test(handoff.repositoryId) || typeof handoff.provider !== "string" ||
          !/^[a-zA-Z0-9_.-]{1,128}$/.test(handoff.provider)) throw new Error("invalid handoff");
    } catch {
      status.textContent = "Sessionen kunde inte öppnas: ogiltig överföring.";
      return;
    }
    token.value = handoff.token;
    repository.value = handoff.repositoryId;
    const grant = { session: handoff.sessionId,
      authorization: { "Authorization": `Bearer ${handoff.token}` } };
    handedOver = grant;
    const current = generation;
    const controller = new AbortController();
    pending = controller;
    controls();
    status.textContent = "Kontrollerar sessionen …";
    const timer = setTimeout(() => controller.abort(), 20000);
    (async () => {
      try {
        const query = `sessionId=${encodeURIComponent(handoff.sessionId)}&repositoryId=${encodeURIComponent(handoff.repositoryId)}`;
        const [historyResponse, modelResponse] = await Promise.all([
          api(`/v1/session/repository-history?${query}`, { signal: controller.signal }),
          api(`/v1/session/model?sessionId=${encodeURIComponent(handoff.sessionId)}`, { signal: controller.signal }),
        ]);
        if (!historyResponse.ok || !modelResponse.ok) throw new Error("unavailable");
        const [historyResult, modelResult] = await Promise.all([readJson(historyResponse), readJson(modelResponse)]);
        if (current !== generation || pending !== controller) return;
        if (controller.signal.aborted) throw new Error("aborted");
        if (historyResult.sessionId !== handoff.sessionId || historyResult.repositoryId !== handoff.repositoryId ||
            modelResult.sessionId !== handoff.sessionId || modelResult.provider !== handoff.provider ||
            typeof modelResult.model !== "string" || !modelResult.model) throw new Error("invalid");
        session = handoff.sessionId;
        sessionReady = true;
        historyId.value = handoff.sessionId;
        copilotProvider = handoff.provider;
        copilot = ["copilot-chat-only", "copilot-2c8-grounded"].includes(handoff.provider);
        currentModel.textContent = `Aktuell modell: ${modelResult.model}`;
        status.textContent = "Sessionen är öppen. Tidigare meddelanden kan visas under sessionshistorik.";
        // The session may already approve changes in advance; say so if it does.
        try {
          const approvalResponse = await api(
            `/v1/session/approval?sessionId=${encodeURIComponent(grant.session)}`,
            { signal: controller.signal });
          if (!approvalResponse.ok) throw new Error("unavailable");
          const approval = await readJson(approvalResponse, 16 * 1024);
          if (current === generation) {
            handedOver = null;
            if (approval.active === true) showSessionApproval(grant);
          }
        } catch {
          // Unknown state: make the session ask again.
          endApproval(grant).catch(() => {});
          if (current === generation) handedOver = null;
        }
      } catch {
        controller.abort();
        if (current === generation) {
          endApproval(grant).catch(() => {});
          handedOver = null;
          token.value = "";
          repository.value = "";
          status.textContent = "Sessionen kunde inte verifieras. Starta en ny session.";
        }
      } finally {
        clearTimeout(timer);
        if (current === generation && pending === controller) {
          pending = null;
          controls();
        }
      }
    })();
  }
})();
