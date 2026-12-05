"use strict";

const $ = id => document.getElementById(id);
const token = decodeURIComponent(location.hash.slice(1));
history.replaceState(null, "", location.pathname);
let loggedIn = false;
let session = null;
let repository = null;
let models = [];
let providers = [];
let providerGeneration = 0;
let sessionProvider = null;
let sessionWorkflowScope = null;
let sessionGeneration = 0;
let chatPending = false;
let openDecision = null;
let activeTurn = null;
// The reasoning levels the chat's model lists. No other level is sent.
let reasoningLevels = [];
// The level chosen for each model, so a new chat does not change it by itself.
const chosenReasoning = new Map();
// The model of the current chat.
let sessionModel = null;
// The repository text of the chat that is going on.
let summaryPrefix = "";
// Whether changes in this chat are approved in advance.
let sessionApproval = false;
let chatListGeneration = 0;
// Only one saved chat is opened at a time, or the later one would take over its file.
let openingChat = false;
// The saved chat of the active session, if it has one.
let activeChat = null;

async function request(path, options = {}) {
  const headers = { Authorization: `Bearer ${token}`, ...options.headers };
  if (options.body && !headers["Content-Type"]) headers["Content-Type"] = "application/json";
  const response = await fetch(path, { ...options, headers, cache: "no-store" });
  const data = await response.json();
  if (!response.ok) {
    // A failed chat turn still reports what was approved during it.
    throw Object.assign(new Error(data.error || data.status || `HTTP ${response.status}`),
      { data, status: response.status });
  }
  return data;
}

const workflowStages = [
  { id: "baseline", label: "Plan", title: "Lägg grunden för projektet",
    owner: "Du väljer och bekräftar underlaget", writes: "Inget skrivs till 2c8",
    purpose: "Varje körning utgår från en låst plan och låsta källor. Äldre underlag ändras aldrig.",
    instructions: ["Välj mappen med era dokument. Blandade filtyper går bra.", "JAIne läser dokumenten, föreslår plan, omfattning och pilotområde och sparar allt så att det inte kan ändras.",
      "Körningen startar i G0 med förslaget ifyllt. Du bekräftar det."] },
  { id: "g0", phase: "g0", label: "G0", title: "Förbered uppdraget",
    owner: "Du – konsult", writes: "Inga ändringar i modeller",
    purpose: "Kontrollera att planen är komplett, att avgränsningen är tydlig och att verksamheten har bekräftat förutsättningarna.",
    instructions: ["Läs planen och underlagen i utgångspunkten.", "Bekräfta mål, omfattning, språk och kända förutsättningar.",
      "Spara STATE.md. Godkänn G0 först när du själv har gått igenom innehållet."] },
  { id: "g1", phase: "g1", label: "G1", title: "Planera innan något byggs",
    owner: "Du – verksamhetsspecialist", writes: "Inga ändringar i modeller",
    purpose: "Ta fram och granska processdesign, katalog, källkarta, dokumentrötter och öppna frågor innan överlämningen.",
    instructions: ["Låt JAIne analysera alla processer, eller be arbetschatten analysera ett underlag i taget.", "Samla processkort, katalog och källkarta i designunderlaget.",
      "Granska helheten och godkänn G1. Om du avslår ska designen rättas, inte godkännas."] },
  { id: "handoff", phase: "handoff", label: "Överlämning", title: "Stäm av leverablerna mellan processerna",
    owner: "Du och JAIne", writes: "Inga ändringar i modeller",
    purpose: "Bli överens om vad varje process lämnar över till nästa (leverabler) innan målrepositoryt byggs.",
    instructions: ["Gå igenom vad varje process lämnar över till nästa, och reda ut det som är oklart.", "Bekräfta leverablerna innan målrepositoryt och skrivbehörigheten låses."] },
  { id: "g2", phase: "g2", label: "G2", title: "Förbered målrepositoryt",
    owner: "Du – konsult", writes: "Bara testskrivningar som du har godkänt",
    purpose: "Kontrollera repository, språk och dokumentrot, att repositoryt är tomt och att skrivbehörigheten är låst.",
    instructions: ["Förbered repositoryt, och skapa de typer som saknas i Modeling Tool.", "Gör testet av dokumentlänken och kontrollera resultatet i 2c8.",
      "Ta bort testobjekten. Godkänn G2 först när skrivbehörigheten är bekräftad."] },
  { id: "pilot", phase: "pilot", label: "Pilot", title: "Prova med en pilot",
    owner: "JAIne bygger, du granskar, verksamhetsspecialisten beslutar",
    writes: "Du godkänner varje ändring i en modell",
    purpose: "Prova designen på en avgränsad process innan resten av IMS:et byggs.",
    instructions: ["Bygg pilotens detaljmodeller och översikt.", "Kontrollera länkar, översättningar, nedbrytningar och överlämningar.",
      "Skicka till verksamheten för granskning. Vid avslag pausas arbetet tills du väljer att fortsätta med rättningen."] },
  { id: "expansion", phase: "expansion", label: "Expansion", title: "Bygg resten av områdena",
    owner: "JAIne bygger, du följer upp", writes: "Du godkänner varje ändring i en modell",
    purpose: "Bygg ut den godkända piloten område för område, så att allt går att följa.",
    instructions: ["Arbeta igenom varje planerat område.", "Registrera varje område som genomfört eller som utanför omfattning.",
      "Gå vidare till L0 när alla områden är avstämda."] },
  { id: "l0", phase: "l0", label: "L0", title: "Skapa helhet och navigering",
    owner: "JAIne bygger, du kontrollerar", writes: "Du godkänner varje ändring i en modell",
    purpose: "Knyt ihop detaljmodellerna till en översikt av ledningssystemet som går att navigera i, med samma verksamhetsobjekt överallt.",
    instructions: ["Bygg eller komplettera L0.", "Granska L0 med threeBand och kontrollera navigationsträdet.",
      "Fyll i vad du observerade och ta ditt beslut."] },
  { id: "consolidation", phase: "consolidation", label: "Konsolidering", title: "Städa upp före slutkontrollen",
    owner: "JAIne rättar, du granskar", writes: "Bara rättningar av symboler, översättningar, dokument och beskrivningar",
    purpose: "Rätta dubbletter, alias, översättningar och dokumentlänkar, och kontrollera alla leverabler mellan processerna innan slutkontrollerna, som inte skriver något.",
    instructions: ["Kör verify_handoffs mot hela kontraktet och rätta avvikelserna.", "Rätta dubbletter och symboler utan förälder, översätt verksamhetsobjekt och roller och kontrollera dokumentlänkar.",
      "Fyll i de faktiska resultaten och ta ditt beslut."] },
  { id: "q4_q5", phase: "q4_q5", label: "Q4/Q5", title: "Kontrollera helheten mot källorna",
    owner: "JAIne kontrollerar, du bedömer avvikelser", writes: "Kontroller utan reparationer",
    purpose: "Kontrollera täckning, navigation, överlämningar och dokumentlänkar, och att källkartan omfattar alla källor.",
    instructions: ["Kör Q4-kontrollerna utan att reparera modellen.", "Gör färdigt källkartan för Q5 mot de låsta källorna.",
      "Granska avvikelserna. Rättningar görs i ett separat steg som du godkänner."] },
  { id: "acceptance", phase: "acceptance", label: "Leverans", title: "Lämna över ett godkänt IMS",
    owner: "Du – konsult och verksamhetsspecialist", writes: "Det går inte att skriva till modeller efter leveransen",
    purpose: "Samla underlag, de uppgifter som människor har kvar och verksamhetens slutliga beslut.",
    instructions: ["Kontrollera att leveransunderlaget är komplett.", "Låt verksamhetsspecialisten godkänna, eller be om rättning.",
      "Den gamla körningen finns kvar. Rättningar görs i en ny körning som går att följa."] },
];

const workflowPhaseOrder = workflowStages.filter(stage => stage.phase).map(stage => stage.phase);
const expansionChecks = [
  ["verify_handoffs", "Kontrollera överlämningar"],
  ["verify_document_links", "Kontrollera dokumentlänkar"],
  ["list_untranslated_symbols", "Kontrollera symboler som saknar översättning"],
];
const pilotChecks = [
  ["verify_handoffs", "Kontrollera överlämningar"],
  ["verify_document_links", "Kontrollera dokumentlänkar"],
  ["list_untranslated_symbols", "Kontrollera symboler som saknar översättning"],
];
const l0Checks = [
  ["review_process_model", "Granska L0 (threeBand)"],
  ["get_navigation_tree", "Kontrollera navigationsträdet"],
];
const consolidationChecks = [
  ["verify_handoffs", "Överlämningar mot hela kontraktet"],
  ["list_orphan_symbols", "Symboler utan förälder, och dubbletter"],
  ["list_untranslated_symbols", "Symboler som saknar översättning, även verksamhetsobjekt och roller"],
  ["describe_role", "Stickprov på en roll"],
  ["verify_document_links", "Dokumentlänkar, hela repositoryt"],
];
const q4Checks = [
  ["get_navigation_tree", "Navigationsträd"],
  ["verify_process_coverage", "Processomfattning"],
  ["verify_handoffs", "Överlämningar"],
  ["verify_document_links", "Dokumentlänkar"],
  ["list_orphan_symbols", "Symboler utan förälder"],
  ["list_untranslated_symbols", "Symboler som saknar översättning"],
];
let projects = [];
let projectRunSummaries = new Map();
let activeProject = null;
let projectRuns = [];
let activeRun = null;
let sourceEntries = [];
let availableRepositories = [];
let repositoriesLoaded = false;
let handoffRepositoryId = "";
let g2RepositoryLoadGeneration = 0;
let sourceIndexArtifact = null;
let focusedStage = null;
let selectedProjectSource = "";
let activeView = "library";
let workflowChatRepositoryLocked = false;
let workspaceReady = false;
let workspaceError = "";
let evidenceLoadGeneration = 0;
let pilotDesignLoadGeneration = 0;
let pilotHandoffLoadGeneration = 0;
const uploadAttempts = new Map();
let pendingProjectCreate = null;
let pendingFork = null;
let rerunSourceRun = null;
let expansionEvidence = null;
let l0Evidence = null;
let consolidationEvidence = null;
let q4Evidence = null;
let q4FormDirty = false;
let q4FormRunKey = "";
let q4EditRevision = 0;
let q5FormDirty = false;
let q5EditRevision = 0;
let q5ModelEvidenceKey = "";
let q5ModelEvidenceGeneration = 0;
let q5ModelEvidenceReady = false;
let pilotReviewRunKey = "";
let pilotReviewFields = [];
let pilotReviewDrafts = new Map();
let q5Evidence = null;
let deliveryEvidence = null;
let deliverySupport = null;
let recoverySource = null;
let recoveryPanelKey = "";
let recoveryGeneration = 0;
let expansionDesignKey = "";
let expansionDesignScope = null;
let expansionDesignLoading = false;
let q4RegisterKey = "";
let q4Register = null;
let q4RegisterLoading = false;
let q4RegisterGeneration = 0;
let pilotDesignScope = null;
let pilotDesignScopeKey = "";
let pilotHandoff = null;
let pilotHandoffKey = "";
let selectedExpansionArea = "";
let expansionAreaDirty = false;
let expansionReviewKey = "";
let expansionReviewIds = [];
let expansionReviewDrafts = new Map();
let workflowEvidenceError = "";
let workflowToolEvents = [];
let workflowCreatedModels = [];
let workflowWritesUnresolved = false;
let workflowToolEventsRunId = "";
let workflowToolEventsProjectId;
let workflowToolEventsError = "";
let workflowToolEventsGeneration = 0;

function showView(view) {
  activeView = view;
  if (view !== "chat" && workflowChatRepositoryLocked) {
    workflowChatRepositoryLocked = false;
    $("repository").disabled = availableRepositories.length === 0;
  }
  if (view === "chat" && workflowChatRepositoryLocked) $("repository").disabled = true;
  const previousView = showView.last;
  showView.last = view;
  $("project-library").hidden = view !== "library";
  $("project-workspace").hidden = view !== "workspace";
  $("chat-view").hidden = view !== "chat";
  $("chat-form").hidden = view !== "chat";
  $("workspace-back").hidden = view === "library";
  $("workspace-back").textContent = view === "chat" && activeProject ? "← Projektsteget" : "← Alla projekt";
  $("page-title").textContent = view === "library" ? "IMS-projekt"
    : view === "workspace" ? activeProject?.definition.name || "IMS-projekt"
      : activeProject ? "Arbetschatt" : "Chatt";
  $("project-chat-banner").hidden = view !== "chat" || !activeProject;
  if (view === "chat" && activeProject) {
    $("chat-project-name").textContent = activeProject.definition.name;
    const stage = workflowStages[focusedStage ?? currentStageIndex()];
    $("chat-step-name").textContent = stage ? ` · ${stage.label}: ${stage.title}` : "";
  }
  // Tell screen readers and keyboard users that the page changed: new title, focus on the heading.
  const where = view === "library" ? "Alla projekt" : view === "workspace" ? activeProject?.definition.name || "Projekt" : "Chatt";
  document.title = `${where} – JAIne`;
  if (previousView && previousView !== view) {
    const heading = view === "library" ? $("library-title") : view === "workspace" ? $("project-title") : $("main");
    heading?.focus?.();
  }
}

function randomId() {
  if (!globalThis.crypto?.randomUUID) throw new Error("Webbläsaren kan inte skapa säkra projekt-ID.");
  return globalThis.crypto.randomUUID();
}

async function loadProjectPages() {
  const result = [];
  let after = "";
  for (let page = 0; page < 100; page++) {
    const suffix = after ? `&after=${encodeURIComponent(after)}` : "";
    const data = await request(`/v1/project-pages?limit=100${suffix}`);
    if (!Array.isArray(data.projects)) throw new Error("Ogiltigt projektsvar från agenten.");
    result.push(...data.projects);
    if (!data.nextCursor) return result;
    if (data.nextCursor === after) throw new Error("Projektlistan gav en upprepad sidmarkör.");
    after = data.nextCursor;
  }
  throw new Error("Projektlistan överskred sidgränsen. Försök igen.");
}

function projectButton(project, className = "") {
  const button = document.createElement("button");
  button.type = "button";
  button.className = className;
  button.textContent = project.definition.name;
  button.addEventListener("click", () => openProject(project));
  return button;
}

// Two clicks delete: the first arms the button, the second (within a minute) confirms.
function armedDelete(button, label, action) {
  let timer = null;
  const rest = button.textContent;
  button.addEventListener("click", async () => {
    if (!timer) {
      button.textContent = label;
      timer = setTimeout(() => { timer = null; button.textContent = rest; }, 60000);
      return;
    }
    clearTimeout(timer);
    timer = null;
    button.textContent = rest;
    button.disabled = true;
    try { await action(); } finally { button.disabled = false; }
  });
}

async function deleteProject(project) {
  const status = activeProject?.id === project.id ? $("project-status") : $("project-list-status");
  status.textContent = `Raderar ${project.definition.name} …`;
  try {
    await request(`/v1/projects/${encodeURIComponent(project.id)}`, { method: "DELETE" });
    if (activeProject?.id === project.id) {
      if (session) resetSession();
      resetProjectForms();
      activeProject = null;
      activeRun = null;
      projectRuns = [];
      sourceEntries = [];
      showView("library");
    }
    await refreshProjects();
    $("project-list-status").textContent = `Projektet "${project.definition.name}" är raderat.`;
  } catch (error) {
    status.textContent = `Projektet kunde inte raderas: ${error.message}`;
  }
}

function renderProjectLibrary() {
  $("project-nav").replaceChildren();
  $("project-cards").replaceChildren();
  for (const project of projects) {
    const nav = projectButton(project);
    nav.setAttribute("aria-current", activeProject?.id === project.id ? "page" : "false");
    $("project-nav").append(nav);

    const card = document.createElement("article");
    card.className = "project-card";
    const heading = document.createElement("h3");
    heading.textContent = project.definition.name;
    const description = document.createElement("p");
    description.textContent = project.definition.description || "IMS-projekt utan beskrivning.";
    const nextAction = document.createElement("p");
    nextAction.className = "project-card-next";
    const meta = document.createElement("div");
    meta.className = "project-card-meta";
    const chip = document.createElement("span");
    chip.className = "status-chip";
    const summary = projectRunSummaries.get(project.id);
    if (!summary) {
      chip.textContent = "Hämtar projektstatus …";
      meta.append(chip);
      nextAction.textContent = "Nästa: hämtar projektets senaste körning.";
    } else if (summary.error) {
      chip.textContent = "Status kunde inte läsas";
      chip.dataset.state = "blocked";
      const error = document.createElement("small");
      error.textContent = summary.error;
      meta.append(chip, error);
      nextAction.textContent = "Nästa steg kräver att projektstatusen går att läsa.";
    } else if (!summary.run) {
      chip.textContent = "Ingen körning ännu";
      meta.append(chip);
      nextAction.textContent = "Nästa: importera den ifyllda IMS-planen.";
    } else {
      const stage = workflowStages[stageIndexFor(summary.run)];
      chip.textContent = `${stage?.label || summary.run.phase} · ${runStatusLabel(summary.run)}`;
      chip.dataset.state = summary.run.status === "complete" ? "done" : "active";
      const baseline = document.createElement("small");
      const target = summary.run.targetRepositoryId || "inte valt";
      baseline.textContent = `Utgångspunkt ${summary.run.baselineSha256.slice(0, 12)}… · målrepository ${target} · startad ${formatTime(summary.run.createdAtMs)}`;
      meta.append(chip, baseline);
      nextAction.textContent = `Nästa: ${projectNextAction(summary.run)}`;
    }
    const open = projectButton(project, "quiet");
    open.textContent = "Öppna projekt";
    const remove = document.createElement("button");
    remove.type = "button";
    remove.className = "quiet danger";
    remove.textContent = "Radera";
    armedDelete(remove, `Klicka igen för att radera "${project.definition.name}" för gott`, () => deleteProject(project));
    card.append(heading, description, nextAction, meta, open, remove);
    $("project-cards").append(card);
  }
  $("project-empty").hidden = projects.length > 0;
  $("project-cards").hidden = projects.length === 0;
  $("project-list-status").textContent = projects.length
    ? `${projects.length} ${projects.length === 1 ? "projekt" : "projekt"}`
    : "";
}

function projectNextAction(run) {
  if (run.status === "blocked") return "Åtgärda blockeringen innan arbetet fortsätter.";
  if (run.status === "needs_correction") return "Korrigera underlaget innan nästa beslut.";
  if (run.status === "waiting_for_user") return "Granska underlaget och fatta nästa beslut.";
  if (run.status === "complete") return "Levererad – den här körningen är avslutad.";
  const actions = [
    "Importera den ifyllda IMS-planen.",
    "Granska planen och stäm av G0.",
    "Granska designunderlaget och fatta G1-beslut.",
    "Stäm av handoff-kontraktet.",
    "Förbered och verifiera målrepositoryt.",
    "Granska pilotresultatet innan expansion.",
    "Följ upp överenskomna områden.",
    "Verifiera helheten och färdigställ källkartan.",
    "Samla slutunderlag och fatta leveransbeslut."
  ];
  return actions[stageIndexFor(run)] || "Öppna projektet för att granska nästa steg.";
}

async function refreshProjects() {
  $("project-list-status").textContent = "Hämtar projekt …";
  try {
    projects = await loadProjectPages();
    projects.sort((left, right) => left.definition.name.localeCompare(right.definition.name));
    projectRunSummaries = new Map();
    renderProjectLibrary();
    let nextProject = 0;
    const workerCount = Math.min(4, projects.length);
    await Promise.all(Array.from({ length: workerCount }, async () => {
      while (nextProject < projects.length) {
        const project = projects[nextProject++];
        try {
          const runs = await loadRuns(project.id);
          projectRunSummaries.set(project.id, { run: runs[0] || null });
        } catch (error) {
          projectRunSummaries.set(project.id, { error: error.message });
        }
        renderProjectLibrary();
      }
    }));
    $("project-list-status").textContent = projects.length
      ? `${projects.length} ${projects.length === 1 ? "projekt" : "projekt"}`
      : "";
  } catch (error) {
    $("project-list-status").textContent = error.message;
  }
}

async function loadRuns(projectId) {
  const result = [];
  let after = "";
  for (let page = 0; page < 10; page++) {
    const suffix = after ? `&after=${encodeURIComponent(after)}` : "";
    const data = await request(`/v1/projects/${encodeURIComponent(projectId)}/ims/runs?limit=100${suffix}`);
    if (!Array.isArray(data.runs)) throw new Error("Ogiltig körningshistorik från agenten.");
    result.push(...data.runs);
    if (!data.nextCursor) {
      result.sort((left, right) => right.createdAtMs - left.createdAtMs || right.id.localeCompare(left.id));
      return result;
    }
    if (data.nextCursor === after) throw new Error("Körningshistoriken gav en upprepad sidmarkör.");
    after = data.nextCursor;
  }
  throw new Error("Projektet har fler körningar än historikvyn kan läsa.");
}

async function readArtifact(projectId, name) {
  try {
    return await request(`/v1/projects/${encodeURIComponent(projectId)}/artifacts/${encodeURIComponent(name)}`);
  } catch (error) {
    if (error.status === 404) return null;
    throw error;
  }
}

async function readRunArtifact(run, gate, name) {
  const evidence = run.gateEvidence.filter(item =>
    item.gate === gate && item.artifactName === name).at(-1);
  if (!evidence) return null;
  return request(
    `/v1/projects/${encodeURIComponent(run.projectId)}/artifacts/${encodeURIComponent(name)}/revisions/${encodeURIComponent(evidence.artifactRevision)}`
  );
}

async function loadProjectSources(projectId) {
  let index = await readArtifact(projectId, "IMS-SOURCE-INDEX.json");
  let entries = [];
  if (index) {
    try {
      const parsed = JSON.parse(index.text);
      if (parsed.version !== 1 || !Array.isArray(parsed.entries)) throw new Error();
      entries = parsed.entries.filter(entry =>
        typeof entry.sourceId === "string" && typeof entry.name === "string" &&
        ["plan", "source"].includes(entry.kind));
    } catch {
      throw new Error("Det går inte att läsa projektets källregister. Underlagen finns kvar. Behåll körningens utgångspunkt och kontakta support.");
    }
  }
  const ids = [];
  let after = "";
  for (let page = 0; page < 100; page++) {
    const suffix = after ? `&after=${encodeURIComponent(after)}` : "";
    const data = await request(`/v1/projects/${encodeURIComponent(projectId)}/sources?limit=100${suffix}`);
    if (!Array.isArray(data.sources)) throw new Error("Ogiltigt underlagssvar från agenten.");
    ids.push(...data.sources);
    if (!data.next_cursor) break;
    if (data.next_cursor === after) throw new Error("Underlagslistan gav en upprepad sidmarkör.");
    after = data.next_cursor;
    if (page === 99) throw new Error("Projektet har fler källor än arbetsytan kan läsa.");
  }
  const known = new Map(entries.map(entry => [entry.sourceId, entry]));
  sourceEntries = ids.map(sourceId => known.get(sourceId) || {
    sourceId, name: `Underlag ${sourceId.slice(0, 8)}`, kind: "source", sha256: ""
  });
  sourceIndexArtifact = index;
}

async function saveSourceIndex(projectId, additions) {
  for (let attempt = 0; attempt < 2; attempt++) {
    const current = await readArtifact(projectId, "IMS-SOURCE-INDEX.json");
    let entries = [];
    if (current) {
      try {
        const parsed = JSON.parse(current.text);
        if (parsed.version !== 1 || !Array.isArray(parsed.entries)) throw new Error();
        entries = parsed.entries;
      } catch {
        throw new Error("Källregistrets format är ogiltigt; underlaget sparades men registerändringen stoppades.");
      }
    }
    const merged = new Map(entries.map(entry => [entry.sourceId, entry]));
    for (const entry of additions) merged.set(entry.sourceId, entry);
    try {
      const saved = await request(`/v1/projects/${encodeURIComponent(projectId)}/artifacts/IMS-SOURCE-INDEX.json`, {
        method: "PUT",
        body: JSON.stringify({
          revision: current?.revision || "new",
          text: JSON.stringify({ version: 1, entries: [...merged.values()] }, null, 2)
        })
      });
      sourceIndexArtifact = saved;
      return;
    } catch (error) {
      if (error.status !== 409 || attempt === 1) throw error;
    }
  }
}

function fileSignature(projectId, files, kind) {
  return `${projectId}:${kind}:${[...files].map(file =>
    `${file.name}:${file.size}:${file.lastModified || 0}`).join("|")}`;
}

async function readTextFile(file) {
  if (!file || file.size > 4 * 1024 * 1024) throw new Error("Varje textfil får vara högst 4 MiB.");
  let text;
  try {
    const bytes = await file.arrayBuffer();
    text = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes);
  } catch {
    throw new Error(`${file.name}: filen är inte giltig UTF-8-text.`);
  }
  if (new TextEncoder().encode(text).byteLength > 4 * 1024 * 1024) {
    throw new Error(`${file.name}: den avkodade texten är större än 4 MiB.`);
  }
  return text;
}

function unresolvedPlanPlaceholders(text) {
  return [...new Set([...text.matchAll(/\{\{\s*([A-Z][A-Z0-9_]*)\s*\}\}/g)]
    .map(match => match[1]))];
}

async function uploadProjectFiles(projectId, files, kind, attemptKey) {
  if (!files.length) return [];
  const signature = fileSignature(projectId, files, kind);
  let attempt = uploadAttempts.get(attemptKey);
  if (!attempt || attempt.signature !== signature) {
    attempt = {
      signature,
      documents: [...files].map(file => ({ id: randomId(), file, kind, text: null, entry: null }))
    };
    uploadAttempts.set(attemptKey, attempt);
  }
  const imported = [];
  for (const document of attempt.documents) {
    document.text ??= await readTextFile(document.file);
    const source = await request(
      `/v1/projects/${encodeURIComponent(projectId)}/sources/${encodeURIComponent(document.id)}`,
      { method: "PUT", body: document.text, headers: { "Content-Type": "text/plain; charset=utf-8" } }
    );
    document.entry = {
      sourceId: source.source_id,
      name: document.file.name,
      kind: document.kind,
      sha256: source.sha256,
      size: new TextEncoder().encode(document.text).byteLength,
      importedAtMs: Date.now()
    };
    await saveSourceIndex(projectId, [document.entry]);
    imported.push(document.entry);
  }
  uploadAttempts.delete(attemptKey);
  return imported;
}

function stageIndexFor(run) {
  if (!run) return 0;
  const phaseIndex = workflowPhaseOrder.indexOf(run.phase);
  return phaseIndex < 0 ? 1 : phaseIndex + 1;
}

function currentStageIndex() {
  return stageIndexFor(activeRun);
}

function sourceName(sourceId) {
  return sourceEntries.find(entry => entry.sourceId === sourceId)?.name
    || `Underlag ${String(sourceId).slice(0, 8)}`;
}

function formatTime(timestamp) {
  if (!Number.isFinite(timestamp)) return "Okänt datum";
  return new Intl.DateTimeFormat("sv-SE", { dateStyle: "medium", timeStyle: "short" })
    .format(new Date(timestamp));
}

function runStatusLabel(run) {
  const labels = {
    in_progress: "Pågår",
    waiting_for_user: "Väntar på beslut",
    needs_correction: "Behöver korrigeras",
    blocked: "Blockerad",
    complete: "Levererad"
  };
  return labels[run.status] || "Okänd status";
}

function renderRunSources(run) {
  if (!run) {
    $("run-baseline").textContent = "Plan och underlag visas när en körning har startats.";
    $("run-sources").replaceChildren();
    $("run-target").textContent = "";
    return;
  }
  $("run-baseline").textContent = `Plan: ${sourceName(run.plan.sourceId)} · SHA-256 ${run.plan.sha256.slice(0, 12)}…`;
  $("run-sources").replaceChildren();
  for (const source of run.sourceBaseline) {
    const item = document.createElement("li");
    item.textContent = sourceName(source.sourceId);
    const digest = document.createElement("small");
    digest.textContent = `SHA-256 ${source.sha256.slice(0, 12)}…`;
    item.append(digest);
    $("run-sources").append(item);
  }
  if (!run.sourceBaseline.length) {
    const item = document.createElement("li");
    item.textContent = "Inga fler underlag i utgångspunkten.";
    $("run-sources").append(item);
  }
  $("run-target").textContent = run.targetRepositoryId
    ? `Målrepository: ${targetRepositoryName()}` : "Målrepository väljs och bekräftas i G2.";
}

function renderRunHistory() {
  $("run-history").replaceChildren();
  $("run-count").textContent = projectRuns.length ? `${projectRuns.length} körningar` : "";
  for (const run of projectRuns) {
    const button = document.createElement("button");
    button.type = "button";
    button.setAttribute("aria-current", activeRun?.id === run.id ? "true" : "false");
    const stage = workflowStages[stageIndexFor(run)];
    const heading = document.createElement("strong");
    heading.textContent = stage ? `${stage.label} · ${runStatusLabel(run)}` : runStatusLabel(run);
    const time = document.createElement("small");
    time.textContent = formatTime(run.createdAtMs);
    button.append(heading, time);
    button.addEventListener("click", () => openRun(run.id));
    $("run-history").append(button);
  }
  $("rerun-open").hidden = projectRuns.length === 0;
}

function renderProjectSources() {
  $("project-source").replaceChildren(new Option("Välj ingen källa för nästa fråga", ""));
  const allowedIds = activeRun ? new Set([activeRun.plan?.sourceId, ...(activeRun.sourceBaseline || []).map(item => item.sourceId)]) : null;
  const entries = sourceEntries.filter(entry => !allowedIds || allowedIds.has(entry.sourceId));
  for (const entry of entries) {
    $("project-source").add(new Option(`${entry.kind === "plan" ? "Plan" : "Underlag"} · ${entry.name}`, entry.sourceId));
  }
  $("project-source").value = entries.some(entry => entry.sourceId === selectedProjectSource)
    ? selectedProjectSource : (activeRun ? "" : entries.find(entry => entry.kind === "plan")?.sourceId || "");
  selectedProjectSource = $("project-source").value;
  $("project-source").disabled = entries.length === 0;
  $("project-source-pick").hidden = !activeProject;
}

function renderStepper() {
  $("workflow-stepper").replaceChildren();
  const current = currentStageIndex();
  const selected = focusedStage ?? current;
  workflowStages.forEach((stage, index) => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "workflow-step";
    button.setAttribute("aria-current", selected === index ? "step" : "false");
    button.setAttribute("data-complete", index < current ? "true" : "false");
    button.disabled = index > current;
    const number = document.createElement("span");
    number.className = "step-number";
    number.textContent = index < current ? "✓" : String(index + 1).padStart(2, "0");
    const label = document.createElement("span");
    label.className = "workflow-step-label";
    label.textContent = stage.label;
    button.append(number, label);
    if (index <= current) button.addEventListener("click", () => {
      focusedStage = index;
      renderProjectWorkspace();
    });
    $("workflow-stepper").append(button);
  });
}

function renderStepDetails(index, readOnly) {
  pilotDesignLoadGeneration += 1;
  pilotHandoffLoadGeneration += 1;
  const stage = workflowStages[index];
  $("step-kicker").textContent = `${String(index + 1).padStart(2, "0")} / ${workflowStages.length} · ${stage.label}`;
  $("step-title").textContent = stage.title;
  $("step-purpose").textContent = stage.purpose;
  $("step-owner").textContent = stage.owner;
  $("step-write-policy").textContent = stage.writes;
  $("step-instructions").replaceChildren();
  for (const instruction of stage.instructions) {
    const item = document.createElement("li");
    item.textContent = instruction;
    $("step-instructions").append(item);
  }
  $("plan-import-form").hidden = true;
  $("g0-form").hidden = true;
  $("g1-form").hidden = true;
  $("handoff-form").hidden = true;
  $("g2-form").hidden = true;
  $("pilot-workflow").hidden = true;
  $("expansion-workflow").hidden = true;
  $("l0-workflow").hidden = true;
  $("consolidation-workflow").hidden = true;
  $("q4q5-workflow").hidden = true;
  $("acceptance-workflow").hidden = true;
  $("completed-step").hidden = true;
  $("later-step").hidden = true;
  const current = currentStageIndex();
  const selectedCurrent = index === current && !readOnly;
  if ((!selectedCurrent || stage.id !== "q4_q5") && q5ModelEvidenceKey) {
    q5ModelEvidenceKey = "";
    q5ModelEvidenceReady = false;
    q5ModelEvidenceGeneration += 1;
  }
  const guidedPhases = ["g2", "pilot", "expansion", "l0", "q4_q5", "acceptance"];
  $("step-chat").hidden = !activeRun || index === 0
    || (guidedPhases.includes(stage.id) && (readOnly || activeRun.phase !== stage.phase
      || (activeRun.status !== "in_progress"
        && !(stage.id === "acceptance" && activeRun.status === "needs_correction"))));
  $("step-back").hidden = index === current;
  if (!workspaceReady) {
    $("later-step").hidden = false;
    $("later-step-title").textContent = "Projektdata kunde inte hämtas";
    $("later-step-content").textContent = workspaceError || "Försök läsa in projektet igen.";
    $("step-chat").hidden = true;
    return;
  }
  $("later-step-title").textContent = "Nästa del av arbetsgången";
  $("later-step-content").textContent =
    "Här fortsätter arbetet i samma projekt och körning. Detaljflödet för denna grind är ännu inte aktiverat i webbgränssnittet; inga steg markeras automatiskt som klara.";
  if (index < current || (index === current && readOnly)) {
    $("completed-step").hidden = false;
    $("completed-summary").textContent = index === 0
      ? `Utgångspunkten skapades ${formatTime(activeRun.createdAtMs)}. Den här körningen kan bara läsas.`
      : `${stage.label} godkändes i körning ${activeRun.id.slice(0, 8)}.`;
    showEvidenceForStage(index, activeRun);
  } else if (selectedCurrent && index === 0) {
    $("plan-import-form").hidden = false;
    $("completed-evidence").textContent = "";
  } else if (selectedCurrent && stage.id === "g0") {
    $("g0-form").hidden = false;
  } else if (selectedCurrent && stage.id === "g1") {
    $("g1-form").hidden = false;
  } else if (selectedCurrent && stage.id === "handoff") {
    $("handoff-form").hidden = false;
    void ensureG2Repositories();
  } else if (selectedCurrent && stage.id === "g2") {
    $("g2-form").hidden = false;
    restoreG2SetupToForm(activeRun.g2Setup);
  } else if (selectedCurrent && stage.id === "pilot") {
    $("pilot-workflow").hidden = false;
    $("pilot-work-section").hidden =
      !["in_progress", "needs_correction"].includes(activeRun.status);
    $("pilot-review-section").hidden = activeRun.status !== "waiting_for_user";
    $("pilot-correction-section").hidden = activeRun.status !== "needs_correction";
    restorePilotEvidenceToForm(activeRun.pilotEvidence, activeRun.status);
    renderPilotAuto();
    void loadPilotAuto(activeRun);
    void loadPilotDesign(activeRun);
    void loadPilotHandoff(activeRun);
  } else if (selectedCurrent && stage.id === "expansion") {
    $("expansion-workflow").hidden = false;
    const ref = activeRun.gateEvidence.filter(item => item.gate === "g1" && item.artifactName === "G1-DESIGN.md").at(-1);
    if (expansionDesignKey !== `${activeRun.projectId}/${activeRun.id}/${ref?.artifactRevision || ""}`) {
      expansionDesignScope = null;
    }
    renderExpansionEvidence();
    renderExpansionAuto();
    void loadExpansionDesign(activeRun);
    void loadExpansionAuto(activeRun);
  } else if (selectedCurrent && stage.id === "l0") {
    $("l0-workflow").hidden = false;
    renderL0Evidence();
    renderL0Auto();
    void loadL0Auto(activeRun);
  } else if (selectedCurrent && stage.id === "consolidation") {
    $("consolidation-workflow").hidden = false;
    renderConsolidationEvidence();
    renderConsolidationAuto();
    void loadConsolidationAuto(activeRun);
  } else if (selectedCurrent && stage.id === "q4_q5") {
    $("q4q5-workflow").hidden = false;
    renderQ4Q5Evidence();
    renderQaAuto();
    void loadQaAuto(activeRun);
    void loadQ4Register(activeRun);
  } else if (selectedCurrent && stage.id === "acceptance") {
    $("acceptance-workflow").hidden = false;
    renderDeliveryEvidence();
  } else {
    $("later-step").hidden = false;
  }
  if (workflowEvidenceError && selectedCurrent) {
    const statusId = {
      expansion: "expansion-status",
      l0: "l0-status",
      q4_q5: "q4-status",
      acceptance: "delivery-status"
    }[stage.id];
    if (statusId) $(statusId).textContent = `Sparat underlag kunde inte läsas: ${workflowEvidenceError}`;
  }
  $("g0-submit").disabled = readOnly;
  $("g1-submit").disabled = readOnly;
  $("handoff-submit").disabled = readOnly;
  $("g2-save").disabled = readOnly;
  $("g2-approve").disabled = readOnly || !g2FormIsComplete();
  updatePostWorkflowButtons();
  renderWorkflowToolEventsPanel(index, activeRun);
  if (activeRun && (workflowToolEventsRunId !== activeRun.id || workflowToolEventsProjectId !== activeRun.projectId)) {
    void loadWorkflowToolEvents(activeRun);
  }
}

function renderWorkflowToolEventsPanel(index, run) {
  const stage = workflowStages[index];
  const panel = $("workflow-tool-events");
  const phases = ["g2", "pilot", "expansion", "l0", "q4_q5"];
  const key = run ? `${run.projectId}/${run.id}` : "";
  if (recoveryPanelKey !== key) {
    recoveryPanelKey = key;
    recoveryGeneration++;
    recoverySource = null;
    $("recovery-source").replaceChildren(new Option("Välj tidigare körning", ""));
    $("recovery-inspection").replaceChildren(new Option("Välj läsning från denna körning", ""));
    $("recovery-source-events").textContent = "";
    $("recovery-status").textContent = "";
    $("recovery-notes").value = "";
    $("recovery-confirm").checked = false;
  }
  panel.hidden = !run || !phases.includes(stage?.phase);
  if (panel.hidden) return;
  const list = $("workflow-tool-event-list");
  list.replaceChildren();
  if (workflowToolEventsRunId !== run.id || workflowToolEventsProjectId !== run.projectId) {
    $("workflow-tool-events-status").textContent = "Hämtar verktygsresultat …";
    return;
  }
  if (workflowToolEventsError) {
    $("workflow-tool-events-status").textContent =
      `Verktygsresultat kunde inte hämtas: ${workflowToolEventsError}`;
    return;
  }
  const events = workflowToolEvents
    .filter(event => event.phase === stage.phase)
    .slice(-50)
    .reverse();
  const started = workflowToolEvents.filter(event =>
    event.storageOrigin === "server" && event.eventKind === "started" && event.operationId);
  const unresolved = started.some(event => {
    const finished = workflowToolEvents.find(item => item.storageOrigin === "server"
      && item.eventKind === "finished" && item.operationId === event.operationId
      && item.tool === event.tool && item.phase === event.phase && item.approvalId === event.approvalId);
    return !finished || !["succeeded", "not_executed"].includes(finished.outcome);
  });
  $("workflow-tool-events-status").textContent = events.length
    ? `${events.length} resultat för ${stage.label}${workflowToolEvents.filter(event => event.phase === stage.phase).length > events.length
      ? " (visar de senaste 50)" : ""}.`
    : `Inga modelM8-resultat sparade för ${stage.label} ännu.`;
  if (unresolved) $("workflow-tool-events-status").textContent +=
    " En modellskrivning har okänt utfall. Nya skrivningar och leverans är spärrade; kontrollera målrepositoryt och starta en separat granskad återställningskörning.";
  for (const model of workflowCreatedModels.filter(item => item.phase === stage.phase)) {
    $("workflow-tool-events-status").textContent += model.verified
      ? ` Modell ${model.modelId} är skapad och läst tillbaka.`
      : ` Modell ${model.modelId} är skapad men ännu inte verifierad. Läs tillbaka den med get_process_overview i målrepositoryt innan nästa skrivning.`;
  }
  if (workflowWritesUnresolved && !unresolved && !workflowCreatedModels.some(item => !item.verified)) {
    $("workflow-tool-events-status").textContent +=
      " En skrivning saknar verifierbart resultat. Kontrollera målrepositoryt innan du fortsätter.";
  }
  for (const event of events) {
    const details = document.createElement("details");
    const summary = document.createElement("summary");
    const outcome = event.version === 6 ? "mänskligt återhämtningsbeslut" : event.eventKind === "started" ? "skrivning påbörjad" : ({
      succeeded: "lyckades",
      failed: "misslyckades",
      unknown: "okänt utfall",
      not_executed: "kördes inte"
    }[event.outcome] || "okänt utfall");
    summary.textContent = `${event.version === 6 ? "Återhämtning" : event.tool} · ${outcome} · ${formatTime(event.recordedAtMs)}`
      + (event.eventId ? ` · händelse-ID: ${event.eventId}` : "")
      + (event.requestedModelId ? ` · begärt modell-ID: ${event.requestedModelId}` : "")
      + (event.checkScopeComplete === false ? " · filtrerad kontroll" : "")
      + (event.storageOrigin === "legacy" ? " · äldre logg, ursprung ej verifierat" : "");
    details.append(summary);
    const result = document.createElement("pre");
    result.textContent = event.result
      ?? (event.resultOmitted === "sensitive"
        ? "Resultatet utelämnades eftersom det innehöll skyddade uppgifter."
        : "Resultatet var för stort för att sparas; endast anropsstatus registrerades.");
    details.append(result);
    list.append(details);
  }
  const sourceSelect = $("recovery-source");
  const previousSource = sourceSelect.value;
  sourceSelect.replaceChildren(new Option("Välj tidigare körning", ""));
  for (const candidate of projectRuns.filter(item => item.id !== run.id
      && item.targetRepositoryId === run.targetRepositoryId)) {
    sourceSelect.add(new Option(`${formatTime(candidate.createdAtMs)} · ${candidate.id}`, candidate.id));
  }
  sourceSelect.value = previousSource;
  const inspectionSelect = $("recovery-inspection");
  const previousInspection = inspectionSelect.value;
  inspectionSelect.replaceChildren(new Option("Välj läsning från denna körning", ""));
  for (const event of workflowToolEvents.filter(item => item.storageOrigin === "server"
      && item.outcome === "succeeded" && item.result != null
      && ["get_repository", "find_models", "get_process_overview", "get_navigation_tree"].includes(item.tool))) {
    inspectionSelect.add(new Option(`${event.tool} · ${event.eventId}`, event.eventId));
  }
  inspectionSelect.value = previousInspection;
}

async function loadWorkflowToolEvents(run, force = false) {
  if (!run) return;
  if (!force && workflowToolEventsRunId === run.id && workflowToolEventsProjectId === run.projectId) return;
  const generation = ++workflowToolEventsGeneration;
  workflowToolEventsRunId = run.id;
  workflowToolEventsProjectId = run.projectId;
  workflowToolEvents = [];
  workflowCreatedModels = [];
  workflowWritesUnresolved = false;
  workflowToolEventsError = "";
  renderWorkflowToolEventsPanel(focusedStage ?? currentStageIndex(), run);
  const isCurrent = () => {
    if (generation !== workflowToolEventsGeneration) return false;
    if (activeRun?.id === run.id && activeRun.projectId === run.projectId) return true;
    workflowToolEventsRunId = "";
    workflowToolEventsProjectId = undefined;
    return false;
  };
  try {
    const data = await request(
      `/v1/projects/${encodeURIComponent(run.projectId)}/ims/runs/${encodeURIComponent(run.id)}/tool-events`
    );
    if (!isCurrent()) return;
    if (!Array.isArray(data.events)) throw new Error("Ogiltigt verktygsresultat från agenten.");
    workflowToolEvents = data.events;
    workflowCreatedModels = Array.isArray(data.createdModels) ? data.createdModels : [];
    workflowWritesUnresolved = data.unresolvedWrites === true;
    if (activeRun?.id === run.id) {
      renderWorkflowToolEventsPanel(focusedStage ?? currentStageIndex(), run);
      if (run.phase === "pilot") {
        renderPilotReviewEvidence(activeRun.pilotEvidence);
        updatePilotButtons();
      }
      if (run.phase === "l0") renderL0NavigationWarnings();
      if (run.phase === "expansion") renderActiveArea();
    }
  } catch (error) {
    if (!isCurrent()) return;
    workflowToolEventsError = error.message;
    if (activeRun?.id === run.id) {
      renderWorkflowToolEventsPanel(focusedStage ?? currentStageIndex(), run);
      if (run.phase === "l0") renderL0NavigationWarnings();
    }
  }
}

async function showEvidenceForStage(index, run) {
  const generation = ++evidenceLoadGeneration;
  $("completed-evidence").textContent = "Hämtar avstämt underlag …";
  if (index === 3) {
    try {
      const ref = run.gateEvidence.filter(item => item.gate === "handoff").at(-1);
      const artifact = ref ? await readRunArtifact(run, "handoff", ref.artifactName) : null;
      if (generation === evidenceLoadGeneration) {
        $("completed-evidence").textContent = artifact?.text || "Inget revisionsbundet handoff-underlag hittades.";
      }
    } catch (error) {
      if (generation === evidenceLoadGeneration) {
        $("completed-evidence").textContent = `Kunde inte läsa avstämt underlag: ${error.message}`;
      }
    }
    return;
  }
  let artifactName = null;
  if (index === 1) artifactName = "STATE.md";
  if (index === 2) artifactName = "G1-DESIGN.md";
  if (index === 4) artifactName = "G2-REPOSITORY.json";
  if (index === 5) artifactName = "PILOT-DELIVERY.json";
  if (index === 6) artifactName = "IMS-EXPANSION.json";
  if (index === 7) artifactName = "L0-DELIVERY.json";
  if (index === 8) artifactName = "CONSOLIDATION.json";
  if (index === 10) artifactName = "IMS-DELIVERY.json";
  if (index === 9) {
    const q4 = run.gateEvidence.filter(item => item.gate === "q4").at(-1);
    const q5 = run.gateEvidence.filter(item => item.gate === "q5").at(-1);
    const refs = [q4, q5].filter(Boolean);
    if (!refs.length) {
      $("completed-evidence").textContent = "Ingen läsbar evidens är knuten till det här steget.";
      return;
    }
    try {
      const artifacts = await Promise.all(refs.map(evidence => request(
        `/v1/projects/${encodeURIComponent(run.projectId)}/artifacts/${encodeURIComponent(evidence.artifactName)}/revisions/${encodeURIComponent(evidence.artifactRevision)}`
      )));
      if (generation === evidenceLoadGeneration) {
        $("completed-evidence").textContent = artifacts.map(item => item.text).join("\n\n--- Q4 / Q5 ---\n\n");
      }
    } catch (error) {
      if (generation === evidenceLoadGeneration) $("completed-evidence").textContent = `Kunde inte läsa avstämt underlag: ${error.message}`;
    }
    return;
  }
  const evidence = artifactName && run.gateEvidence
    .filter(item => item.artifactName === artifactName)
    .at(-1);
  if (!evidence) {
    $("completed-evidence").textContent = index === 0 ? "" : "Ingen läsbar evidens är knuten till det här steget.";
    return;
  }
  try {
    const artifact = await request(
      `/v1/projects/${encodeURIComponent(run.projectId)}/artifacts/${encodeURIComponent(evidence.artifactName)}/revisions/${encodeURIComponent(evidence.artifactRevision)}`
    );
    if (generation === evidenceLoadGeneration) $("completed-evidence").textContent = artifact.text;
  } catch (error) {
    if (generation === evidenceLoadGeneration) $("completed-evidence").textContent = `Kunde inte läsa avstämt underlag: ${error.message}`;
  }
}

function renderProjectWorkspace() {
  if (!activeProject) return;
  $("project-title").textContent = activeProject.definition.name;
  $("project-description").textContent = activeProject.definition.description || "IMS-projekt";
  const current = currentStageIndex();
  const readOnly = Boolean(activeRun && (activeRun.id !== projectRuns[0]?.id
    || ["blocked", "complete"].includes(activeRun.status)));
  $("run-status").hidden = !activeRun;
  $("run-status").textContent = activeRun ? runStatusLabel(activeRun) : "";
  $("run-status").dataset.state = activeRun?.status === "complete" ? "done"
    : activeRun?.status === "in_progress" ? "active" : "";
  renderRunSources(activeRun);
  renderRunHistory();
  renderProjectSources();
  $("add-sources-form").hidden = !activeRun;
  renderStepper();
  renderStepDetails(focusedStage ?? current, readOnly);
  renderProjectLibrary();
}

const g0TargetRepositoryHeading = "\n\n## Målrepository (G0)\n";

function splitG0State(text) {
  const marker = text.lastIndexOf(g0TargetRepositoryHeading);
  if (marker < 0) return { narrative: text, targetRepository: "", reviewed: false };
  const section = text.slice(marker + g0TargetRepositoryHeading.length);
  const name = section.match(/^- Avstämt namn: (.+)$/m)?.[1] || "";
  return {
    narrative: text.slice(0, marker).trimEnd(),
    targetRepository: name,
    reviewed: Boolean(name)
  };
}

const workflowUuidPattern = /^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/;

// Each secondary language is checked against the primary (the first); a
// one-language repository checks its only language.
function translationLanguageIds(setup) {
  const ids = setup?.languageIds || [];
  return ids.length > 1 ? ids.slice(1) : ids;
}

function translationCompareMatches(event, setup) {
  const ids = setup?.languageIds || [];
  return ids.length > 1 ? event.compareLanguageId === ids[0] : !event.compareLanguageId;
}

function translationInstruction(setup) {
  const ids = setup?.languageIds || [];
  return ids.length > 1
    ? `separat för varje sekundärspråk (${ids.slice(1).join(", ")}) med compareLanguageId ${ids[0]} (primärspråket); kontrollera även BO- och rollsymboler`
    : `för språket ${ids.join(", ")}`;
}

function parseLanguageIds(value) {
  const ids = value.split(/[\s,;]+/).filter(Boolean);
  if (!ids.length || ids.length > 16 || ids.some(id => !workflowUuidPattern.test(id))
      || new Set(ids).size !== ids.length) {
    throw new Error("Välj språken modellerna ska skapas på. JAIne har inte hittat dem i repositoryt.");
  }
  return ids;
}

function validateDocumentRoot(keyValue, rootValue) {
  const key = keyValue.trim();
  const value = rootValue.trim();
  if (!/^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/.test(key)) {
    throw new Error("Dokumentrotsnyckeln måste börja med en bokstav eller siffra och innehålla högst 64 tecken.");
  }
  if (!value || new TextEncoder().encode(value).length > 2048
      || !(value.startsWith("https://") || value.startsWith("file:///"))) {
    throw new Error("Dokumentroten måste börja med https:// eller file:/// och vara högst 2048 tecken.");
  }
  return { documentRootKey: key, documentRootValue: value };
}

function readG2SetupFromForm(targetRepositoryId) {
  const { documentRootKey, documentRootValue } = validateDocumentRoot(
    $("g2-root-key").value, $("g2-root-value").value
  );
  const smokeSymbolId = $("g2-smoke-symbol").value.trim();
  if (smokeSymbolId && !workflowUuidPattern.test(smokeSymbolId)) {
    throw new Error("Smoketest-symbolens ID är inte ett giltigt ID.");
  }
  return {
    repositoryConfirmed: $("g2-repository-confirmed").checked,
    emptyRepositoryConfirmed: $("g2-empty-confirmed").checked,
    languageIds: parseLanguageIds($("g2-language-ids").value),
    documentRootKey,
    documentRootValue,
    smokeSymbolId: smokeSymbolId || null,
    smokeLinkVerified: $("g2-smoke-link-verified").checked,
    allLanguagesVerified: $("g2-languages-verified").checked,
    fixtureRemoved: $("g2-fixture-removed").checked,
    writeScopeLocked: $("g2-scope-locked").checked,
    writeScopeRepositoryId: targetRepositoryId
  };
}

const G2_CHECKBOXES = [
  "g2-repository-confirmed", "g2-empty-confirmed", "g2-smoke-link-verified",
  "g2-languages-verified", "g2-fixture-removed", "g2-scope-locked"
];

function keepG2Inputs() {
  const boxes = G2_CHECKBOXES.map((id) => [id, $(id) && $(id).checked]);
  const symbol = $("g2-smoke-symbol") ? $("g2-smoke-symbol").value : "";
  return () => {
    for (const [id, checked] of boxes) if ($(id) && checked) $(id).checked = true;
    if ($("g2-smoke-symbol") && symbol && !$("g2-smoke-symbol").value) $("g2-smoke-symbol").value = symbol;
  };
}

// The deliverables text is the only thing a person edits. Format, one block per handover:
//   Process: Sälja -> Leverera
//   Leverabler: Handoverdokument, Leveransavtal
let handoffRegisterTitles = null;

function parseDeliverables(text, registerTitles) {
  const rows = [];
  const problems = [];
  const canonical = new Map((registerTitles || []).map(title => [title.toLowerCase(), title]));
  const blocks = text.split(/\r?\n\s*\r?\n/).map(block => block.trim()).filter(Boolean);
  blocks.forEach((block, index) => {
    const lines = block.split(/\r?\n/).map(line => line.trim()).filter(Boolean);
    const head = lines[0]?.match(/^Process:\s*(.+?)\s*(?:->|→|=>)\s*(.+)$/i);
    const deliverables = lines.find(line => /^Leverabler?:/i.test(line))?.replace(/^Leverabler?:\s*/i, "");
    const label = `Block ${index + 1}`;
    if (!head) { problems.push(`${label}: raden ska se ut så här: Process: Från -> Till`); return; }
    const resolve = name => canonical.size ? canonical.get(name.toLowerCase()) : name;
    const from = resolve(head[1].trim()), to = resolve(head[2].trim());
    for (const [given, found] of [[head[1].trim(), from], [head[2].trim(), to]]) {
      if (!found) problems.push(`${label}: "${given}" finns inte i processregistret.`);
    }
    const items = (deliverables || "").split(/[,;]/).map(item => item.trim()).filter(Boolean);
    if (!items.length) problems.push(`${label}: skriv minst en leverabel efter "Leverabler:".`);
    if (from && to && from === to) problems.push(`${label}: en process kan inte lämna över till sig själv.`);
    if (from && to && from !== to) {
      for (const item of items) {
        if (utf8Length(item) > 160) { problems.push(`${label}: "${item.slice(0, 30)}…" är för långt.`); continue; }
        rows.push({ businessObject: item, producerProcess: from, consumerProcess: to });
      }
    }
  });
  const seen = new Set();
  const unique = rows.filter(row => {
    const key = `${row.businessObject.toLowerCase()}|${row.producerProcess}|${row.consumerProcess}`;
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
  return { rows: unique, problems };
}

function deliverablesText(rows) {
  const groups = new Map();
  for (const row of rows) {
    const key = `${row.producerProcess} -> ${row.consumerProcess}`;
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(row.businessObject);
  }
  return [...groups].map(([key, items]) => `Process: ${key}\nLeverabler: ${items.join(", ")}`).join("\n\n");
}

// Per process: what it receives (input) and what it hands over (output).
function renderHandoffSummary() {
  const box = $("handoff-summary");
  box.replaceChildren();
  const { rows, problems } = parseDeliverables($("handoff-contract").value, handoffRegisterTitles);
  $("handoff-contract-problems").textContent = problems.length
    ? `Behöver rättas: ${problems.join(" ")}` : "";
  const processes = new Map();
  const entry = name => {
    if (!processes.has(name)) processes.set(name, { inputs: new Map(), outputs: new Map() });
    return processes.get(name);
  };
  for (const row of rows) {
    const out = entry(row.producerProcess).outputs;
    out.set(row.consumerProcess, [...(out.get(row.consumerProcess) || []), row.businessObject]);
    const inn = entry(row.consumerProcess).inputs;
    inn.set(row.producerProcess, [...(inn.get(row.producerProcess) || []), row.businessObject]);
  }
  if (!processes.size) return;
  const table = document.createElement("table");
  table.className = "summary-table";
  const head = document.createElement("tr");
  for (const title of ["Process", "Input: tar emot", "Output: lämnar över"]) {
    const cell = document.createElement("th");
    cell.textContent = title;
    head.append(cell);
  }
  table.append(head);
  for (const [name, data] of [...processes].sort((left, right) => left[0].localeCompare(right[0]))) {
    const row = document.createElement("tr");
    const cells = [name,
      data.inputs.size ? [...data.inputs].map(([other, items]) => `${items.join(", ")} – från ${other}`).join("\n") : "–",
      data.outputs.size ? [...data.outputs].map(([other, items]) => `${items.join(", ")} – till ${other}`).join("\n") : "–"];
    cells.forEach((text, index) => {
      const cell = document.createElement(index === 0 ? "th" : "td");
      if (index === 0) cell.scope = "row";
      cell.textContent = text;
      row.append(cell);
    });
    table.append(row);
  }
  box.append(table);
}

function restoreHandoffArtifact(text, run) {
  const artifact = JSON.parse(text);
  if (![1, 2, 3].includes(artifact.version) || artifact.projectId !== run.projectId || artifact.runId !== run.id
      || !workflowUuidPattern.test(artifact.targetRepositoryId || "")
      || !artifact.setup || !Array.isArray(artifact.setup.languageIds)
      || artifact.setup.writeScopeRepositoryId !== artifact.targetRepositoryId) {
    throw new Error("Leveransunderlaget hör inte till den här körningen.");
  }
  handoffRepositoryId = artifact.targetRepositoryId;
  // Older runs saved prose; show the structured rows in the new format instead.
  $("handoff-contract").value = /^Process:/m.test(artifact.handoffContract || "")
    ? artifact.handoffContract : deliverablesText(artifact.contractRows || []);
  renderHandoffSummary();
  $("handoff-target-repository").value = handoffRepositoryId;
  $("handoff-language-ids").value = artifact.setup.languageIds.join("\n");
  $("handoff-root-key").value = artifact.setup.documentRootKey;
  $("handoff-root-value").value = artifact.setup.documentRootValue;
  $("handoff-contract-reviewed").checked = (artifact.version === 3 || artifact.version === 2) && artifact.reviewed === true;
  $("handoff-repository-confirmed").checked = artifact.setup.repositoryConfirmed;
  $("handoff-empty-confirmed").checked = artifact.setup.emptyRepositoryConfirmed;
}

// JAIne checks the target itself: that it exists and is empty, and that the write lock sits on it.
let g2CheckedRun = "";

async function runG2Check({ force = false } = {}) {
  const run = activeRun;
  if (!run || run.phase !== "g2" || (!force && g2CheckedRun === `${run.projectId}/${run.id}`)) return;
  g2CheckedRun = `${run.projectId}/${run.id}`;
  const status = $("g2-check-status");
  $("g2-check-run").disabled = true;
  status.textContent = "JAIne kontrollerar målrepositoryt och skrivlåset i 2c8 …";
  try {
    const result = await request(
      `/v1/projects/${encodeURIComponent(run.projectId)}/ims/runs/${encodeURIComponent(run.id)}/g2-check`,
      { method: "POST", body: "{}" });
    if (activeRun?.id !== run.id) return;
    $("g2-repository-confirmed").checked = result.repositoryConfirmed === true;
    $("g2-empty-confirmed").checked = result.emptyRepositoryConfirmed === true;
    $("g2-scope-locked").checked = result.writeScopeLocked === true;
    const lines = [
      `${result.repositoryConfirmed ? "✓" : "✗"} Repositoryt finns i 2c8`,
      `${result.emptyRepositoryConfirmed ? "✓" : "✗"} Repositoryt är tomt`,
      `${result.writeScopeLocked ? "✓" : "✗"} Skrivlåset ligger på repositoryt`
    ];
    status.textContent = lines.join("  ·  ") + (result.problems.length
      ? `\nDet här behöver du göra: ${result.problems.join(" ")}` : "");
    updateG2ApprovalButton();
    if (result.writeScopeLocked) await saveG2Progress();
  } catch (error) {
    g2CheckedRun = "";
    status.textContent = `Kontrollen kunde inte köras: ${error.message}`;
  } finally {
    $("g2-check-run").disabled = false;
  }
}

$("g2-check-run").addEventListener("click", () => runG2Check({ force: true }));

function restoreG2SetupToForm(setup) {
  const current = setup || {};
  $("g2-target-summary").textContent = activeRun?.targetRepositoryId
    ? `Målrepository: ${targetRepositoryName()}. Alla skrivningar i G2 måste stanna inom det här repositoryt.`
    : "Målrepository saknas. Öppna projektstatus igen innan du fortsätter.";
  $("g2-language-ids").value = (current.languageIds || []).join("\n");
  $("g2-root-key").value = current.documentRootKey || "";
  $("g2-root-value").value = current.documentRootValue || "";
  $("g2-repository-confirmed").checked = current.repositoryConfirmed === true;
  $("g2-empty-confirmed").checked = current.emptyRepositoryConfirmed === true;
  $("g2-scope-locked").checked = current.writeScopeLocked === true
    && current.writeScopeRepositoryId === activeRun?.targetRepositoryId;
  $("g2-smoke-symbol").value = current.smokeSymbolId || "";
  $("g2-smoke-link-verified").checked = current.smokeLinkVerified === true;
  $("g2-languages-verified").checked = current.allLanguagesVerified === true;
  $("g2-fixture-removed").checked = current.fixtureRemoved === true;
  updateG2ApprovalButton();
  void g2ShowSetupSummary(current);
  void runG2Check();
}

// Languages and document root in words. The language names come from 2c8; until they arrive, or
// if they cannot be read, the summary says what is known without showing any ID.
const g2LanguageNames = new Map();

async function g2ShowSetupSummary(setup) {
  const run = activeRun;
  const ids = setup?.languageIds || [];
  const root = setup?.documentRootKey && setup?.documentRootValue
    ? ` Dokumentrot: ${setup.documentRootKey} (${setup.documentRootValue}).` : "";
  const show = names => {
    if (activeRun?.id === run?.id) {
      $("g2-setup-summary").textContent = `${names ? `Språk: ${names}.` : "Språken är valda i överlämningen."}${root}`;
    }
  };
  const key = `${run?.targetRepositoryId}/${ids.join(",")}`;
  show(g2LanguageNames.get(key) || "");
  if (!run?.targetRepositoryId || !ids.length || g2LanguageNames.has(key)) return;
  try {
    const read = await request(`/simple/repository-setup?${new URLSearchParams({ repositoryId: run.targetRepositoryId })}`);
    const all = read?.allLanguages || read?.languages || [];
    const names = ids.map(id => all.find(language => language.id === id)?.label).filter(Boolean);
    if (names.length === ids.length) {
      g2LanguageNames.set(key, names.join(" och "));
      show(g2LanguageNames.get(key));
    }
  } catch { /* the summary stays without language names */ }
}

// ---------------------------------------------------------------------------
// Handoff autofill: everything that can be known is filled in from the imported folder,
// the saved G1 cards and what 2c8 itself reports. Only empty fields are filled, so
// nothing a person has typed is overwritten, and the confirmation boxes stay theirs.
// ---------------------------------------------------------------------------
// Turns "Order | Sälja (not a title) | Leverera — BEHÖVER BEKRÄFTAS" style card lines into
// rows whose processes are real register titles. What cannot be matched is listed for a person.
function cleanProcessName(text) {
  return text.replace(/\s+[—–-]\s+BEHÖVER BEKRÄFTAS.*$/i, "").replace(/\s*\(.*$/, "").replace(/\s*BEHÖVER BEKRÄFTAS.*$/i, "").trim();
}

function matchProcessTitle(name, titles) {
  const wanted = cleanProcessName(name).toLowerCase();
  if (!wanted) return null;
  const exact = titles.find(title => title.toLowerCase() === wanted);
  if (exact) return exact;
  const strip = value => value.toLowerCase().replace(/\s+(practice|process|directive|policy)$/, "");
  const loose = titles.filter(title => strip(title) === strip(wanted));
  if (loose.length === 1) return loose[0];
  const starts = titles.filter(title => title.toLowerCase().startsWith(wanted) || wanted.startsWith(strip(title)));
  return starts.length === 1 ? starts[0] : null;
}

function suggestDeliverables(cardRows, titles) {
  const rows = [];
  const unresolved = [];
  for (const line of cardRows) {
    const [object, producer, consumer] = line.split("|").map(part => part.trim());
    const from = matchProcessTitle(producer, titles), to = matchProcessTitle(consumer, titles);
    const objectName = cleanProcessName(object);
    if (!from || !to || from === to || !objectName || /^BEHÖVER BEKRÄFTAS/i.test(object)) {
      unresolved.push(`${cleanProcessName(producer) || "?"} → ${cleanProcessName(consumer) || "?"}`
        + (objectName && !/^BEHÖVER/i.test(object) ? ` (${objectName})` : " (leverabeln är inte namngiven)"));
      continue;
    }
    rows.push({ businessObject: objectName, producerProcess: from, consumerProcess: to });
  }
  return { text: deliverablesText(rows), unresolved: [...new Set(unresolved)] };
}

async function loadHandoffRegister(run) {
  try {
    const artifact = await readRunArtifact(run, "g1", "G1-DESIGN.md");
    const { scope } = parseG1Design(artifact?.text || "", run);
    return Array.isArray(scope.processRegister) ? scope.processRegister.map(item => item.title) : null;
  } catch {
    return null;
  }
}

// Plans and drafts without a saved setup still get a suggestion from the project name.
function suggestedRepositorySetup(draftSetup) {
  if (draftSetup?.repositoryName) return draftSetup;
  return {
    repositoryName: `${activeProject?.definition?.name || "IMS"} IMS`.slice(0, 256),
    primaryLocale: "sv_SE", secondaryLocale: "en_GB"
  };
}

const NEW_REPOSITORY = "__new__";

// A repository JAIne is going to create needs only a name; nothing about it has to be confirmed.
function syncNewRepositoryUi() {
  const isNew = $("handoff-target-repository").value === NEW_REPOSITORY;
  $("handoff-create-box").hidden = !isNew;
}

const knownLocales = [
  ["sv_SE", "Svenska (sv_SE)"], ["en_GB", "Engelska, brittisk (en_GB)"], ["en_US", "Engelska, amerikansk (en_US)"],
  ["nb_NO", "Norska (nb_NO)"], ["da_DK", "Danska (da_DK)"], ["fi_FI", "Finska (fi_FI)"],
  ["de_DE", "Tyska (de_DE)"], ["fr_FR", "Franska (fr_FR)"], ["es_ES", "Spanska (es_ES)"]
];

function fillLocaleSelects() {
  const primary = $("handoff-primary-locale"), secondary = $("handoff-secondary-locale");
  primary.replaceChildren(...knownLocales.map(([code, label]) => new Option(label, code)));
  secondary.replaceChildren(new Option("Inget andra språk", ""), ...knownLocales.map(([code, label]) => new Option(label, code)));
}
fillLocaleSelects();

function handoffLocales() {
  return { primary: $("handoff-primary-locale").value, secondary: $("handoff-secondary-locale").value };
}

// The person chooses languages by name. The IDs 2c8 needs are looked up here, never typed.
// An existing repository already has its languages: they decide the choice shown.
const localeByLanguageName = [
  [/svensk|svenska|swedish/i, "sv_SE"], [/engel|english/i, "en_GB"], [/norsk|norwegian/i, "nb_NO"],
  [/dansk|danish/i, "da_DK"], [/suomi|finsk|finnish/i, "fi_FI"], [/deutsch|tysk|german/i, "de_DE"],
  [/fran[cç]|french|fransk/i, "fr_FR"], [/espa[nñ]|spanish|spansk/i, "es_ES"]
];

function localeOfLanguage(language) {
  const text = `${language.label || ""}`;
  return localeByLanguageName.find(([pattern]) => pattern.test(text))?.[1] || "";
}

async function resolveHandoffLanguages(run, { fromRepository = false } = {}) {
  const repositoryId = $("handoff-target-repository").value;
  const notes = [];
  $("handoff-language-ids").value = "";
  $("handoff-repository-confirmed").checked = false;
  $("handoff-empty-confirmed").checked = false;
  $("handoff-languages-summary").textContent = "";
  if (!repositoryId) return notes;
  if (repositoryId === NEW_REPOSITORY) {
    $("handoff-languages-summary").textContent =
      "Repositoryt skapas med språken ovan. Det första är standardspråk.";
    return notes;
  }
  const read = await request(`/simple/repository-setup?${new URLSearchParams({ repositoryId })}`);
  if (activeRun?.id !== run.id) return notes;
  const all = read.allLanguages || read.languages || [];
  if (fromRepository && all.length) {
    const main = all.find(language => language.default) || all[0];
    const others = all.filter(language => language !== main);
    $("handoff-primary-locale").value = localeOfLanguage(main) || $("handoff-primary-locale").value;
    $("handoff-secondary-locale").value = others.length ? localeOfLanguage(others[0]) : "";
  }
  const { primary, secondary } = handoffLocales();
  const pick = locale => all.find(language => locale && localeOfLanguage(language) === locale);
  // JAIne's own reading of the repository is the confirmation that it exists and is empty.
  $("handoff-repository-confirmed").checked = true;
  $("handoff-empty-confirmed").checked = read.models === 0;
  const chosen = [pick(primary), secondary ? pick(secondary) : null].filter(Boolean);
  const missing = [primary, secondary].filter(locale => locale && !pick(locale));
  if (chosen.length && !missing.length) {
    $("handoff-language-ids").value = chosen.map(language => language.id).join("\n");
    $("handoff-languages-summary").textContent =
      `Modellerna skapas på ${chosen.map(language => language.label).join(" och ")}. Det första är standardspråk.`
      + (fromRepository ? " Språken kommer från repositoryt." : "");
  } else {
    notes.push(all.length
      ? `Repositoryt har inte språket ${missing.join(" och ")}. Välj språk som finns i repositoryt, eller skapa ett nytt repository.`
      : "Repositoryt har inga språk. Skapa ett nytt repository med språken du vill ha.");
  }
  notes.push(read.models === null ? "Antalet modeller i repositoryt kunde inte läsas."
    : read.models === 0 ? "JAIne läste repositoryt. Det har inga modeller."
      : "JAIne läste repositoryt. Det har redan modeller, så det är inte tomt.");
  return notes;
}

function localeLabel(code) {
  return knownLocales.find(([value]) => value === code)?.[1].replace(/\s*\(.*\)$/, "") || code;
}

// The summary the person reads and approves: what JAIne prepared, in names and never in IDs.
// Returns what is still missing; the adjust section opens when something is.
function renderHandoffPrepared() {
  const chosen = $("handoff-target-repository").value;
  const lines = [];
  const missing = [];
  const line = (ok, text, problem) => {
    lines.push(`${ok ? "✓" : "✗"} ${text}`);
    if (!ok && problem) missing.push(problem);
  };
  if (chosen === NEW_REPOSITORY) {
    const name = $("handoff-new-repository-name").value.trim();
    line(Boolean(name), `Målrepository: ${name || "saknar namn"}. JAIne skapar det i 2c8 när du godkänner.`,
      "Målrepositoryt saknar namn; skriv det under Justera själv.");
  } else if (chosen) {
    const name = availableRepositories.find(repo => repo.id === chosen)?.name || "valt repository";
    const ready = $("handoff-repository-confirmed").checked && $("handoff-empty-confirmed").checked;
    line(ready, `Målrepository: ${name}${ready ? ". Det finns och är tomt." : ". JAIne har inte kunnat bekräfta att det är tomt."}`,
      `Repositoryt ${name} har modeller eller kunde inte läsas. Välj ett annat eller skapa ett nytt under Justera själv.`);
  } else {
    line(false, "Inget målrepository är valt.", "Välj målrepository under Justera själv.");
  }
  const { primary, secondary } = handoffLocales();
  const hasLanguages = chosen === NEW_REPOSITORY ? Boolean(primary) : Boolean($("handoff-language-ids").value.trim());
  line(hasLanguages, hasLanguages
    ? `Språk: ${[primary, secondary].filter(Boolean).map(localeLabel).join(" och ")}. Det första är standardspråk.`
    : "Språk: saknas.", "Språken kunde inte avgöras. Välj språk under Justera själv.");
  const key = $("handoff-root-key").value.trim(), value = $("handoff-root-value").value.trim();
  line(Boolean(key && value), key && value ? `Dokumentrot: ${key} (${value})` : "Dokumentrot: saknas.",
    "Dokumentroten saknas. Fyll i den under Justera själv.");
  const { rows, problems } = parseDeliverables($("handoff-contract").value, handoffRegisterTitles);
  const processes = new Set(rows.flatMap(row => [row.producerProcess, row.consumerProcess]));
  line(!problems.length, rows.length
    ? `Leveranser: ${rows.length} mellan ${processes.size} processer.`
    : "Leveranser: inga överlämningar mellan processerna.", "Leveranserna behöver rättas under Justera själv.");
  $("handoff-prepared").textContent = lines.join("\n");
  $("handoff-summary-heading").hidden = rows.length === 0;
  return missing;
}

async function handoffAutofill() {
  const run = activeRun;
  if (!run || run.phase !== "handoff") return;
  const notes = [];
  busy("handoff-auto-status", "Läser processkorten och 2c8 och förbereder överlämningen …");
  let failed = "";
  try {
    const [draftArtifact, cardsArtifact] = await Promise.all([
      readArtifact(run.projectId, `G1-DRAFT-${run.id}.json`),
      readArtifact(run.projectId, g1CardsName(run.id))
    ]);
    if (activeRun?.id !== run.id) return;
    const draft = draftArtifact ? JSON.parse(draftArtifact.text) : null;
    const setup = { ...suggestedRepositorySetup(draft?.setup) };
    // The name agreed with the business in G0 beats anything JAIne derived from the folder.
    try {
      const state = await readRunArtifact(run, "g0", "STATE.md");
      const agreed = state ? splitG0State(state.text).targetRepository.trim() : "";
      if (agreed) setup.repositoryName = agreed;
    } catch { /* the folder-derived suggestion stays */ }
    if (activeRun?.id !== run.id) return;
    if (!$("handoff-primary-locale").value) $("handoff-primary-locale").value = setup.primaryLocale;
    if (!$("handoff-secondary-locale").value && setup.secondaryLocale) $("handoff-secondary-locale").value = setup.secondaryLocale;
    handoffRegisterTitles = await loadHandoffRegister(run);
    if (activeRun?.id !== run.id) return;
    renderHandoffSummary();
    if (cardsArtifact && !$("handoff-contract").value.trim()) {
      const cardRows = g1HandoffRows(JSON.parse(cardsArtifact.text));
      // Without a readable register, nothing can be matched, so nothing is guessed.
      const suggestion = handoffRegisterTitles
        ? suggestDeliverables(cardRows, handoffRegisterTitles)
        : { text: "", unresolved: cardRows.map(row => row.replaceAll("|", "→")) };
      $("handoff-contract").value = suggestion.text;
      // Handovers the cards name but the register does not contain are the model's guesses at
      // neighbouring processes, not something to fix, so they are not listed.
      $("handoff-suggestion-note").textContent = "";
      renderHandoffSummary();
    }
    if (draft?.setup) {
      if (!$("handoff-root-key").value) $("handoff-root-key").value = setup.documentRootKey || "";
      if (!$("handoff-root-value").value) $("handoff-root-value").value = setup.documentRootValue || "";
    }
    $("handoff-root-details").open = !($("handoff-root-key").value && $("handoff-root-value").value);
    if (!$("handoff-target-repository").value) {
      const wanted = setup.repositoryName.trim().toLowerCase();
      const found = availableRepositories.find(repo => repo.name.trim().toLowerCase() === wanted);
      if (found) {
        $("handoff-target-repository").value = found.id;
        handoffRepositoryId = found.id;
        notes.push(`Repositoryt "${found.name}" valdes automatiskt.`);
      } else {
        // Nothing matches: JAIne creates it on save. The only question is the name.
        $("handoff-target-repository").value = NEW_REPOSITORY;
        handoffRepositoryId = "";
        if (!$("handoff-new-repository-name").value) $("handoff-new-repository-name").value = setup.repositoryName;
        notes.push(`Repositoryt "${setup.repositoryName}" finns inte i 2c8. JAIne skapar det när du sparar. Ändra namnet om det inte stämmer.`);
      }
    }
    syncNewRepositoryUi();
    notes.push(...await resolveHandoffLanguages(run, { fromRepository: true }));
  } catch (error) {
    failed = error.message;
    notes.push(`JAIne kunde inte läsa språken från 2c8 (${error.message}). Försök igen, eller kontrollera anslutningen i inställningarna.`);
  }
  if (activeRun?.id !== run.id) return;
  $("handoff-autofill-status").textContent = notes.join(" ");
  const missing = renderHandoffPrepared();
  $("handoff-adjust").open = missing.length > 0;
  finished("handoff-auto-status", failed
    ? `Överlämningen kunde inte förberedas: ${failed}. Kontrollera anslutningen och försök igen.`
    : missing.length
      ? `Överlämningen kunde inte förberedas helt: ${missing.join(" ")}`
      : "Överlämningen är förberedd. Läs sammanfattningen och godkänn.");
}

for (const id of ["handoff-primary-locale", "handoff-secondary-locale"]) {
  $(id).addEventListener("change", async () => {
    const run = activeRun;
    if (!run || run.phase !== "handoff") return;
    try {
      $("handoff-autofill-status").textContent = (await resolveHandoffLanguages(run)).join(" ");
    } catch (error) {
      $("handoff-autofill-status").textContent = `JAIne kunde inte läsa språken från 2c8 (${error.message}).`;
    }
    renderHandoffPrepared();
  });
}

for (const id of ["handoff-root-key", "handoff-root-value", "handoff-new-repository-name"]) {
  $(id).addEventListener("input", renderHandoffPrepared);
}

async function ensureG2Repositories({ autofill = true } = {}) {
  const select = $("handoff-target-repository");
  const status = $("handoff-repository-status");
  const generation = ++g2RepositoryLoadGeneration;
  const selected = handoffRepositoryId || select.value;
  $("handoff-retry-repositories").hidden = true;
  status.textContent = "Hämtar målrepositoryn från 2c8 …";
  select.disabled = true;
  try {
    const data = await request("/simple/repositories");
    if (generation !== g2RepositoryLoadGeneration) return;
    if (!Array.isArray(data.repositories)) throw new Error("Ogiltigt repositorysvar från 2c8.");
    availableRepositories = data.repositories.filter(repo =>
      typeof repo.id === "string" && workflowUuidPattern.test(repo.id)
      && typeof repo.name === "string" && repo.name.trim());
    repositoriesLoaded = true;
    select.replaceChildren(new Option("+ Skapa nytt repository", NEW_REPOSITORY));
    for (const repo of availableRepositories) select.add(new Option(repo.name, repo.id));
    const chosen = availableRepositories.some(repo => repo.id === selected) || selected === NEW_REPOSITORY ? selected : "";
    select.value = chosen;
    handoffRepositoryId = chosen === NEW_REPOSITORY ? "" : chosen;
    status.textContent = availableRepositories.length
      ? `${availableRepositories.length} repositoryn hämtade. Du kan också skapa ett nytt.`
      : "Det finns inga repositoryn i 2c8 än. JAIne skapar ett åt dig.";
    select.disabled = false;
    if (autofill) void handoffAutofill();
  } catch (error) {
    if (generation !== g2RepositoryLoadGeneration) return;
    availableRepositories = [];
    repositoriesLoaded = false;
    handoffRepositoryId = "";
    select.replaceChildren(new Option("Målrepository kunde inte hämtas", ""));
    status.textContent = `Målrepositoryn kunde inte hämtas: ${error.message}`;
    $("handoff-retry-repositories").hidden = false;
    select.disabled = false;
  }
}

function g2FormIsComplete() {
  if (activeRun?.phase !== "g2" || !activeRun.targetRepositoryId) return false;
  try {
    const setup = readG2SetupFromForm(activeRun.targetRepositoryId);
    return setup.repositoryConfirmed && setup.emptyRepositoryConfirmed && setup.writeScopeLocked
      && setup.smokeSymbolId && setup.smokeLinkVerified && setup.allLanguagesVerified
      && setup.fixtureRemoved;
  } catch {
    return false;
  }
}

function updateG2ApprovalButton() {
  const readOnly = Boolean(activeRun && (activeRun.id !== projectRuns[0]?.id
    || ["blocked", "complete"].includes(activeRun.status)));
  $("g2-approve").disabled = readOnly || !g2FormIsComplete();
}

function readPilotEvidenceFromForm() {
  const pilotArea = $("pilot-area").value.trim();
  if (!pilotArea || new TextEncoder().encode(pilotArea).length > 160
      || /[\u0000-\u001f\u007f-\u009f]/.test(pilotArea)) {
    throw new Error("Ange ett pilotområde på högst 160 UTF-8-byte utan kontrolltecken.");
  }
  const designRef = activeRun?.gateEvidence?.filter(item =>
    item.gate === "g1" && item.artifactName === "G1-DESIGN.md").at(-1);
  if (!pilotDesignScope || pilotDesignScopeKey !== `${activeRun?.projectId}/${activeRun?.id}/${designRef?.artifactRevision || ""}`
      || pilotArea !== pilotDesignScope.pilotArea) {
    throw new Error("Läs den godkända G1-designen och använd dess pilotområde.");
  }
  const handoffRef = activeRun.gateEvidence.filter(item => item.gate === "handoff").at(-1);
  if (!pilotHandoff || pilotHandoffKey !== `${activeRun.projectId}/${activeRun.id}/${handoffRef?.artifactRevision || ""}`) {
    throw new Error("Läs det revisionsbundna handoff-kontraktet innan piloten fortsätter.");
  }
  const autoNow = currentPilotAuto();
  if (autoNow && activeRun.status === "in_progress") {
    $("pilot-detail-ids").value = autoNow.detailModelIds.join("\n");
    $("pilot-overview-id").value = autoNow.overviewModelId || "";
  }
  const detailModelIds = $("pilot-detail-ids").value.split(/[\s,;]+/).filter(Boolean);
  if (detailModelIds.length > 32
      || detailModelIds.some(id => !workflowUuidPattern.test(id))
      || new Set(detailModelIds).size !== detailModelIds.length) {
    throw new Error("Ange högst 32 olika ID för detaljmodellerna.");
  }
  const overviewValue = $("pilot-overview-id").value.trim();
  if (overviewValue && (!workflowUuidPattern.test(overviewValue)
      || detailModelIds.includes(overviewValue))) {
    throw new Error("Översiktsmodellens ID måste vara giltigt och får inte vara samma som något detaljmodell-ID.");
  }
  const reviewNotes = $("pilot-review-notes").value.trim();
  if (new TextEncoder().encode(reviewNotes).length > 16_384) {
    throw new Error("Beslutsnoteringarna överskrider gränsen på 16 KiB.");
  }
  const auto = currentPilotAuto();
  const modelReviews = auto ? auto.modelReviews
    : ["waiting_for_user", "needs_correction"].includes(activeRun.status)
    ? activeRun.pilotEvidence?.modelReviews || []
    : readPilotModelChecks("review", "review_process_model", [...detailModelIds, ...(overviewValue ? [overviewValue] : [])]);
  const modelBreakdowns = auto ? auto.modelBreakdowns
    : ["waiting_for_user", "needs_correction"].includes(activeRun.status)
    ? activeRun.pilotEvidence?.modelBreakdowns || []
    : readPilotModelChecks("breakdown", "get_breakdowns", detailModelIds);
  const checks = auto ? auto.checks
    : ["waiting_for_user", "needs_correction"].includes(activeRun.status)
    ? activeRun.pilotEvidence?.checks || []
    : readPilotChecks();
  return {
    pilotArea,
    detailModelIds,
    overviewModelId: overviewValue || null,
    ...(modelReviews.length ? { modelReviews } : {}),
    ...(modelBreakdowns.length ? { modelBreakdowns } : {}),
    ...(checks.length ? { checks } : {}),
    modelsReviewed: $("pilot-models-reviewed").checked,
    findingsResolved: $("pilot-findings-resolved").checked,
    breakdownsLinked: $("pilot-breakdowns-linked").checked,
    translationsVerified: $("pilot-translations-verified").checked,
    documentsVerified: $("pilot-documents-verified").checked,
    handoffsVerified: $("pilot-handoffs-verified").checked,
    clientReviewed: $("pilot-client-reviewed").checked,
    sourceFidelityReviewed: $("pilot-source-fidelity-reviewed").checked,
    reviewNotes
  };
}

function pilotEvidenceReadyForReview(evidence) {
  return evidence.detailModelIds.length > 0
    && ((evidence.detailModelIds.length === 1 && evidence.overviewModelId === null)
      || (evidence.detailModelIds.length > 1 && evidence.overviewModelId !== null))
    && (evidence.modelReviews || []).length === evidence.detailModelIds.length + (evidence.overviewModelId ? 1 : 0)
    && (evidence.modelBreakdowns || []).length === evidence.detailModelIds.length
    && (evidence.checks || []).length === 2 + translationLanguageIds(activeRun?.g2Setup).length
    && evidence.modelsReviewed && evidence.findingsResolved && evidence.breakdownsLinked
    && evidence.translationsVerified && evidence.documentsVerified && evidence.handoffsVerified;
}

function pilotEvidenceComplete(evidence) {
  return pilotEvidenceReadyForReview(evidence)
    && evidence.clientReviewed && evidence.sourceFidelityReviewed;
}

function restorePilotEvidenceToForm(evidence, status) {
  const current = evidence || {};
  const rejected = activeRun?.decisions.filter(item => item.gate === "g3").at(-1)?.outcome === "rejected";
  const resumed = status === "in_progress" && rejected;
  $("pilot-target-summary").textContent = activeRun?.targetRepositoryId
    ? `Målrepository: ${targetRepositoryName()}. Alla ändringar i piloten ska stanna inom det här repositoryt.`
    : "Målrepository saknas. Läs om projektet innan du fortsätter.";
  $("pilot-saved-area").textContent = current.pilotArea
    ? `Sparat pilotområde: ${current.pilotArea}.`
    : "Ingen pilotprocess eller något pilotområde har sparats ännu.";
  $("pilot-area").value = current.pilotArea || "";
  $("pilot-detail-ids").value = (current.detailModelIds || []).join("\n");
  $("pilot-overview-id").value = current.overviewModelId || "";
  renderPilotModelReviews();
  renderPilotChecks();
  $("pilot-models-reviewed").checked = current.modelsReviewed === true;
  $("pilot-findings-resolved").checked = current.findingsResolved === true;
  $("pilot-breakdowns-linked").checked = current.breakdownsLinked === true;
  $("pilot-translations-verified").checked = current.translationsVerified === true;
  $("pilot-documents-verified").checked = current.documentsVerified === true;
  $("pilot-handoffs-verified").checked = current.handoffsVerified === true;
  $("pilot-client-reviewed").checked = !resumed && current.clientReviewed === true;
  $("pilot-source-fidelity-reviewed").checked = !resumed && current.sourceFidelityReviewed === true;
  $("pilot-review-notes").value = resumed ? "" : current.reviewNotes || "";
  $("pilot-review-summary").textContent =
    `Pilot: ${current.pilotArea || "område saknas"} · ${(current.detailModelIds || []).length} detaljmodeller` +
    `${current.overviewModelId ? " och en översiktsmodell" : ""}.`;
  renderPilotReviewEvidence(evidence);
  $("pilot-correction-notes").textContent = current.reviewNotes || "Verksamheten har begärt korrigering.";
  $("pilot-corrections-confirmed").checked = false;
  updatePilotButtons();
}

function renderPilotModelReviews() {
  const key = `${activeRun.projectId}/${activeRun.id}`;
  const details = [...new Set($("pilot-detail-ids").value.split(/[\s,;]+/)
    .filter(id => workflowUuidPattern.test(id)))].slice(0, 32);
  const ids = [...new Set([...details, $("pilot-overview-id").value.trim()]
    .filter(id => workflowUuidPattern.test(id)))];
  const fields = [...ids.map(id => ["review", id]), ...details.map(id => ["breakdown", id])];
  if (key === pilotReviewRunKey && JSON.stringify(fields) === JSON.stringify(pilotReviewFields)) return;
  if (key === pilotReviewRunKey) {
    for (const [kind, id] of pilotReviewFields) {
      const field = `pilot-${kind}-${id}`;
      pilotReviewDrafts.set(field, {
        passed: $(`${field}-passed`).checked,
        result: $(`${field}-result`).value,
        exception: $(`${field}-exception`).value
      });
    }
  } else {
    pilotReviewDrafts = new Map();
  }
  pilotReviewRunKey = key;
  pilotReviewFields = fields;
  const container = $("pilot-model-reviews");
  container.replaceChildren();
  for (const [kind, id] of fields) {
    const field = `pilot-${kind}-${id}`;
    const savedItems = kind === "review" ? activeRun.pilotEvidence?.modelReviews
      : activeRun.pilotEvidence?.modelBreakdowns;
    const saved = pilotReviewDrafts.get(field) || savedItems?.find(item => item.modelId === id)?.check || {};
    const fieldset = document.createElement("fieldset");
    const legend = document.createElement("legend");
    legend.textContent = `${kind === "review" ? "Modellgranskning" : "Breakdown"} · ${id}`;
    const label = document.createElement("label");
    label.className = "review-check";
    const passed = document.createElement("input");
    passed.type = "checkbox";
    passed.id = `${field}-passed`;
    passed.checked = saved.passed === true;
    const text = document.createElement("span");
    text.textContent = "Kontrollen godkänd";
    label.append(passed, text);
    const resultLabel = document.createElement("label");
    resultLabel.textContent = "Granskningsanteckning om resultatet";
    resultLabel.setAttribute("for", `${field}-result`);
    const result = document.createElement("textarea");
    result.id = `${field}-result`;
    result.value = saved.result || "";
    const exceptionLabel = document.createElement("label");
    exceptionLabel.textContent = "Undantag om kontrollen misslyckades";
    exceptionLabel.setAttribute("for", `${field}-exception`);
    const exception = document.createElement("textarea");
    exception.id = `${field}-exception`;
    exception.value = saved.exception || "";
    fieldset.append(legend, label, resultLabel, result, exceptionLabel, exception);
    container.append(fieldset);
  }
}

function renderPilotChecks() {
  const container = $("pilot-checks");
  const previousKey = container.dataset.checkFieldsKey;
  const checks = ensureLanguageCheckFields("pilot", pilotChecks, "pilot-checks");
  if (container.dataset.checkFieldsKey !== previousKey) {
    restoreToolChecks("pilot", checks, activeRun.pilotEvidence?.checks || []);
  }
}

function pilotReviewResults(evidence) {
  if (!evidence || workflowToolEventsRunId !== activeRun?.id
      || workflowToolEventsProjectId !== activeRun?.projectId || workflowToolEventsError) return null;
  const reviews = evidence.modelReviews || [];
  if (reviews.length !== evidence.detailModelIds.length + (evidence.overviewModelId ? 1 : 0)) return null;
  const breakdowns = evidence.modelBreakdowns || [];
  const checks = evidence.checks || [];
  if (breakdowns.length !== evidence.detailModelIds.length
      || checks.length !== 2 + translationLanguageIds(activeRun.g2Setup).length) return null;
  const resolve = (check, modelId = null) => {
    const event = workflowToolEvents.find(item => item.storageOrigin === "server"
      && item.phase === "pilot" && item.tool === check.tool
      && (!modelId || item.requestedModelId === modelId)
      && (check.tool !== "list_untranslated_symbols" || item.requestedLanguageId === check.languageId && translationCompareMatches(item, activeRun?.g2Setup))
      && item.eventId === check.eventId
      && item.result != null);
    return event ? { ...check, toolOutcome: event.outcome, toolResult: event.result } : null;
  };
  const modelReviews = reviews.map(item => ({ modelId: item.modelId, check: resolve(item.check, item.modelId) }));
  const modelBreakdowns = breakdowns.map(item => ({ modelId: item.modelId, check: resolve(item.check, item.modelId) }));
  const resolvedChecks = checks.map(check => resolve(check));
  return modelReviews.every(item => item.check) && modelBreakdowns.every(item => item.check)
    && resolvedChecks.every(Boolean) ? { modelReviews, modelBreakdowns, checks: resolvedChecks } : null;
}

function renderPilotReviewEvidence(evidence) {
  const results = pilotReviewResults(evidence);
  $("pilot-review-evidence").textContent = evidence
    ? JSON.stringify({ ...evidence, ...(results || { toolResults: "Verktygsresultaten kunde inte läsas." }) }, null, 2)
    : "";
}

function readScopedWorkflowCheck(phase, field, tool, modelId = null, languageId = null) {
  const passed = $(`${field}-passed`)?.checked === true;
  const result = $(`${field}-result`)?.value.trim() || "";
  const exception = $(`${field}-exception`)?.value.trim() || "";
  if (!passed && !result && !exception) return [];
  if (!result || utf8Length(result) > 8192 || utf8Length(exception) > 4096
      || /[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f-\u009f]/.test(result + exception)
      || (passed && exception) || (!passed && !exception)) {
    throw new Error(`Ange resultat och, vid behov, ett motiverat undantag för ${tool}${modelId ? ` · ${modelId}` : ""}.`);
  }
  const event = workflowToolEventsRunId === activeRun.id
    && workflowToolEventsProjectId === activeRun.projectId && !workflowToolEventsError
    ? workflowToolEvents.filter(item => item.storageOrigin === "server" && item.phase === phase
      && item.tool === tool && (!modelId || item.requestedModelId === modelId)
      && (!languageId || (item.requestedLanguageId === languageId && translationCompareMatches(item, activeRun?.g2Setup)))
      && !item.eventKind && item.result != null).at(-1)
    : null;
  if (!event || !["succeeded", "failed"].includes(event.outcome)
      || (passed && event.outcome !== "succeeded")) {
    throw new Error(`Kör ${tool}${modelId ? ` för modell ${modelId}` : ""} och granska resultatet.`);
  }
  if (passed && ["verify_document_links", "list_untranslated_symbols"].includes(tool)
      && event.checkScopeComplete !== true) {
    throw new Error(`${tool} måste köras utan avgränsande filter för att godkännas.`);
  }
  return [{ tool, passed, result, exception: exception || null, eventId: event.eventId,
    ...(languageId ? { languageId } : {}) }];
}

function readPilotModelChecks(kind, tool, modelIds) {
  return modelIds.flatMap(modelId => readScopedWorkflowCheck("pilot", `pilot-${kind}-${modelId}`, tool, modelId)
    .map(check => ({ modelId, check })));
}

function readPilotChecks() {
  return checksForLanguages(pilotChecks).flatMap(([tool, , languageId]) =>
    readScopedWorkflowCheck("pilot", `pilot-${tool}${languageId ? `-${languageId}` : ""}`, tool, null, languageId));
}

async function loadPilotDesign(run) {
  const generation = pilotDesignLoadGeneration;
  const isCurrent = () => generation === pilotDesignLoadGeneration
    && activeRun?.id === run.id && activeRun.projectId === run.projectId
    && activeRun.phase === "pilot";
  const evidence = run.gateEvidence.filter(item =>
    item.gate === "g1" && item.artifactName === "G1-DESIGN.md").at(-1);
  const key = `${run.projectId}/${run.id}/${evidence?.artifactRevision || ""}`;
  if (pilotDesignScopeKey !== key) {
    pilotDesignScope = null;
    pilotDesignScopeKey = key;
    $("pilot-area").value = "";
  }
  $("pilot-design").textContent = "";
  $("pilot-design-retry").hidden = true;
  if (!evidence) {
    $("pilot-design-status").textContent = "Körningen saknar en G1-designrevision.";
    return;
  }
  $("pilot-design-status").textContent = "Hämtar körningens G1-design …";
  try {
    const artifact = await readRunArtifact(run, "g1", "G1-DESIGN.md");
    if (!isCurrent()) return;
    if (!artifact || typeof artifact.text !== "string") {
      throw new Error("Ogiltigt designunderlag från agenten.");
    }
    const decision = (run.decisions || []).filter(item => item.gate === "g1").at(-1);
    const bound = decision?.actor === "business_specialist" && decision.outcome === "accepted"
      && decision.artifactRevision === evidence.artifactRevision;
    if (!bound) throw new Error("G1-beslutet är inte knutet till designrevisionen; ny G1-granskning krävs.");
    const design = parseG1Design(artifact.text, run);
    pilotDesignScope = design.scope;
    $("pilot-area").value = design.scope.pilotArea;
    $("pilot-saved-area").textContent =
      `Godkänt pilotområde: ${design.scope.pilotArea}. Pilotprocess: ${design.scope.pilotProcess}.`;
    $("pilot-design").textContent = design.narrative;
    $("pilot-design-status").textContent = `Godkänd G1-designrevision: ${evidence.artifactRevision}.`;
    updatePilotButtons();
  } catch (error) {
    if (!isCurrent()) return;
    pilotDesignScope = null;
    updatePilotButtons();
    $("pilot-design-status").textContent = `Kunde inte läsa körningens G1-design: ${error.message}`;
    $("pilot-design-retry").hidden = false;
  }
}

function g1AreaList(value) {
  const areas = value.split(/\r?\n/).map(area => area.trim()).filter(Boolean);
  if (!areas.length || areas.length > 32
      || areas.some(area => utf8Length(area) > 160 || /[\u0000-\u001f\u007f-\u009f]/.test(area))
      || new Set(areas).size !== areas.length) {
    throw new Error("Ange 1–32 unika områdesnamn på högst 160 UTF-8-byte utan kontrolltecken.");
  }
  return areas;
}

function g1ProcessRegister(value) {
  return value.split(/\r?\n/).filter(line => line.trim()).map(line => {
    const parts = line.split("|").map(part => part.trim());
    if (parts.length !== 2) throw new Error("Ange varje process som titel | käll-ID.");
    return { title: parts[0], sourceId: parts[1] };
  });
}

async function loadPilotHandoff(run) {
  const generation = pilotHandoffLoadGeneration;
  const isCurrent = () => generation === pilotHandoffLoadGeneration
    && activeRun?.id === run.id && activeRun.projectId === run.projectId && activeRun.phase === "pilot";
  const ref = run.gateEvidence.filter(item => item.gate === "handoff").at(-1);
  const key = `${run.projectId}/${run.id}/${ref?.artifactRevision || ""}`;
  if (pilotHandoffKey !== key) {
    pilotHandoffKey = key;
    pilotHandoff = null;
  }
  $("pilot-handoff").textContent = "";
  $("pilot-handoff-retry").hidden = true;
  $("pilot-handoff-status").textContent = "Hämtar granskat handoff-kontrakt …";
  try {
    if (!ref) throw new Error("Körningen saknar revisionsbundet handoff; starta om vid handoff.");
    const saved = await readRunArtifact(run, "handoff", ref.artifactName);
    if (!isCurrent()) return;
    const artifact = JSON.parse(saved?.text || "");
    const designRef = run.gateEvidence.filter(item => item.gate === "g1"
      && item.artifactName === "G1-DESIGN.md").at(-1);
    if (![2, 3].includes(artifact.version) || artifact.projectId !== run.projectId
        || (artifact.runId !== run.id && !(run.inheritedRunIds || []).includes(artifact.runId))
        || ref.artifactName !== `HANDOFF-${artifact.runId}.json`
        || artifact.targetRepositoryId !== run.targetRepositoryId || artifact.reviewed !== true
        || artifact.g1DesignRevision !== designRef?.artifactRevision
        || typeof artifact.handoffContract !== "string" || utf8Length(artifact.handoffContract.trim()) < 20) {
      throw new Error("Handoff-kontraktet matchar inte körningens godkända design och målrepository.");
    }
    pilotHandoff = artifact;
    $("pilot-handoff").textContent = artifact.handoffContract;
    $("pilot-handoff-status").textContent = `Granskat handoff, revision ${ref.artifactRevision}.`;
    updatePilotButtons();
  } catch (error) {
    if (!isCurrent()) return;
    pilotHandoff = null;
    $("pilot-handoff-status").textContent = `Kunde inte läsa handoff: ${error.message}`;
    $("pilot-handoff-retry").hidden = false;
    updatePilotButtons();
  }
}

$("pilot-handoff-retry").addEventListener("click", () => {
  if (activeRun?.phase === "pilot") {
    pilotHandoffLoadGeneration += 1;
    void loadPilotHandoff(activeRun);
  }
});

function parseG1Design(text, run) {
  const prefix = "<!-- IMS-G1-SCOPE\n";
  if (!text.startsWith(prefix)) throw new Error("G1 saknar strukturerat scope; starta en ny körning vid G1 och granska designen igen.");
  const end = text.indexOf("\n-->\n", prefix.length);
  if (end < 0) throw new Error("G1-designens scope är ogiltigt.");
  const scope = JSON.parse(text.slice(prefix.length, end));
  const narrative = text.slice(end + 5);
  const areas = g1AreaList(Array.isArray(scope.plannedAreas) ? scope.plannedAreas.join("\n") : "");
  const validName = value => typeof value === "string" && value.trim() === value && value.length > 0
    && utf8Length(value) <= 160 && !/[\u0000-\u001f\u007f-\u009f]/.test(value);
  const register = scope.processRegister;
  const validRegister = scope.version === 1 ? register === undefined || (Array.isArray(register) && !register.length)
    : scope.version === 2 && Array.isArray(register) && register.length > 0 && register.length <= 256
      && register.every(item => item && validName(item.title) && typeof item.sourceId === "string"
        && (!run || [run.plan, ...run.sourceBaseline].some(source => source.sourceId === item.sourceId)))
      && new Set(register.map(item => item.title.toLowerCase())).size === register.length
      && register.some(item => item.title === scope.pilotProcess);
  if (!validRegister || !validName(scope.pilotArea) || !validName(scope.pilotProcess)
      || !areas.includes(scope.pilotArea) || areas.length !== scope.plannedAreas.length
      || areas.some((area, index) => area !== scope.plannedAreas[index])
      || utf8Length(narrative.trim()) < 40
      || (run && (scope.projectId !== run.projectId
        || (scope.runId !== run.id && !(run.inheritedRunIds || []).includes(scope.runId))))) {
    throw new Error("G1-designens scope hör inte till körningen eller är ofullständigt.");
  }
  return { scope, narrative };
}

async function loadQ4Register(run) {
  const ref = run.gateEvidence.filter(item => item.gate === "g1" && item.artifactName === "G1-DESIGN.md").at(-1);
  const key = `${run.projectId}/${run.id}/${ref?.artifactRevision || ""}`;
  if (q4RegisterKey === key && (q4RegisterLoading || q4Register)) return;
  q4RegisterKey = key;
  q4Register = null;
  q4RegisterLoading = true;
  const generation = ++q4RegisterGeneration;
  $("q4-process-register").textContent = "Hämtar processregistret …";
  $("q4-process-register-retry").hidden = true;
  const isCurrent = () => q4RegisterGeneration === generation && q4RegisterKey === key && activeRun?.id === run.id
    && activeRun.projectId === run.projectId && activeRun.phase === "q4_q5";
  try {
    const decision = (run.decisions || []).filter(item => item.gate === "g1").at(-1);
    if (!ref || decision?.actor !== "business_specialist" || decision.outcome !== "accepted"
        || decision.artifactRevision !== ref.artifactRevision) {
      throw new Error("G1-beslutet saknar en godkänd designrevision.");
    }
    const artifact = await readRunArtifact(run, "g1", "G1-DESIGN.md");
    const { scope } = parseG1Design(artifact?.text || "", run);
    if (scope.version !== 2) throw new Error("Äldre G1-design saknar processregister. Starta en ny körning från G1.");
    if (!isCurrent()) return;
    q4Register = scope.processRegister;
    $("q4-process-register").textContent = q4Register.map(item => `${item.title} — ${sourceName(item.sourceId)}`).join("\n");
  } catch (error) {
    if (!isCurrent()) return;
    $("q4-process-register").textContent = `Kunde inte läsa processregistret: ${error.message}`;
    $("q4-process-register-retry").hidden = false;
  } finally {
    if (q4RegisterGeneration === generation) q4RegisterLoading = false;
  }
}

$("q4-process-register-retry").addEventListener("click", () => {
  q4RegisterKey = "";
  if (activeRun?.phase === "q4_q5") void loadQ4Register(activeRun);
});

async function loadExpansionDesign(run) {
  const ref = run.gateEvidence.filter(item => item.gate === "g1" && item.artifactName === "G1-DESIGN.md").at(-1);
  const key = `${run.projectId}/${run.id}/${ref?.artifactRevision || ""}`;
  if (expansionDesignKey === key && (expansionDesignLoading || expansionDesignScope)) return;
  expansionDesignKey = key;
  expansionDesignScope = null;
  expansionDesignLoading = true;
  $("expansion-design-retry").hidden = true;
  try {
    const decision = (run.decisions || []).filter(item => item.gate === "g1").at(-1);
    if (!ref || decision?.actor !== "business_specialist" || decision.outcome !== "accepted"
        || decision.artifactRevision !== ref.artifactRevision) {
      throw new Error("G1-beslutet saknar en godkänd designrevision.");
    }
    const artifact = await readRunArtifact(run, "g1", "G1-DESIGN.md");
    const design = parseG1Design(artifact?.text || "", run);
    if (expansionDesignKey !== key || activeRun?.id !== run.id || activeRun.projectId !== run.projectId
        || activeRun.phase !== "expansion") return;
    if (expansionEvidence && JSON.stringify(expansionEvidence.plannedAreas) !== JSON.stringify(design.scope.plannedAreas)) {
      throw new Error("Sparad områdesplan avviker från godkänd G1-design.");
    }
    expansionDesignScope = design.scope;
    renderExpansionEvidence();
    updatePostWorkflowButtons();
  } catch (error) {
    if (expansionDesignKey !== key || activeRun?.id !== run.id || activeRun.projectId !== run.projectId) return;
    $("expansion-status").textContent = `G1-designen kunde inte läsas: ${error.message}`;
    $("expansion-design-retry").hidden = false;
  } finally {
    if (expansionDesignKey === key) expansionDesignLoading = false;
  }
}

$("expansion-design-retry").addEventListener("click", () => {
  expansionDesignKey = "";
  if (activeRun?.phase === "expansion") void loadExpansionDesign(activeRun);
});

$("pilot-design-retry").addEventListener("click", () => {
  if (activeRun?.phase === "pilot") {
    pilotDesignLoadGeneration += 1;
    void loadPilotDesign(activeRun);
  }
});

function renderToolCheckFields(prefix, checks, containerId) {
  const container = $(containerId);
  container.replaceChildren();
  for (const [tool, labelText, languageId] of checks) {
    const fieldId = `${prefix}-${tool}${languageId ? `-${languageId}` : ""}`;
    const fieldset = document.createElement("fieldset");
    const legend = document.createElement("legend");
    legend.textContent = labelText;
    const passedLabel = document.createElement("label");
    passedLabel.className = "review-check";
    const passed = document.createElement("input");
    passed.type = "checkbox";
    passed.id = `${fieldId}-passed`;
    const passedText = document.createElement("span");
    passedText.textContent = "Kontrollen godkänd";
    passedLabel.append(passed, passedText);
    const resultLabel = document.createElement("label");
    resultLabel.textContent = "Granskningsanteckning om resultatet";
    resultLabel.setAttribute("for", `${fieldId}-result`);
    const result = document.createElement("textarea");
    result.id = `${fieldId}-result`;
    result.rows = 2;
    const exceptionLabel = document.createElement("label");
    exceptionLabel.textContent = "Undantag om kontrollen misslyckades";
    exceptionLabel.setAttribute("for", `${fieldId}-exception`);
    const exception = document.createElement("textarea");
    exception.id = `${fieldId}-exception`;
    exception.rows = 2;
    fieldset.append(legend, passedLabel, resultLabel, result, exceptionLabel, exception);
    container.append(fieldset);
  }
}

renderToolCheckFields("l0", l0Checks, "l0-checks");

function checksForLanguages(checks) {
  return checks.flatMap(([tool, label]) => tool === "list_untranslated_symbols"
    ? translationLanguageIds(activeRun?.g2Setup).map(id => [tool, `${label} · ${id}`, id])
    : [[tool, label]]);
}

function ensureLanguageCheckFields(prefix, checks, containerId) {
  const expanded = checksForLanguages(checks);
  const key = `${activeRun?.projectId || ""}:${activeRun?.id || ""}:${JSON.stringify(expanded)}`;
  const container = $(containerId);
  if (container.dataset.checkFieldsKey !== key) {
    renderToolCheckFields(prefix, expanded, containerId);
    container.dataset.checkFieldsKey = key;
  }
  return expanded;
}

function utf8Length(text) {
  return new TextEncoder().encode(text).length;
}

function parseModelIds(value, label) {
  const ids = value.split(/[\s,;]+/).filter(Boolean);
  if (!ids.length || ids.length > 32 || ids.some(id => !workflowUuidPattern.test(id))
      || new Set(ids).size !== ids.length) {
    throw new Error(`Ange 1–32 olika ID för ${label}.`);
  }
  return ids;
}

function readToolChecksFromForm(prefix, checks, areaModelIds = []) {
  return checks.map(([tool, , languageId]) => {
    const fieldId = `${prefix}-${tool}${languageId ? `-${languageId}` : ""}`;
    const passed = $(`${fieldId}-passed`).checked;
    const result = $(`${fieldId}-result`).value.trim();
    const exceptionText = $(`${fieldId}-exception`).value.trim();
    if (!result || utf8Length(result) > 8192
        || /[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f-\u009f]/.test(result)) {
      throw new Error(`Ange ett faktiskt resultat på högst 8 KiB för ${tool}.`);
    }
    if (utf8Length(exceptionText) > 4096
        || /[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f-\u009f]/.test(exceptionText)
        || (!passed && !exceptionText)) {
      throw new Error(`Dokumentera ett undantag på högst 4 KiB för ${tool} när kontrollen inte godkänns.`);
    }
    const phase = { expansion: "expansion", l0: "l0", consolidation: "consolidation", q4: "q4_q5" }[prefix];
    const rootId = prefix === "l0" ? $("l0-model-id").value.trim() : l0Evidence?.modelId;
    const detailIds = [
      ...(activeRun?.pilotEvidence?.detailModelIds || []),
      ...(expansionEvidence?.areas || []).flatMap(area => area.detailModelIds || [])
    ];
    const event = workflowToolEventsRunId === activeRun?.id
      && workflowToolEventsProjectId === activeRun?.projectId && !workflowToolEventsError
      ? workflowToolEvents.filter(item => item.storageOrigin === "server" && item.phase === phase
        && item.tool === tool && !item.eventKind && item.result != null
        && (tool !== "list_untranslated_symbols" || item.requestedLanguageId === languageId && translationCompareMatches(item, activeRun?.g2Setup))
        && (tool !== "get_breakdowns" || detailIds.includes(item.requestedModelId))
        && (tool !== "review_process_model" || areaModelIds.includes(item.requestedModelId))
        && (prefix !== "l0" || tool !== "review_process_model" || item.reviewLayoutMode === "threeBand")
        && (!(tool === "get_navigation_tree" || tool === "verify_process_coverage")
          || item.requestedModelId === rootId)).at(-1)
      : null;
    if (!event || !["succeeded", "failed"].includes(event.outcome)
        || (passed && event.outcome !== "succeeded")) {
      throw new Error(`Kör ${tool} i arbetschatten och granska det sparade resultatet innan du fortsätter.`);
    }
    if (passed && ["verify_document_links", "list_orphan_symbols", "list_untranslated_symbols"].includes(tool)
        && event.checkScopeComplete !== true) {
      throw new Error(`${tool} måste köras utan avgränsande filter för att godkännas. Registrera annars ett undantag.`);
    }
    return { tool, passed, result, exception: exceptionText || null, eventId: event.eventId,
      ...(languageId ? { languageId } : {}) };
  });
}

function restoreToolChecks(prefix, checks, evidenceChecks = []) {
  for (const [tool, , languageId] of checks) {
    const fieldId = `${prefix}-${tool}${languageId ? `-${languageId}` : ""}`;
    const current = evidenceChecks.find(item => item.tool === tool && (item.languageId || undefined) === languageId);
    $(`${fieldId}-passed`).checked = current?.passed === true;
    $(`${fieldId}-result`).value = current?.result || "";
    $(`${fieldId}-exception`).value = current?.exception || "";
  }
}

function latestDecision(run, gate) {
  return run?.decisions.filter(item => item.gate === gate).at(-1) || null;
}

function targetRepositoryId() {
  const id = activeRun?.targetRepositoryId;
  if (!id || !workflowUuidPattern.test(id)) {
    throw new Error("Körningen saknar ett giltigt målrepository. Läs om projektet innan du fortsätter.");
  }
  return id;
}

function appendGateEvidence(evidence, gate, artifactName, artifactRevision) {
  if (evidence.some(item => item.gate === gate && item.artifactName === artifactName
      && item.artifactRevision === artifactRevision)) return evidence;
  return [...evidence, { gate, artifactName, artifactRevision }];
}

function mergeGeneratedModels(modelIds) {
  const targetId = targetRepositoryId();
  const refs = [...(activeRun.generatedModels || [])];
  const seen = new Set(refs.map(item => `${item.repositoryId}:${item.modelId}`));
  for (const modelId of modelIds) {
    if (!workflowUuidPattern.test(modelId)) throw new Error("Ett modell-ID är inte giltigt.");
    const key = `${targetId}:${modelId}`;
    if (seen.has(key)) continue;
    refs.push({ repositoryId: targetId, modelId });
    seen.add(key);
  }
  if (refs.length > 128) {
    throw new Error("Körningen kan spåra högst 128 unika modell-ID:n. Dela upp arbetet i en ny körning.");
  }
  return refs;
}

function expansionModelIds(evidence) {
  return evidence.areas.flatMap(area =>
    area.disposition === "completed"
      ? [...area.detailModelIds, ...(area.overviewModelId ? [area.overviewModelId] : [])]
      : []);
}

function generatedModelIdsForRun(additional = []) {
  const pilot = activeRun?.pilotEvidence;
  return [
    ...(pilot?.detailModelIds || []),
    ...(pilot?.overviewModelId ? [pilot.overviewModelId] : []),
    ...(expansionEvidence ? expansionModelIds(expansionEvidence) : []),
    ...additional
  ];
}

function readPlannedAreas() {
  if (!expansionDesignScope) throw new Error("Läs först den godkända G1-designen.");
  const areas = expansionDesignScope.plannedAreas;
  const savedNames = expansionEvidence?.areas.map(area => area.name) || [];
  if (savedNames.some(name => !areas.includes(name))) {
    throw new Error("Ta inte bort ett område med sparad evidens från områdesplanen.");
  }
  return areas;
}

function readExpansionArea() {
  const name = $("expansion-area-select").value;
  const plannedAreas = readPlannedAreas();
  if (!plannedAreas.includes(name)) throw new Error("Välj ett område från den sparade områdesplanen.");
  const disposition = $("expansion-disposition").value;
  if (disposition === "outOfScope") {
    const reason = $("expansion-out-of-scope-reason").value.trim();
    if (!reason || utf8Length(reason) > 4096) {
      throw new Error("Beskriv varför området ligger utanför omfattning (högst 4 KiB).");
    }
    return { name, disposition, detailModelIds: [], overviewModelId: null, modelReviews: [], modelBreakdowns: [], checks: [], reason };
  }
  const detailModelIds = parseModelIds($("expansion-detail-ids").value, "detaljmodellerna");
  const overviewModelId = $("expansion-overview-id").value.trim() || null;
  if ((detailModelIds.length > 1 && !overviewModelId) || (detailModelIds.length === 1 && overviewModelId)) {
    throw new Error("Ett område med flera detaljmodeller kräver en översiktsmodell; en ensam detaljmodell ska inte ha någon.");
  }
  if (overviewModelId && (!workflowUuidPattern.test(overviewModelId)
      || detailModelIds.includes(overviewModelId))) {
    throw new Error("Översiktsmodellens ID måste vara giltigt och får inte vara samma som något detaljmodell-ID.");
  }
  return {
    name,
    disposition: "completed",
    detailModelIds,
    overviewModelId,
    modelReviews: [...detailModelIds, ...(overviewModelId ? [overviewModelId] : [])].map(modelId => {
      const [check] = readScopedWorkflowCheck("expansion",
        `expansion-model-review_process_model-${modelId}`, "review_process_model", modelId);
      if (!check) throw new Error(`Registrera en modellgranskning för ${modelId}.`);
      return { modelId, check };
    }),
    modelBreakdowns: detailModelIds.map(modelId => {
      const [check] = readScopedWorkflowCheck("expansion",
        `expansion-model-get_breakdowns-${modelId}`, "get_breakdowns", modelId);
      if (!check) throw new Error(`Registrera get_breakdowns för detaljmodellen ${modelId}.`);
      return { modelId, check };
    }),
    checks: readToolChecksFromForm("expansion", checksForLanguages(expansionChecks), [...detailModelIds, overviewModelId].filter(Boolean)),
    reason: ""
  };
}

function expansionArtifact(plannedAreas, areas) {
  return {
    version: 3,
    projectId: activeProject.id,
    runId: activeRun.id,
    targetRepositoryId: targetRepositoryId(),
    plannedAreas,
    areas
  };
}

function expansionIsComplete(evidence) {
  return evidence.plannedAreas.length > 0
    && evidence.areas.length === evidence.plannedAreas.length
    && evidence.plannedAreas.every(name => evidence.areas.some(area => area.name === name));
}

function renderExpansionModelReviews(area = null) {
  const key = `${activeRun.projectId}/${activeRun.id}/${selectedExpansionArea}`;
  const detailIds = [...new Set($("expansion-detail-ids").value.split(/[\s,;]+/)
    .filter(id => workflowUuidPattern.test(id)))].slice(0, 32);
  const overviewId = $("expansion-overview-id").value.trim();
  const reviewIds = [...new Set([...detailIds, overviewId].filter(id => workflowUuidPattern.test(id)))];
  const ids = [...reviewIds.map(id => ["review_process_model", id]),
    ...detailIds.map(id => ["get_breakdowns", id])];
  if (key === expansionReviewKey && JSON.stringify(ids) === JSON.stringify(expansionReviewIds)) return;
  if (key === expansionReviewKey) {
    for (const [tool, id] of expansionReviewIds) {
      const field = `expansion-model-${tool}-${id}`;
      expansionReviewDrafts.set(`${tool}/${id}`, {
        passed: $(`${field}-passed`).checked,
        result: $(`${field}-result`).value,
        exception: $(`${field}-exception`).value
      });
    }
  } else {
    expansionReviewDrafts = new Map();
  }
  expansionReviewKey = key;
  expansionReviewIds = ids;
  renderToolCheckFields("expansion-model", ids.map(([tool, id]) => [tool,
    `${tool === "get_breakdowns" ? "Breakdown" : "Modellgranskning"} · ${id}`, id]), "expansion-model-reviews");
  const savedArea = area || expansionEvidence?.areas.find(item => item.name === selectedExpansionArea);
  for (const [tool, id] of ids) {
    const savedList = tool === "get_breakdowns" ? savedArea?.modelBreakdowns : savedArea?.modelReviews;
    const saved = expansionReviewDrafts.get(`${tool}/${id}`)
      || savedList?.find(item => item.modelId === id)?.check || {};
    const field = `expansion-model-${tool}-${id}`;
    $(`${field}-passed`).checked = saved.passed === true;
    $(`${field}-result`).value = saved.result || "";
    $(`${field}-exception`).value = saved.exception || "";
  }
}

function restoreExpansionAreaForm(area) {
  const current = area || {};
  $("expansion-disposition").value = current.disposition === "outOfScope" ? "outOfScope" : "completed";
  $("expansion-detail-ids").value = (current.detailModelIds || []).join("\n");
  $("expansion-overview-id").value = current.overviewModelId || "";
  expansionReviewKey = "";
  renderExpansionModelReviews(area);
  $("expansion-out-of-scope-reason").value = current.reason || "";
  restoreToolChecks("expansion", checksForLanguages(expansionChecks), current.checks || []);
  $("expansion-completed-fields").hidden = $("expansion-disposition").value !== "completed";
  $("expansion-out-of-scope-fields").hidden = $("expansion-disposition").value !== "outOfScope";
  expansionAreaDirty = false;
  $("expansion-status").textContent = "";
}

function renderExpansionAreaSelector() {
  const plannedAreas = expansionEvidence?.plannedAreas
    || $("expansion-planned-areas").value.split(/\r?\n/).map(area => area.trim()).filter(Boolean);
  const previous = selectedExpansionArea || $("expansion-area-select").value;
  const select = $("expansion-area-select");
  select.replaceChildren(new Option(plannedAreas.length ? "Välj område" : "Spara först områdesplanen", ""));
  for (const name of plannedAreas) select.add(new Option(name, name));
  selectedExpansionArea = plannedAreas.includes(previous) ? previous : (plannedAreas[0] || "");
  select.value = selectedExpansionArea;
  $("expansion-saved-summary").textContent = plannedAreas.length
    ? `${expansionEvidence?.areas.length || 0} av ${plannedAreas.length} områden har sparad evidens.`
    : "Planen sparas först; varje område dokumenteras därefter separat.";
  $("expansion-review-summary").textContent = expansionEvidence
    ? `Avstämda områden: ${expansionEvidence.areas.length} av ${expansionEvidence.plannedAreas.length}.`
    : "Ingen områdesevidens är sparad ännu.";
  const selected = expansionEvidence?.areas.find(area => area.name === selectedExpansionArea);
  restoreExpansionAreaForm(selected);
}

function renderExpansionEvidence() {
  ensureLanguageCheckFields("expansion", expansionChecks, "expansion-checks");
  renderActiveArea();
  $("expansion-planned-areas").value = (expansionDesignScope?.plannedAreas || []).join("\n");
  if (!expansionAreaDirty) {
    $("expansion-reviewed").checked = false;
    renderExpansionAreaSelector();
  }
}

function readL0Evidence() {
  const modelId = $("l0-model-id").value.trim();
  if (!workflowUuidPattern.test(modelId)) throw new Error("Ange ett giltigt ID för L0-modellen.");
  return {
    version: 2,
    projectId: activeProject.id,
    runId: activeRun.id,
    targetRepositoryId: targetRepositoryId(),
    modelId,
    review: readToolChecksFromForm("l0", [l0Checks[0]], [modelId])[0],
    navigation: readToolChecksFromForm("l0", [l0Checks[1]])[0]
  };
}

function renderL0Evidence() {
  const current = l0Evidence || {};
  $("l0-target-summary").textContent = `Målrepository: ${targetRepositoryName()}.`;
  $("l0-model-id").value = current.modelId || "";
  restoreToolChecks("l0", l0Checks, [current.review, current.navigation].filter(Boolean));
  renderL0NavigationWarnings();
  $("l0-reviewed").checked = false;
}

function renderL0NavigationWarnings() {
  const output = $("l0-navigation-warnings");
  const root = $("l0-model-id").value.trim();
  if (workflowToolEventsRunId !== activeRun?.id || workflowToolEventsProjectId !== activeRun?.projectId
      || workflowToolEventsError) {
    output.textContent = `Navigeringsresultat är inte tillgängligt${workflowToolEventsError ? `: ${workflowToolEventsError}` : "."}`;
    return;
  }
  const event = workflowToolEvents.filter(item => item.storageOrigin === "server"
    && item.phase === "l0" && item.tool === "get_navigation_tree"
    && item.requestedModelId === root && !item.eventKind).at(-1);
  if (!event || event.outcome !== "succeeded" || !event.result) {
    output.textContent = event ? `Navigeringskontrollen misslyckades: ${event.result || event.outcome}`
      : "Ingen registrerad navigeringskontroll för valt L0.";
    return;
  }
  try {
    const data = JSON.parse(event.result).data;
    if (!Array.isArray(data?.roots) || !Array.isArray(data?.missingUpwardLinks)) {
      throw new Error("Resultatet saknar navigering eller avvikelser.");
    }
    const models = new Set();
    const edges = new Set();
    const visit = node => {
      if (!node || !workflowUuidPattern.test(node.modelId) || !Array.isArray(node.children)) {
        throw new Error("Navigeringsträdet har ogiltigt format.");
      }
      models.add(node.modelId);
      for (const child of node.children) {
        edges.add(`${node.modelId}/${child.modelId}`);
        visit(child);
      }
    };
    for (const tree of data.roots) visit(tree);
    const pilot = activeRun.pilotEvidence;
    const expected = new Set([root, ...(pilot?.detailModelIds || []),
      ...(pilot?.overviewModelId ? [pilot.overviewModelId] : []),
      ...(expansionEvidence ? expansionModelIds(expansionEvidence) : [])]);
    const missing = [...expected].filter(id => !models.has(id));
    const unexpected = [...models].filter(id => !expected.has(id));
    const areas = [
      ...(pilot?.overviewModelId ? [{ name: pilot.pilotArea, overviewModelId: pilot.overviewModelId,
        detailModelIds: pilot.detailModelIds }] : []),
      ...(expansionEvidence?.areas || []).filter(area => area.disposition === "completed" && area.overviewModelId)
    ];
    const wrongParents = areas.flatMap(area => area.detailModelIds
      .filter(id => !edges.has(`${area.overviewModelId}/${id}`))
      .map(id => `${area.name}: ${id} saknas under ${area.overviewModelId}`));
    output.textContent = JSON.stringify({
      eventId: event.eventId, missingModels: missing, unexpectedModels: unexpected,
      missingAreaLinks: wrongParents, missingUpwardLinks: data.missingUpwardLinks
    }, null, 2);
  } catch (error) {
    output.textContent = `Navigeringsresultatet kunde inte granskas: ${error.message}`;
  }
}

function readQ4Evidence() {
  return {
    version: 1,
    projectId: activeProject.id,
    runId: activeRun.id,
    targetRepositoryId: targetRepositoryId(),
    checks: readToolChecksFromForm("q4", checksForLanguages(q4Checks))
  };
}

function baselineSourceIds() {
  return [...new Set([activeRun.plan.sourceId, ...activeRun.sourceBaseline.map(item => item.sourceId)])];
}

function readQ5Evidence() {
  const sourceMap = $("q5-source-map").value.trim();
  const sourceIds = baselineSourceIds();
  if (!sourceMap || utf8Length(sourceMap) > 512 * 1024
      || sourceMap.includes("{{") || sourceMap.includes("}}") || sourceMap.includes("[TODO]")
      || sourceIds.some(id => !sourceMap.includes(id))) {
    throw new Error("Källkartan får vara högst 512 KiB, får inte ha kvar platshållare och måste innehålla varje ID från utgångspunkten.");
  }
  const allowedModels = new Set([
    ...(activeRun.pilotEvidence?.detailModelIds || []),
    ...(activeRun.pilotEvidence?.overviewModelId ? [activeRun.pilotEvidence.overviewModelId] : []),
    ...(expansionEvidence ? expansionModelIds(expansionEvidence) : []),
    ...(l0Evidence?.modelId ? [l0Evidence.modelId] : [])
  ]);
  const sourceLinks = sourceIds.map(sourceId => {
    const field = `q5-link-${sourceId}`;
    const modelText = $(`${field}-models`).value.trim();
    const note = $(`${field}-note`).value.trim();
    const exception = $(`${field}-exception`).checked;
    if (!note || utf8Length(note) > 4096 || note.includes("{{") || note.includes("}}")
        || note.includes("[TODO]") || /[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f-\u009f]/.test(note)) {
      throw new Error(`Ange en granskningsbar motivering för källa ${sourceId} (högst 4 KiB).`);
    }
    if (exception && modelText) throw new Error(`Undantaget för ${sourceId} får inte ange modell-ID:n.`);
    const modelIds = exception ? [] : parseModelIds(modelText, `källa ${sourceId}`);
    if (modelIds.some(id => !allowedModels.has(id))) {
      throw new Error(`Källa ${sourceId} refererar till en modell utanför Pilot, Expansion och L0.`);
    }
    return { sourceId, modelIds, note, exception };
  });
  return {
    version: 2,
    projectId: activeProject.id,
    runId: activeRun.id,
    targetRepositoryId: targetRepositoryId(),
    mappedSourceIds: sourceIds,
    sourceMap,
    sourceLinks
  };
}

function renderQ5SourceLinks() {
  const ids = baselineSourceIds();
  const container = $("q5-source-links");
  const key = `${activeRun.projectId}/${activeRun.id}/${JSON.stringify(ids)}`;
  if (container.dataset.linksKey !== key) {
    container.replaceChildren();
    container.dataset.linksKey = key;
    for (const id of ids) {
      const field = `q5-link-${id}`;
      const fieldset = document.createElement("fieldset");
      const legend = document.createElement("legend");
      legend.textContent = `${sourceName(id)} · ${id}`;
      const modelsLabel = document.createElement("label");
      modelsLabel.textContent = "Kontrollerade modell-ID";
      modelsLabel.setAttribute("for", `${field}-models`);
      const models = document.createElement("textarea");
      models.id = `${field}-models`;
      models.rows = 2;
      const noteLabel = document.createElement("label");
      noteLabel.textContent = "Källstöd eller motivering till undantag";
      noteLabel.setAttribute("for", `${field}-note`);
      const note = document.createElement("textarea");
      note.id = `${field}-note`;
      note.rows = 2;
      const exceptionLabel = document.createElement("label");
      exceptionLabel.className = "review-check";
      const exception = document.createElement("input");
      exception.id = `${field}-exception`;
      exception.type = "checkbox";
      const text = document.createElement("span");
      text.textContent = "Undantag: ingen modell mappas till källan";
      exceptionLabel.append(exception, text);
      fieldset.append(legend, modelsLabel, models, noteLabel, note, exceptionLabel);
      container.append(fieldset);
    }
  }
  if (!q5FormDirty) {
    for (const id of ids) {
      const saved = q5Evidence?.sourceLinks?.find(link => link.sourceId === id);
      $(`q5-link-${id}-models`).value = (saved?.modelIds || []).join("\n");
      $(`q5-link-${id}-note`).value = saved?.note || "";
      $(`q5-link-${id}-exception`).checked = saved?.exception === true;
    }
  }
}

function recordedModel(list, modelId, phase) {
  if (!Array.isArray(list?.createdModels) || !Array.isArray(list?.events)) {
    throw new Error(`Modellskapande i ${phase} kunde inte läsas.`);
  }
  const creation = list.createdModels.find(item => item.phase === phase && item.modelId === modelId && item.verified === true);
  const written = creation && list.events.find(item => item.storageOrigin === "server"
    && item.phase === phase && item.eventKind === "finished" && item.operationId === creation.operationId
    && item.outcome === "succeeded" && item.result != null);
  const readback = creation && list.events.find(item => item.storageOrigin === "server"
    && item.tool === "get_process_overview" && item.phase === phase
    && item.verifiedCreationOperationId === creation.operationId && item.requestedModelId === modelId
    && item.outcome === "succeeded" && item.result != null);
  if (!written || !readback) return null;
  return { modelId, phase, creationEventId: written.eventId, creationResult: written.result,
    readbackEventId: readback.eventId, readbackResult: readback.result };
}

function q5ModelKey(run) {
  return `${run.projectId}/${run.id}/${JSON.stringify(run.gateEvidence.filter(item =>
    ["g3", "expansion", "l0"].includes(item.gate)))}`;
}

async function loadQ5ModelEvidence(run) {
  const key = q5ModelKey(run);
  const generation = ++q5ModelEvidenceGeneration;
  q5ModelEvidenceKey = key;
  q5ModelEvidenceReady = false;
  $("q5-model-evidence").textContent = "";
  $("q5-model-evidence-status").textContent = "Hämtar när modellerna skapades och lästes tillbaka …";
  try {
    const [pilotArtifact, expansionArtifact, l0Artifact] = await Promise.all([
      readRunArtifact(run, "g3", "PILOT-DELIVERY.json"),
      readRunArtifact(run, "expansion", "IMS-EXPANSION.json"),
      readRunArtifact(run, "l0", "L0-DELIVERY.json")
    ]);
    if (!pilotArtifact || !expansionArtifact || !l0Artifact) throw new Error("Modellernas grindunderlag saknas.");
    const [pilot, expansion, l0] = [pilotArtifact, expansionArtifact, l0Artifact].map(item => JSON.parse(item.text));
    for (const artifact of [pilot, expansion, l0]) {
      if (artifact.projectId !== run.projectId
          || (artifact.runId !== run.id && !(run.inheritedRunIds || []).includes(artifact.runId))
          || artifact.targetRepositoryId !== run.targetRepositoryId) {
        throw new Error("Modellunderlaget hör inte till körningen eller målrepositoryt.");
      }
    }
    const runIds = [...new Set([pilot.runId, expansion.runId, l0.runId])];
    const lists = await Promise.all(runIds.map(id =>
      request(`/v1/projects/${encodeURIComponent(run.projectId)}/ims/runs/${encodeURIComponent(id)}/tool-events`)));
    const eventList = id => lists[runIds.indexOf(id)];
    const pilotIds = [...pilot.evidence.detailModelIds,
      ...(pilot.evidence.overviewModelId ? [pilot.evidence.overviewModelId] : [])];
    const models = [...new Set([...pilotIds, ...expansionModelIds(expansion), l0.modelId])].map(modelId => {
      const record = (pilotIds.includes(modelId) && recordedModel(eventList(pilot.runId), modelId, "pilot"))
        || recordedModel(eventList(expansion.runId), modelId, "expansion")
        || recordedModel(eventList(l0.runId), modelId, "l0");
      if (!record) throw new Error(`Modellen ${modelId} har inte skapats och lästs tillbaka.`);
      return record;
    });
    if (generation !== q5ModelEvidenceGeneration || activeRun?.id !== run.id
        || activeRun.projectId !== run.projectId || activeRun.phase !== "q4_q5") return;
    $("q5-model-evidence").textContent = JSON.stringify(models, null, 2);
    $("q5-model-evidence-status").textContent = "Granska resultaten från skapandet och återläsningen. Om källorna stöds måste du bedöma själv.";
    q5ModelEvidenceReady = true;
  } catch (error) {
    if (generation !== q5ModelEvidenceGeneration || activeRun?.id !== run.id
        || activeRun.projectId !== run.projectId || activeRun.phase !== "q4_q5") return;
    $("q5-model-evidence-status").textContent = `Modellernas återläsning kunde inte läsas: ${error.message}`;
  }
}

function renderQ4Q5Evidence() {
  const key = `${activeRun.projectId}/${activeRun.id}`;
  if (q4FormRunKey !== key) {
    q4FormRunKey = key;
    q4FormDirty = false;
    q5FormDirty = false;
  }
  const checks = ensureLanguageCheckFields("q4", q4Checks, "q4-checks");
  if (!q4FormDirty) {
    restoreToolChecks("q4", checks, q4Evidence?.checks || []);
    $("q4-reviewed").checked = false;
  }
  $("q5-source-ids").replaceChildren();
  for (const sourceId of baselineSourceIds()) {
    const item = document.createElement("li");
    item.textContent = sourceName(sourceId);
    $("q5-source-ids").append(item);
  }
  renderQ5SourceLinks();
  const evidenceKey = q5ModelKey(activeRun);
  if (q5ModelEvidenceKey !== evidenceKey) void loadQ5ModelEvidence(activeRun);
  if (!q5FormDirty) {
    $("q5-source-map").value = q5Evidence?.sourceMap || "";
    $("q5-reviewed").checked = false;
  }
  $("q4q5-review-summary").textContent =
    `Q4: ${latestDecision(activeRun, "q4")?.outcome === "accepted" ? "godkänd" : "inte godkänd"} · ` +
    `Q5: ${latestDecision(activeRun, "q5")?.outcome === "accepted" ? "godkänd" : "inte godkänd"}.`;
}

function readDeliveryEvidence(reviewNotes = "") {
  const summary = $("delivery-summary").value.trim();
  const humanTasks = $("delivery-human-tasks").value.trim();
  if (!summary || utf8Length(summary) > 16_384 || !humanTasks || utf8Length(humanTasks) > 16_384
      || utf8Length(reviewNotes) > 16_384) {
    throw new Error("Ange en sammanfattning och kvarvarande mänskliga uppgifter, vardera högst 16 KiB.");
  }
  const evidence = deliveryEvidenceRefs();
  if (!deliverySupport || deliverySupport.runId !== activeRun.id
      || JSON.stringify(deliverySupport.evidence) !== JSON.stringify(evidence)) {
    throw new Error("Leveransens verifieringsunderlag kunde inte läsas. Öppna projektet igen och granska underlaget.");
  }
  return {
    version: 2,
    projectId: activeProject.id,
    runId: activeRun.id,
    targetRepositoryId: targetRepositoryId(),
    summary,
    humanTasks,
    reviewNotes,
    evidence
  };
}

function deliveryEvidenceRefs() {
  return ["g3", "expansion", "l0", "consolidation", "q4", "q5"].map(gate => {
    const ref = activeRun.gateEvidence.filter(item => item.gate === gate).at(-1);
    if (!ref) throw new Error(`Underlag för ${gate.toUpperCase()} saknas.`);
    return ref;
  });
}

async function loadDeliverySupport() {
  const run = activeRun;
  const evidence = deliveryEvidenceRefs();
  const artifacts = await Promise.all(evidence.map(ref =>
    readRunArtifact(run, ref.gate, ref.artifactName)));
  if (artifacts.some(artifact => !artifact)) throw new Error("Leveransens grindunderlag saknas.");
  const parsed = artifacts.map(artifact => JSON.parse(artifact.text));
  for (const artifact of parsed) {
    if (artifact.projectId !== run.projectId
        || (artifact.runId !== run.id && !(run.inheritedRunIds || []).includes(artifact.runId))
        || artifact.targetRepositoryId !== run.targetRepositoryId) {
      throw new Error("Ett leveransunderlag hör inte till körningen eller målrepositoryt.");
    }
  }
  const [pilot, expansion, l0, consolidation, q4, q5] = parsed;
  const eventRuns = [...new Set([pilot.runId, expansion.runId, l0.runId, consolidation.runId, q4.runId])];
  const eventLists = await Promise.all(eventRuns.map(id =>
    request(`/v1/projects/${encodeURIComponent(run.projectId)}/ims/runs/${encodeURIComponent(id)}/tool-events`)));
  const events = new Map(eventRuns.map((id, index) => [id, eventLists[index].events]));
  const modelRecord = (modelId, runId, phase) =>
    recordedModel(eventLists[eventRuns.indexOf(runId)], modelId, phase);
  const pilotModelIds = [...pilot.evidence.detailModelIds,
    ...(pilot.evidence.overviewModelId ? [pilot.evidence.overviewModelId] : [])];
  const pilotModels = pilotModelIds.map(modelId => {
    const record = modelRecord(modelId, pilot.runId, "pilot");
    if (!record) throw new Error(`Pilotmodellen ${modelId} har inte skapats och lästs tillbaka.`);
    return record;
  });
  const sourceLinks = (q5.sourceLinks || []).map(link => ({
    ...link, models: link.modelIds.map(modelId => {
      const record = pilotModels.find(item => item.modelId === modelId)
        || modelRecord(modelId, expansion.runId, "expansion")
        || modelRecord(modelId, l0.runId, "l0");
      if (!record) throw new Error(`Modellen ${modelId} i källkartan har inte skapats och lästs tillbaka.`);
      return record;
    })
  }));
  if (q5.version !== 2 || sourceLinks.length !== q5.mappedSourceIds.length) {
    throw new Error("Q5 saknar strukturerad källspårbarhet. Uppdatera Q5 innan leverans.");
  }
  const checksFor = (runId, checks) => checks.map(check => {
    const event = events.get(runId).find(item =>
      item.eventId === check.eventId && item.tool === check.tool && item.storageOrigin === "server"
      && (check.tool !== "list_untranslated_symbols" || item.requestedLanguageId === check.languageId && translationCompareMatches(item, activeRun?.g2Setup)));
    if (!event || event.result == null) throw new Error(`Sparat resultat för ${check.tool} saknas.`);
    return {
      ...check, requestedModelId: event.requestedModelId || null,
      checkScopeComplete: event.checkScopeComplete ?? null, recordedAtMs: event.recordedAtMs,
      toolOutcome: event.outcome, toolResult: event.result
    };
  });
  const areas = expansion.areas.map(area => ({
    ...area, checks: checksFor(expansion.runId, area.checks),
    modelReviews: (area.modelReviews || []).map(review => {
      const [check] = checksFor(expansion.runId, [review.check]);
      if (check.requestedModelId !== review.modelId) {
        throw new Error(`Modellgranskningen hör inte till områdesmodellen ${review.modelId}.`);
      }
      return { modelId: review.modelId, check };
    }),
    modelBreakdowns: (area.modelBreakdowns || []).map(item => {
      const [check] = checksFor(expansion.runId, [item.check]);
      if (check.requestedModelId !== item.modelId) {
        throw new Error(`Breakdown-kontrollen hör inte till områdesmodellen ${item.modelId}.`);
      }
      return { modelId: item.modelId, check };
    })
  }));
  const pilotReviews = (pilot.evidence.modelReviews || []).map(review => {
    const [check] = checksFor(pilot.runId, [review.check]);
    if (check.requestedModelId !== review.modelId) {
      throw new Error(`Modellgranskningen hör inte till pilotmodellen ${review.modelId}.`);
    }
    return { modelId: review.modelId, check };
  });
  if (pilotReviews.length !== pilotModelIds.length) {
    throw new Error("Pilotens modellgranskningar saknas. Kör om piloten innan leverans.");
  }
  const pilotBreakdowns = (pilot.evidence.modelBreakdowns || []).map(item => {
    const [check] = checksFor(pilot.runId, [item.check]);
    if (check.requestedModelId !== item.modelId) {
      throw new Error(`Breakdown-kontrollen hör inte till pilotmodellen ${item.modelId}.`);
    }
    return { modelId: item.modelId, check };
  });
  if (pilotBreakdowns.length !== pilot.evidence.detailModelIds.length
      || (pilot.evidence.checks || []).length !== 2 + translationLanguageIds(run.g2Setup).length) {
    throw new Error("Pilotens breakdown-, dokument-, handoff- eller språkkontroller saknas.");
  }
  const support = {
    pilot: { evidence: pilot.evidence, models: pilotModels, reviews: pilotReviews,
      breakdowns: pilotBreakdowns, checks: checksFor(pilot.runId, pilot.evidence.checks) },
    expansion: { plannedAreas: expansion.plannedAreas, areas },
    l0: { modelId: l0.modelId, checks: checksFor(l0.runId, [l0.review || l0.breakdowns, l0.navigation].filter(Boolean)) },
    consolidation: { processModels: consolidation.processModels,
      checks: checksFor(consolidation.runId, consolidation.checks) },
    q4: checksFor(q4.runId, q4.checks),
    q5: { mappedSourceIds: q5.mappedSourceIds, sourceMap: q5.sourceMap, sourceLinks }
  };
  const openExceptions = [];
  const collect = (stage, checks) => {
    for (const check of checks || []) {
      if (check && !check.passed) openExceptions.push({ stage, tool: check.tool, languageId: check.languageId || null,
        exception: check.exception });
    }
  };
  collect("pilot", [...support.pilot.reviews.map(item => item.check), ...support.pilot.breakdowns.map(item => item.check),
    ...support.pilot.checks]);
  for (const area of support.expansion.areas) {
    collect(`expansion:${area.name}`, [...(area.checks || []), ...(area.modelReviews || []).map(item => item.check),
      ...(area.modelBreakdowns || []).map(item => item.check)]);
  }
  collect("l0", support.l0.checks);
  collect("consolidation", support.consolidation.checks);
  collect("q4", support.q4);
  support.openExceptions = openExceptions;
  support.manualTasksInModelingTool = [
    "Matcha dokumentrötterna i 2c8 efter massländningen av dokument.",
    "Granska leveransen i Modeling Tool: dokumentpanel, sekundärspråk och breakdown-klick.",
    "Komplettera eventuella områdesöversikter som byggts manuellt och kontrollera dem i navigeringen."
  ];
  if (activeRun?.id !== run.id || activeRun.projectId !== run.projectId) return;
  deliverySupport = { runId: run.id, evidence, support };
}

function renderDeliveryEvidence() {
  const current = deliveryEvidence || {};
  const correcting = activeRun.status === "needs_correction";
  $("delivery-target-summary").textContent = `Målrepository: ${targetRepositoryName()}. Modellskrivningar är spärrade i Acceptance.`;
  $("delivery-support").textContent = deliverySupport ? JSON.stringify(deliverySupport.support, null, 2)
    : "Leveransens grindunderlag är inte inläst.";
  if (activeRun.status === "waiting_for_user" && deliveryEvidence?.version !== 2) {
    $("delivery-support-status").textContent =
      "Äldre leveransunderlag saknar revisionsbundna referenser. Avslå och skicka in på nytt efter granskning.";
  }
  $("delivery-correction-section").hidden = !correcting;
  $("delivery-correction-notes").textContent = correcting
    ? current.reviewNotes || "Verksamhetsspecialisten har begärt korrigering."
    : "";
  $("delivery-corrections-confirmed").checked = false;
  $("delivery-work-section").hidden = activeRun.status === "waiting_for_user";
  $("delivery-review-section").hidden = activeRun.status !== "waiting_for_user";
  $("delivery-summary").value = current.summary || "";
  $("delivery-human-tasks").value = current.humanTasks || "";
  $("delivery-review-notes").value = "";
  $("delivery-business-reviewed").checked = false;
  $("delivery-review-evidence").textContent = activeRun.status === "waiting_for_user"
    ? JSON.stringify(current, null, 2) : "";
}

function updatePostWorkflowButtons(showValidation = false) {
  const writable = Boolean(activeRun && activeRun.id === projectRuns[0]?.id
    && activeRun.status === "in_progress");
  const expansionWritable = writable && activeRun.phase === "expansion";
  let plannedAreas = [];
  let expansionComplete = false;
  try {
    plannedAreas = readPlannedAreas();
    expansionComplete = expansionEvidence
      ? expansionIsComplete(expansionArtifact(plannedAreas, expansionEvidence.areas))
      : false;
    $("expansion-save-plan").disabled = !expansionWritable;
    $("expansion-save-area").disabled = !expansionWritable;
    $("expansion-approve").disabled = !expansionWritable || !expansionComplete
      || !$("expansion-reviewed").checked;
  } catch (error) {
    $("expansion-save-plan").disabled = true;
    $("expansion-save-area").disabled = true;
    $("expansion-approve").disabled = true;
    if (showValidation && activeRun?.phase === "expansion") $("expansion-status").textContent = error.message;
  }
  $("l0-save").disabled = !writable || activeRun.phase !== "l0";
  let l0Complete = false;
  try {
    readL0Evidence();
    l0Complete = $("l0-reviewed").checked;
  } catch (error) {
    if (showValidation && activeRun?.phase === "l0") $("l0-status").textContent = error.message;
  }
  $("l0-approve").disabled = !writable || activeRun.phase !== "l0" || !l0Complete;
  $("consolidation-save").disabled = !writable || activeRun.phase !== "consolidation";
  let consolidationComplete = false;
  try {
    if (activeRun.phase === "consolidation") readConsolidationEvidence();
    consolidationComplete = $("consolidation-reviewed").checked;
  } catch (error) {
    if (showValidation && activeRun?.phase === "consolidation") $("consolidation-status").textContent = error.message;
  }
  $("consolidation-approve").disabled = !writable || activeRun.phase !== "consolidation" || !consolidationComplete;
  const q4Accepted = latestDecision(activeRun, "q4")?.outcome === "accepted";
  const q5Accepted = latestDecision(activeRun, "q5")?.outcome === "accepted";
  $("q4-save").disabled = !writable || activeRun.phase !== "q4_q5" || q4Accepted;
  $("q4-approve").disabled = !writable || activeRun.phase !== "q4_q5" || q4Accepted
    || !$("q4-reviewed").checked;
  $("q5-save").disabled = !writable || activeRun.phase !== "q4_q5" || q5Accepted;
  $("q5-approve").disabled = !writable || activeRun.phase !== "q4_q5" || q5Accepted
    || !$("q5-reviewed").checked;
  $("q4q5-continue").disabled = !writable || activeRun.phase !== "q4_q5"
    || !q4Accepted || !q5Accepted;
  const deliveryWritable = Boolean(activeRun && activeRun.id === projectRuns[0]?.id
    && activeRun.phase === "acceptance"
    && ["in_progress", "needs_correction"].includes(activeRun.status));
  const supportAvailable = Boolean(deliverySupport && activeRun
    && deliverySupport.runId === activeRun.id
    && JSON.stringify(deliverySupport.evidence) === JSON.stringify(
      ["g3", "expansion", "l0", "consolidation", "q4", "q5"].map(gate =>
        activeRun.gateEvidence.filter(item => item.gate === gate).at(-1))));
  $("delivery-submit").disabled = !deliveryWritable
    || !supportAvailable
    || (activeRun?.status === "needs_correction" && !$("delivery-corrections-confirmed").checked);
  const deliveryReview = activeRun?.phase === "acceptance" && activeRun.status === "waiting_for_user";
  $("delivery-accept").disabled = !deliveryReview || !supportAvailable
    || deliveryEvidence?.version !== 2 || !$("delivery-business-reviewed").checked;
  $("delivery-reject").disabled = !deliveryReview || !supportAvailable || !$("delivery-business-reviewed").checked
    || !$("delivery-review-notes").value.trim();
}

function updatePilotButtons(showValidation = false) {
  const writable = Boolean(activeRun?.phase === "pilot" && activeRun.status === "in_progress"
    && activeRun.id === projectRuns[0]?.id);
  let evidence;
  try {
    evidence = readPilotEvidenceFromForm();
  } catch (error) {
    if (showValidation) $("pilot-status").textContent = error.message;
    $("pilot-save").disabled = true;
    $("pilot-submit-review").disabled = true;
    $("pilot-accept").disabled = true;
    $("pilot-reject").disabled = true;
    $("pilot-resume").disabled = true;
    return;
  }
  $("pilot-save").disabled = !writable;
  $("pilot-submit-review").disabled = !writable || !pilotEvidenceReadyForReview(evidence);
  $("pilot-accept").disabled = activeRun?.status !== "waiting_for_user"
    || !pilotEvidenceComplete(evidence) || !pilotReviewResults(evidence);
  $("pilot-reject").disabled = activeRun?.status !== "waiting_for_user"
    || !evidence.clientReviewed || !evidence.reviewNotes.trim();
  $("pilot-resume").disabled = activeRun?.status !== "needs_correction"
    || !pilotEvidenceReadyForReview(evidence) || !$("pilot-corrections-confirmed").checked;
}

async function restoreCurrentEvidence() {
  if (!activeRun) return;
  expansionEvidence = null;
  l0Evidence = null;
  consolidationEvidence = null;
  q4Evidence = null;
  q5Evidence = null;
  deliveryEvidence = null;
  deliverySupport = null;
  selectedExpansionArea = "";
  expansionAreaDirty = false;
  workflowEvidenceError = "";
  try {
    if (activeRun.phase === "g0") {
      const artifact = await readArtifact(activeProject.id, "STATE.md");
      if (artifact) {
        const state = splitG0State(artifact.text);
        $("g0-state").value = state.narrative;
        $("g0-target-repository").value = state.targetRepository;
        $("g0-target-repository-reviewed").checked = state.reviewed;
      }
    } else if (activeRun.phase === "g1") {
      $("g1-auto-setup").textContent = g1AutoSetupText();
      void g1AutoWatch();
      const artifact = await readArtifact(activeProject.id, "G1-DESIGN.md");
      const draft = artifact ? null : await readArtifact(activeProject.id, `G1-DRAFT-${activeRun.id}.json`);
      if (draft) {
        // Generated from the imported folder; the specialist reviews and corrects it.
        const proposal = JSON.parse(draft.text);
        $("g1-design").value = proposal.design;
        $("g1-pilot-area").value = proposal.pilotArea;
        $("g1-pilot-process").value = proposal.pilotProcess;
        $("g1-planned-areas").value = proposal.plannedAreas.join("\n");
        $("g1-process-register").value = proposal.processRegister
          .map(entry => `${entry.title} | ${entry.sourceId}`).join("\n");
        const savedCards = await readArtifact(activeProject.id, g1CardsName(activeRun.id));
        if (savedCards) $("g1-design").value = g1ComposeDesign(proposal, JSON.parse(savedCards.text));
      }
      if (artifact) {
        if (artifact.text.startsWith("<!-- IMS-G1-SCOPE\n")) {
          const design = parseG1Design(artifact.text);
          $("g1-design").value = design.narrative;
          $("g1-pilot-area").value = design.scope.pilotArea;
          $("g1-pilot-process").value = design.scope.pilotProcess;
          $("g1-planned-areas").value = design.scope.plannedAreas.join("\n");
          $("g1-process-register").value = (design.scope.processRegister || [])
            .map(item => `${item.title} | ${item.sourceId}`).join("\n");
        } else {
          $("g1-design").value = artifact.text;
        }
      }
    } else if (activeRun.phase === "handoff") {
      handoffRepositoryId = "";
      $("handoff-contract").value = "";
      $("handoff-summary").replaceChildren();
      $("handoff-target-repository").value = "";
      $("handoff-language-ids").value = "";
      $("handoff-root-key").value = "";
      $("handoff-root-value").value = "";
      $("handoff-contract-reviewed").checked = false;
      $("handoff-repository-confirmed").checked = false;
      $("handoff-empty-confirmed").checked = false;
      const artifact = await readArtifact(activeProject.id, `HANDOFF-${activeRun.id}.json`);
      if (artifact) restoreHandoffArtifact(artifact.text, activeRun);
      else {
        // The suggestion is made by handoffAutofill, once the repositories have loaded.
        handoffRegisterTitles = null;
      }
    } else if (activeRun.phase === "expansion") {
      const artifact = await readRunArtifact(activeRun, "expansion", "IMS-EXPANSION.json");
      if (artifact) {
        expansionEvidence = JSON.parse(artifact.text);
        if (expansionEvidence.projectId !== activeRun.projectId
            || expansionEvidence.runId !== activeRun.id
            || expansionEvidence.targetRepositoryId !== activeRun.targetRepositoryId) {
          throw new Error("Expansion-underlaget hör inte till den här körningen.");
        }
      }
    } else if (activeRun.phase === "l0") {
      const [artifact, expansionArtifact] = await Promise.all([
        readRunArtifact(activeRun, "l0", "L0-DELIVERY.json"),
        readRunArtifact(activeRun, "expansion", "IMS-EXPANSION.json")
      ]);
      if (expansionArtifact) {
        expansionEvidence = JSON.parse(expansionArtifact.text);
        if (expansionEvidence.projectId !== activeRun.projectId
            || (expansionEvidence.runId !== activeRun.id && !(activeRun.inheritedRunIds || []).includes(expansionEvidence.runId))
            || expansionEvidence.targetRepositoryId !== activeRun.targetRepositoryId) {
          throw new Error("Expansion-underlaget hör inte till den här körningen.");
        }
      }
      if (artifact) {
        l0Evidence = JSON.parse(artifact.text);
        if (l0Evidence.projectId !== activeRun.projectId || l0Evidence.runId !== activeRun.id
            || l0Evidence.targetRepositoryId !== activeRun.targetRepositoryId) {
          throw new Error("L0-underlaget hör inte till den här körningen.");
        }
      }
    } else if (activeRun.phase === "consolidation") {
      const [artifact, l0Artifact] = await Promise.all([
        readRunArtifact(activeRun, "consolidation", "CONSOLIDATION.json"),
        readRunArtifact(activeRun, "l0", "L0-DELIVERY.json")
      ]);
      if (l0Artifact) l0Evidence = JSON.parse(l0Artifact.text);
      if (artifact) {
        consolidationEvidence = JSON.parse(artifact.text);
        if (consolidationEvidence.projectId !== activeRun.projectId || consolidationEvidence.runId !== activeRun.id
            || consolidationEvidence.targetRepositoryId !== activeRun.targetRepositoryId) {
          throw new Error("Konsolideringsunderlaget hör inte till den här körningen.");
        }
      }
    } else if (activeRun.phase === "q4_q5") {
      const [q4Artifact, q5Artifact, l0Artifact, expansionArtifact] = await Promise.all([
        readRunArtifact(activeRun, "q4", "Q4-VALIDATION.json"),
        readRunArtifact(activeRun, "q5", "Q5-SOURCE-MAP.json"),
        readRunArtifact(activeRun, "l0", "L0-DELIVERY.json"),
        readRunArtifact(activeRun, "expansion", "IMS-EXPANSION.json")
      ]);
      if (q4Artifact) q4Evidence = JSON.parse(q4Artifact.text);
      if (q5Artifact) q5Evidence = JSON.parse(q5Artifact.text);
      if (l0Artifact) {
        l0Evidence = JSON.parse(l0Artifact.text);
        if (l0Evidence.projectId !== activeRun.projectId
            || (l0Evidence.runId !== activeRun.id && !(activeRun.inheritedRunIds || []).includes(l0Evidence.runId))
            || l0Evidence.targetRepositoryId !== activeRun.targetRepositoryId) {
          throw new Error("L0-underlaget hör inte till den här körningen.");
        }
        if (expansionArtifact) {
          expansionEvidence = JSON.parse(expansionArtifact.text);
          if (expansionEvidence.projectId !== activeRun.projectId
              || (expansionEvidence.runId !== activeRun.id && !(activeRun.inheritedRunIds || []).includes(expansionEvidence.runId))
              || expansionEvidence.targetRepositoryId !== activeRun.targetRepositoryId) {
            throw new Error("Expansion-underlaget hör inte till den här körningen.");
          }
        }
      }
      for (const artifact of [q4Evidence, q5Evidence].filter(Boolean)) {
        if (artifact.projectId !== activeRun.projectId || artifact.runId !== activeRun.id
            || artifact.targetRepositoryId !== activeRun.targetRepositoryId) {
          throw new Error("Q4/Q5-underlaget hör inte till den här körningen.");
        }
      }
    } else if (activeRun.phase === "acceptance") {
      const artifact = await readRunArtifact(activeRun, "delivery", "IMS-DELIVERY.json");
      if (artifact) {
        deliveryEvidence = JSON.parse(artifact.text);
        if (deliveryEvidence.projectId !== activeRun.projectId
            || deliveryEvidence.runId !== activeRun.id
            || deliveryEvidence.targetRepositoryId !== activeRun.targetRepositoryId) {
          throw new Error("Leveransunderlaget hör inte till den här körningen.");
        }
      }
      await loadDeliverySupport();
    }
  } catch (error) {
    workflowEvidenceError = error.message;
    $("project-status").textContent = `Kunde inte läsa sparat grindunderlag: ${error.message}`;
  }
}

// Everything typed or ticked in the workflow steps belongs to one project/run.
// Clear it all when the open project or run changes, so nothing leaks across.
const projectFormPrefixes = [
  "folder-", "plan-", "g0-", "g1-", "g2-", "handoff-", "pilot-", "expansion-", "l0-",
  "consolidation-", "q4-", "q5-", "delivery-", "recovery-", "additional-"
];
const projectStatusIds = ["g2-check-status", "handoff-suggestion-note", "handoff-contract-problems", "handoff-languages-summary", "g1-auto-status", "g1-auto-setup", "handoff-autofill-status", "handoff-repository-status",
  "handoff-auto-status", "handoff-prepared", "g2-auto-status", "g2-setup-summary",
  "expansion-auto-status", "expansion-auto-partial", "l0-auto-status", "l0-auto-partial",
  "consolidation-auto-status", "consolidation-auto-partial", "q4q5-auto-status", "q4q5-auto-partial", "g2-status", "g2-smoke-status", "project-status"];

function resetProjectForms() {
  for (const el of document.querySelectorAll("input, textarea, select")) {
    if (!el.id || !projectFormPrefixes.some(prefix => el.id.startsWith(prefix))) continue;
    if (typeof el.checked === "boolean") el.checked = false;
    if (el.type !== "checkbox" && el.type !== "radio" && el.tagName !== "SELECT") el.value = "";
  }
  for (const id of projectStatusIds) {
    const el = document.getElementById(id);
    if (el) el.textContent = "";
  }
  g1Watching = "";
  g2CheckedRun = "";
  for (const id of ["handoff-primary-locale", "handoff-secondary-locale"]) document.getElementById(id).value = "";
  handoffRepositoryId = "";
  handoffRegisterTitles = null;
  pilotDesignScope = null;
  pilotDesignScopeKey = "";
  pilotHandoff = null;
  pilotHandoffKey = "";
  expansionDesignKey = "";
  expansionDesignScope = null;
  expansionDesignLoading = false;
  expansionReviewKey = "";
  expansionReviewIds = [];
  workflowToolEvents = [];
  workflowCreatedModels = [];
  workflowWritesUnresolved = false;
  workflowToolEventsRunId = "";
  workflowToolEventsError = "";
  recoverySource = null;
  recoveryPanelKey = "";
  sourceIndexArtifact = null;
  selectedProjectSource = "";
}

async function openProject(project) {
  pilotReviewRunKey = "";
  $("pilot-checks").dataset.checkFieldsKey = "";
  const projectChanged = activeProject?.id !== project.id;
  if (projectChanged && session) resetSession();
  if (projectChanged) {
    g2RepositoryLoadGeneration += 1;
    resetProjectForms();
    $("g0-state").value = "";
    $("g0-target-repository").value = "";
    $("g0-target-repository-reviewed").checked = false;
    $("g1-design").value = "";
    $("g1-pilot-area").value = "";
    $("g1-pilot-process").value = "";
    $("g1-planned-areas").value = "";
    $("g1-process-register").value = "";
    $("handoff-contract").value = "";
    $("handoff-summary").replaceChildren();
    handoffRegisterTitles = null;
    $("handoff-target-repository").value = "";
    $("handoff-language-ids").value = "";
    $("handoff-root-key").value = "";
    $("handoff-root-value").value = "";
    $("handoff-contract-reviewed").checked = false;
    $("handoff-repository-confirmed").checked = false;
    $("handoff-empty-confirmed").checked = false;
    $("g2-language-ids").value = "";
    $("g2-root-key").value = "";
    $("g2-root-value").value = "";
    $("g2-smoke-symbol").value = "";
    handoffRepositoryId = "";
  }
  activeProject = project;
  focusedStage = null;
  activeRun = null;
  projectRuns = [];
  sourceEntries = [];
  expansionEvidence = null;
  l0Evidence = null;
  consolidationEvidence = null;
  q4Evidence = null;
  q5Evidence = null;
  deliveryEvidence = null;
  deliverySupport = null;
  selectedExpansionArea = "";
  expansionAreaDirty = false;
  workflowEvidenceError = "";
  workspaceReady = false;
  workspaceError = "";
  showView("workspace");
  $("project-status").textContent = "Öppnar projektarbetsytan …";
  try {
    const [runs] = await Promise.all([loadRuns(project.id), loadProjectSources(project.id)]);
    projectRuns = runs;
    if (projectRuns.length) {
      activeRun = await request(
        `/v1/projects/${encodeURIComponent(project.id)}/ims/runs/${encodeURIComponent(projectRuns[0].id)}`
      );
      await restoreCurrentEvidence();
    }
    workspaceReady = true;
    $("project-status").textContent = "";
    renderProjectWorkspace();
  } catch (error) {
    workspaceError = error.message;
    $("project-status").textContent = `Projektet kunde inte öppnas: ${error.message}`;
    renderProjectWorkspace();
  }
}

async function openRun(runId) {
  if (!activeProject) return;
  pilotReviewRunKey = "";
  $("pilot-checks").dataset.checkFieldsKey = "";
  if (activeRun?.id !== runId) resetProjectForms();
  $("project-status").textContent = "Hämtar körning …";
  try {
    activeRun = await request(
      `/v1/projects/${encodeURIComponent(activeProject.id)}/ims/runs/${encodeURIComponent(runId)}`
    );
    workspaceReady = true;
    focusedStage = null;
    await restoreCurrentEvidence();
    $("project-status").textContent = "";
    renderProjectWorkspace();
  } catch (error) {
    workspaceError = error.message;
    $("project-status").textContent = `Körningen kunde inte öppnas: ${error.message}`;
  }
}

function openProjectCreate() {
  $("project-create-status").textContent = "";
  $("project-create").showModal?.();
  $("project-name").focus();
}

$("project-new").addEventListener("click", openProjectCreate);
$("library-new").addEventListener("click", openProjectCreate);
$("empty-new").addEventListener("click", openProjectCreate);
$("project-create-cancel").addEventListener("click", () => $("project-create").close?.());

$("project-create-form").addEventListener("submit", async event => {
  event.preventDefault();
  const name = $("project-name").value.trim();
  const description = $("project-scope").value.trim();
  if (!name) return;
  const signature = JSON.stringify({ name, description });
  if (!pendingProjectCreate || pendingProjectCreate.signature !== signature) {
    pendingProjectCreate = { signature, key: randomId() };
  }
  $("project-create-submit").disabled = true;
  $("project-create-status").textContent = "Skapar projekt …";
  try {
    const project = await request("/v1/projects", {
      method: "POST",
      headers: { "Idempotency-Key": pendingProjectCreate.key },
      body: JSON.stringify({ name, description })
    });
    pendingProjectCreate = null;
    $("project-create").close?.();
    $("project-name").value = "";
    $("project-scope").value = "";
    await refreshProjects();
    await openProject(project);
  } catch (error) {
    $("project-create-status").textContent = `Projektet kunde inte skapas: ${error.message}. Försök igen; samma idempotensnyckel används.`;
  } finally {
    $("project-create-submit").disabled = false;
  }
});

$("project-create").addEventListener("cancel", () => { pendingProjectCreate = null; });

function g0DraftFromParameters(p, unread) {
  const lines = [
    `Uppdrag: visuellt ledningssystem för ${p.orgName} (${p.standards}).`,
    `Underlag: ${p.fileCount} filer i mappen, ${p.extracted} lästa.`,
    `Språk: primärt ${p.primaryLocale}, sekundärt ${p.secondaryLocale}.`,
    `Processregister: ${p.processRegister}`,
    `Styrdokument: ${p.governanceDoc}`,
    `Pilotområde (förslag): ${p.pilotArea}. Skrivning sker först efter pilotgranskning.`,
    "",
    "Agentens antaganden – stäm av med verksamheten:",
    ...p.notes.map(note => `- ${note}`)
  ];
  if (unread.length) lines.push("", `Filer som inte kunde läsas (${unread.length}): ${unread.slice(0, 8).map(u => u.file).join(", ")}${unread.length > 8 ? " …" : ""}`);
  return lines.join("\n");
}

async function importFromFolder(folderPath) {
  $("plan-import-submit").disabled = true;
  $("plan-import-status").textContent = "Läser alla dokument i mappen … det kan ta en stund för stora mappar.";
  try {
    const imported = await request(
      `/v1/projects/${encodeURIComponent(activeProject.id)}/ims/folder-import`,
      { method: "POST", body: JSON.stringify({ path: folderPath }) }
    );
    const now = Date.now();
    await saveSourceIndex(activeProject.id, imported.sources.map(source => ({
      sourceId: source.sourceId, name: source.name, kind: source.kind,
      sha256: source.sha256, size: source.size, importedAtMs: now
    })));
    const result = await request(`/v1/projects/${encodeURIComponent(activeProject.id)}/ims/runs`, {
      method: "POST",
      body: JSON.stringify({
        runId: randomId(),
        planSourceId: imported.planSourceId,
        sourceIds: imported.sourceIds
      })
    });
    $("folder-path").value = "";
    await refreshProjects();
    [projectRuns] = await Promise.all([
      loadRuns(activeProject.id), loadProjectSources(activeProject.id)
    ]);
    activeRun = result;
    focusedStage = null;
    await saveArtifact(activeProject.id, `G1-DRAFT-${result.id}.json`, JSON.stringify(imported.g1Draft));
    await restoreCurrentEvidence();
    if (!$("g0-state").value) {
      $("g0-state").value = g0DraftFromParameters(imported.parameters, imported.unread);
      $("g0-target-repository").value = `${imported.parameters.orgName} IMS`;
    }
    $("project-status").textContent = "";
    renderProjectWorkspace();
  } catch (error) {
    $("plan-import-status").textContent = `Mappen kunde inte läsas: ${error.message}`;
  } finally {
    $("plan-import-submit").disabled = false;
  }
}

$("folder-browse").addEventListener("click", async () => {
  $("folder-browse").disabled = true;
  $("plan-import-status").textContent = "Välj mappen i dialogrutan som öppnas …";
  try {
    const picked = await request("/v1/system/pick-folder", { method: "POST", body: "{}" });
    if (picked.path) $("folder-path").value = picked.path;
    $("plan-import-status").textContent = picked.path ? "" : "Ingen mapp valdes.";
  } catch (error) {
    $("plan-import-status").textContent = error.message;
  } finally {
    $("folder-browse").disabled = false;
  }
});

$("plan-import-form").addEventListener("submit", async event => {
  event.preventDefault();
  if (!activeProject) return;
  const folderPath = $("folder-path").value.trim();
  if (folderPath) {
    await importFromFolder(folderPath);
    return;
  }
  const planFile = $("plan-file").files?.[0];
  if (!planFile) {
    $("plan-import-status").textContent = "Ange en mapp, eller välj en ifylld plan, innan du startar G0.";
    return;
  }
  const supportFiles = [...($("plan-support-files").files || [])];
  const files = [planFile, ...supportFiles];
  $("plan-import-submit").disabled = true;
  $("plan-import-status").textContent = "Sparar oföränderliga dokumentversioner …";
  const attemptKey = `initial:${activeProject.id}`;
  let attempt = uploadAttempts.get(attemptKey);
  const signature = fileSignature(activeProject.id, files, "initial");
  if (!attempt || attempt.signature !== signature) {
    attempt = {
      signature,
      runId: randomId(),
      documents: files.map((file, index) => ({
        id: randomId(), file, kind: index === 0 ? "plan" : "source", text: null, entry: null
      }))
    };
    uploadAttempts.set(attemptKey, attempt);
  }
  try {
    attempt.documents[0].text ??= await readTextFile(planFile);
    const placeholders = unresolvedPlanPlaceholders(attempt.documents[0].text);
    if (placeholders.length) {
      $("plan-import-status").textContent =
        `Fyll i eller ta bort platshållarna från mallen innan utgångspunkten låses: ${placeholders.map(name => `{{${name}}}`).join(", ")}.`;
      return;
    }
    for (const document of attempt.documents) {
      document.text ??= await readTextFile(document.file);
      const source = await request(
        `/v1/projects/${encodeURIComponent(activeProject.id)}/sources/${encodeURIComponent(document.id)}`,
        { method: "PUT", body: document.text, headers: { "Content-Type": "text/plain; charset=utf-8" } }
      );
      document.entry = {
        sourceId: source.source_id,
        name: document.file.name,
        kind: document.kind,
        sha256: source.sha256,
        size: new TextEncoder().encode(document.text).byteLength,
        importedAtMs: Date.now()
      };
      await saveSourceIndex(activeProject.id, [document.entry]);
    }
    const result = await request(`/v1/projects/${encodeURIComponent(activeProject.id)}/ims/runs`, {
      method: "POST",
      body: JSON.stringify({
        runId: attempt.runId,
        planSourceId: attempt.documents[0].id,
        sourceIds: attempt.documents.slice(1).map(document => document.id)
      })
    });
    uploadAttempts.delete(attemptKey);
    $("plan-file").value = "";
    $("plan-support-files").value = "";
    await refreshProjects();
    [projectRuns] = await Promise.all([
      loadRuns(activeProject.id), loadProjectSources(activeProject.id)
    ]);
    activeRun = result;
    focusedStage = null;
    await restoreCurrentEvidence();
    $("project-status").textContent = "";
    renderProjectWorkspace();
  } catch (error) {
    $("plan-import-status").textContent =
      `Utgångspunkten kunde inte sparas: ${error.message}. Underlag som redan sparats behålls; försök igen med samma filer.`;
  } finally {
    $("plan-import-submit").disabled = false;
  }
});

$("add-sources-form").addEventListener("submit", async event => {
  event.preventDefault();
  if (!activeProject) return;
  const files = [...($("additional-files").files || [])];
  if (!files.length) {
    $("additional-status").textContent = "Välj minst ett textunderlag.";
    return;
  }
  const kind = $("additional-kind").value;
  $("additional-status").textContent = "Sparar underlag …";
  try {
    await uploadProjectFiles(activeProject.id, files, kind, `additional:${activeProject.id}`);
    $("additional-files").value = "";
    await loadProjectSources(activeProject.id);
    $("additional-status").textContent = "Underlaget är sparat. Det ingår först i nästa nya körning.";
    renderProjectWorkspace();
  } catch (error) {
    $("additional-status").textContent = `Underlaget kunde inte sparas: ${error.message}`;
  }
});

async function saveArtifact(projectId, name, text) {
  const current = await readArtifact(projectId, name);
  return request(`/v1/projects/${encodeURIComponent(projectId)}/artifacts/${encodeURIComponent(name)}`, {
    method: "PUT",
    body: JSON.stringify({ revision: current?.revision || "new", text })
  });
}

async function approveGate(gate, actor, artifactName, text, nextPhase) {
  if (!activeProject || !activeRun) return;
  const button = gate === "g0" ? $("g0-submit") : $("g1-submit");
  button.disabled = true;
  $("project-status").textContent = `Sparar ${artifactName} och beslut …`;
  try {
    const artifact = await saveArtifact(activeProject.id, artifactName, text);
    const evidence = [...activeRun.gateEvidence];
    if (!evidence.some(item => item.gate === gate && item.artifactName === artifactName
        && item.artifactRevision === artifact.revision)) {
      evidence.push({ gate, artifactName, artifactRevision: artifact.revision });
    }
    const decision = {
      id: randomId(), gate, actor, outcome: "accepted", decidedAtMs: Date.now(),
      ...(gate === "g1" ? { artifactRevision: artifact.revision } : {})
    };
    const updated = await request(
      `/v1/projects/${encodeURIComponent(activeProject.id)}/ims/runs/${encodeURIComponent(activeRun.id)}`,
      {
        method: "PATCH",
        body: JSON.stringify({
          expectedRevision: activeRun.revision,
          phase: nextPhase,
          status: "in_progress",
          targetRepositoryId: activeRun.targetRepositoryId,
          gateEvidence: evidence,
          decisions: [...activeRun.decisions, decision],
          ...(activeRun.g2Setup ? { g2Setup: activeRun.g2Setup } : {}),
          ...(activeRun.pilotEvidence ? { pilotEvidence: activeRun.pilotEvidence } : {}),
          generatedModels: activeRun.generatedModels
        })
      }
    );
    activeRun = updated;
    projectRuns = await loadRuns(activeProject.id);
    focusedStage = null;
    $("project-status").textContent = "";
    renderProjectWorkspace();
  } catch (error) {
    const failure = `Beslutet gick inte igenom: ${error.message}.`;
    try {
      activeRun = await request(
        `/v1/projects/${encodeURIComponent(activeProject.id)}/ims/runs/${encodeURIComponent(activeRun.id)}`
      );
      let historyError = "";
      try {
        projectRuns = await loadRuns(activeProject.id);
      } catch (refreshError) {
        historyError = refreshError.message;
      }
      renderProjectWorkspace();
      const accepted = activeRun.phase === nextPhase &&
        activeRun.gateEvidence.some(item =>
          item.gate === gate && item.artifactName === artifactName) &&
        activeRun.decisions.some(item =>
          item.gate === gate && item.actor === actor && item.outcome === "accepted");
      $("project-status").textContent = accepted
        ? `Servern sparade beslutet, men svaret avbröts. Aktuellt läge har lästs om.${historyError ? ` Historiken kunde inte uppdateras: ${historyError}.` : ""}`
        : `${failure} Underlaget kan redan vara sparat; grinden är inte markerad som godkänd.`;
    } catch (refreshError) {
      $("project-status").textContent =
        `${failure} Underlaget kan redan vara sparat. Aktuellt grindläge kunde inte verifieras: ${refreshError.message}.`;
    }
  } finally {
    button.disabled = false;
  }
}

$("handoff-contract").addEventListener("input", () => {
  renderHandoffSummary();
  renderHandoffPrepared();
});

$("handoff-target-repository").addEventListener("change", () => {
  handoffRepositoryId = $("handoff-target-repository").value === NEW_REPOSITORY ? "" : $("handoff-target-repository").value;
  syncNewRepositoryUi();
  // A different repository has different languages; they are looked up again.
  void handoffAutofill();
});

// Called when the handoff is saved with "Skapa nytt repository" chosen.
async function createHandoffRepository() {
  const name = $("handoff-new-repository-name").value.trim();
  const { primary, secondary } = handoffLocales();
  if (!name) throw new Error("Ange ett namn på det nya repositoryt.");
  if (!primary) throw new Error("Välj ett standardspråk.");
  if (secondary === primary) throw new Error("Standardspråket och andra språket måste vara olika.");
  $("project-status").textContent = `Skapar repositoryt "${name}" i 2c8 …`;
  const created = await request("/simple/create-repository", {
    method: "POST",
    body: JSON.stringify({ name, primaryLocale: primary, ...(secondary ? { secondaryLocale: secondary } : {}) })
  });
  handoffRepositoryId = created.id;
  await ensureG2Repositories({ autofill: false });
  $("handoff-target-repository").value = created.id;
  handoffRepositoryId = created.id;
  syncNewRepositoryUi();
  await resolveHandoffLanguages(activeRun, { fromRepository: true });
  // JAIne made it a moment ago: it is the right repository, and it is empty.
  $("handoff-repository-confirmed").checked = true;
  $("handoff-empty-confirmed").checked = true;
  $("handoff-autofill-status").textContent =
    `${created.created ? "Repositoryt skapades" : "Repositoryt fanns redan"} i 2c8.`;
  return created;
}

$("handoff-retry-repositories").addEventListener("click", () => {
  void ensureG2Repositories();
});

for (const event of ["input", "change"]) {
  $("g2-form").addEventListener(event, updateG2ApprovalButton);
}

function workflowRunUpdate(phase, targetRepositoryId, g2Setup, gateEvidence, decisions) {
  return {
    expectedRevision: activeRun.revision,
    phase,
    status: "in_progress",
    targetRepositoryId,
    gateEvidence,
    decisions,
    g2Setup,
    ...(activeRun.pilotEvidence ? { pilotEvidence: activeRun.pilotEvidence } : {}),
    generatedModels: activeRun.generatedModels
  };
}

async function patchWorkflowRun(update, applied, savedMessage) {
  const projectId = activeProject.id;
  const runId = activeRun.id;
  const revision = activeRun.revision;
  const stillCurrent = () => activeProject?.id === projectId && activeRun?.id === runId
    && activeRun.revision === revision;
  try {
    const updated = await request(
      `/v1/projects/${encodeURIComponent(projectId)}/ims/runs/${encodeURIComponent(runId)}`,
      { method: "PATCH", body: JSON.stringify(update) }
    );
    if (!stillCurrent()) return false;
    const runs = await loadRuns(projectId);
    if (!stillCurrent()) return false;
    activeRun = updated;
    projectRuns = runs;
    projectRunSummaries.set(projectId, { run: projectRuns[0] || null });
    renderProjectLibrary();
    focusedStage = null;
    $("project-status").textContent = savedMessage;
    renderProjectWorkspace();
    $("project-status").textContent = "";
    return true;
  } catch (error) {
    const failure = error.message;
    if (!stillCurrent()) return false;
    try {
      const current = await request(
        `/v1/projects/${encodeURIComponent(projectId)}/ims/runs/${encodeURIComponent(runId)}`
      );
      if (!stillCurrent()) return false;
      let historyError = "";
      try {
        const runs = await loadRuns(projectId);
        if (!stillCurrent()) return false;
        projectRuns = runs;
        projectRunSummaries.set(projectId, { run: projectRuns[0] || null });
        renderProjectLibrary();
      } catch (refreshError) {
        if (!stillCurrent()) return false;
        historyError = refreshError.message;
      }
      activeRun = current;
      // A refused save must not wipe what the person has ticked in G2.
      const kept = applied(current) ? null : keepG2Inputs();
      renderProjectWorkspace();
      if (kept) kept();
      $("project-status").textContent = applied(activeRun)
        ? `Servern sparade ändringen, men svaret avbröts. Aktuellt läge har lästs om.${historyError ? ` Historiken kunde inte uppdateras: ${historyError}.` : ""}`
        : `Körningen uppdaterades inte: ${failure}. Läs om läget och försök igen.${historyError ? ` Historiken kunde inte uppdateras: ${historyError}.` : ""}`;
    } catch (refreshError) {
      if (!stillCurrent()) return false;
      $("project-status").textContent =
        `Körningen kunde inte verifieras efter felet "${failure}": ${refreshError.message}. Läs om projektet innan du försöker igen.`;
    }
    return false;
  }
}

$("handoff-form").addEventListener("submit", async event => {
  event.preventDefault();
  if (!activeProject || !activeRun || activeRun.phase !== "handoff") return;
  const button = $("handoff-submit");
  button.disabled = true;
  try {
    // Not every process hands something over to another one; an empty text is a valid answer.
    const none = !$("handoff-contract").value.trim();
    const handoffContract = none ? "Inga överlämningar mellan processerna." : $("handoff-contract").value.trim();
    if (utf8Length(handoffContract) > 16384 || /[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f-\u009f]/.test(handoffContract)) {
      throw new Error("Texten får vara högst 16 KiB och får inte innehålla kontrolltecken.");
    }
    const parsed = none ? { rows: [], problems: [] } : parseDeliverables(handoffContract, handoffRegisterTitles);
    if (parsed.problems.length) throw new Error(parsed.problems.join(" "));
    const contractRows = parsed.rows;
    if ($("handoff-target-repository").value === NEW_REPOSITORY) {
      validateDocumentRoot($("handoff-root-key").value, $("handoff-root-value").value);
      await createHandoffRepository();
    }
    const targetRepositoryId = $("handoff-target-repository").value;
    const selectedRepository = availableRepositories.find(repo => repo.id === targetRepositoryId);
    if (!selectedRepository) throw new Error("Välj ett målrepository från den hämtade 2c8-listan.");
    if (!$("handoff-repository-confirmed").checked || !$("handoff-empty-confirmed").checked) {
      throw new Error("JAIne har inte kunnat bekräfta att målrepositoryt finns och är tomt. Välj ett annat repository eller skapa ett nytt under Justera själv");
    }
    const { documentRootKey, documentRootValue } = validateDocumentRoot(
      $("handoff-root-key").value, $("handoff-root-value").value
    );
    const setup = {
      repositoryConfirmed: true,
      emptyRepositoryConfirmed: true,
      languageIds: parseLanguageIds($("handoff-language-ids").value),
      documentRootKey,
      documentRootValue,
      smokeSymbolId: null,
      smokeLinkVerified: false,
      allLanguagesVerified: false,
      fixtureRemoved: false,
      writeScopeLocked: false,
      writeScopeRepositoryId: targetRepositoryId
    };
    const designRef = activeRun.gateEvidence.filter(item =>
      item.gate === "g1" && item.artifactName === "G1-DESIGN.md").at(-1);
    if (!designRef) throw new Error("Den godkända G1-designrevisionen saknas.");
    const artifact = {
      version: none ? 2 : 3,
      projectId: activeProject.id,
      runId: activeRun.id,
      targetRepositoryId,
      g1DesignRevision: designRef.artifactRevision,
      handoffContract,
      contractRows,
      reviewed: true,
      setup
    };
    $("project-status").textContent = "Sparar handoff-underlag och låser målrepositoryt för G2 …";
    const name = `HANDOFF-${activeRun.id}.json`;
    const saved = await saveArtifact(activeProject.id, name, JSON.stringify(artifact, null, 2));
    const updated = workflowRunUpdate("g2", targetRepositoryId, setup,
      appendGateEvidence([...activeRun.gateEvidence], "handoff", name, saved.revision), [...activeRun.decisions]);
    await patchWorkflowRun(updated,
      run => run.phase === "g2" && run.targetRepositoryId === targetRepositoryId
        && JSON.stringify(run.g2Setup) === JSON.stringify(setup),
      "Överlämningen är sparad. G2 är redo för testet av dokumentlänken.");
  } catch (error) {
    $("project-status").textContent = `Överlämningen kunde inte sparas: ${error.message}`;
  } finally {
    button.disabled = false;
  }
});

$("g2-form").addEventListener("submit", async event => {
  event.preventDefault();
  await saveG2Progress();
});

async function saveG2Progress() {
  if (!activeProject || !activeRun || activeRun.phase !== "g2") return false;
  const button = $("g2-save");
  button.disabled = true;
  $("g2-status").textContent = "Sparar G2-framsteg …";
  try {
    const targetRepositoryId = activeRun.targetRepositoryId;
    if (!targetRepositoryId || !workflowUuidPattern.test(targetRepositoryId)) {
      throw new Error("Körningen saknar ett giltigt målrepository. Läs om projektet.");
    }
    const setup = readG2SetupFromForm(targetRepositoryId);
    const artifact = {
      version: 1,
      projectId: activeProject.id,
      runId: activeRun.id,
      targetRepositoryId,
      setup
    };
    const saved = await saveArtifact(activeProject.id, "G2-REPOSITORY.json",
      JSON.stringify(artifact, null, 2));
    const evidence = [...activeRun.gateEvidence];
    if (!evidence.some(item => item.gate === "g2"
        && item.artifactName === "G2-REPOSITORY.json" && item.artifactRevision === saved.revision)) {
      evidence.push({ gate: "g2", artifactName: "G2-REPOSITORY.json", artifactRevision: saved.revision });
    }
    const updated = workflowRunUpdate("g2", targetRepositoryId, setup, evidence,
      [...activeRun.decisions]);
    const applied = await patchWorkflowRun(updated,
      run => run.phase === "g2" && run.g2Setup
        && JSON.stringify(run.g2Setup) === JSON.stringify(setup)
        && run.gateEvidence.some(item => item.gate === "g2"
          && item.artifactName === "G2-REPOSITORY.json" && item.artifactRevision === saved.revision),
      "G2-framsteg sparade.");
    $("g2-status").textContent = "";
    return Boolean(applied);
  } catch (error) {
    $("g2-status").textContent = `G2-framsteg kunde inte sparas: ${error.message}`;
    return false;
  } finally {
    button.disabled = false;
  }
}

function g2SmokePath() {
  return `/v1/projects/${encodeURIComponent(activeRun.projectId)}/ims/runs/${encodeURIComponent(activeRun.id)}/g2-smoke`;
}

// The smoke test steps are shared by the one-click run and the buttons kept for recovery.
async function g2SmokeCreate() {
  $("g2-fixture-removed").checked = false;
  if (!(await saveG2Progress())) throw new Error("G2-framstegen kunde inte sparas först.");
  const created = await request(g2SmokePath(), { method: "POST", body: JSON.stringify({ action: "create" }) });
  $("g2-smoke-symbol").value = created.symbolId;
  // verify_document_links reads every language back, so its verdict is the check of all languages.
  $("g2-smoke-link-verified").checked = created.linkVerified === true;
  $("g2-languages-verified").checked = created.linkVerified === true;
  updateG2ApprovalButton();
  await saveG2Progress();
  return created;
}

async function g2SmokeCleanup() {
  const cleaned = await request(g2SmokePath(), { method: "POST", body: JSON.stringify({ action: "cleanup" }) });
  if (cleaned.status === "removed") {
    $("g2-fixture-removed").checked = true;
    updateG2ApprovalButton();
  }
  return cleaned;
}

$("g2-smoke-create").addEventListener("click", async () => {
  if (!activeProject || !activeRun || activeRun.phase !== "g2") return;
  const status = $("g2-smoke-status");
  if (!$("g2-repository-confirmed").checked || !$("g2-empty-confirmed").checked) {
    status.textContent = "Bekräfta först att repositoryt är rätt och att det inte har några modeller.";
    return;
  }
  $("g2-smoke-create").disabled = true;
  status.textContent = "Sparar G2 och kör smoketestet i 2c8 …";
  try {
    const created = await g2SmokeCreate();
    status.textContent = `${created.steps.join(" ")} Rensa bort smoketestet när du är klar.`;
  } catch (error) {
    status.textContent = `Smoketestet kunde inte köras: ${error.message}`;
  } finally {
    $("g2-smoke-create").disabled = false;
  }
});

$("g2-smoke-cleanup").addEventListener("click", async () => {
  if (!activeProject || !activeRun || activeRun.phase !== "g2") return;
  const status = $("g2-smoke-status");
  $("g2-smoke-cleanup").disabled = true;
  status.textContent = "Rensar bort smoketestet i 2c8 …";
  try {
    const cleaned = await g2SmokeCleanup();
    if (cleaned.status === "removed") {
      status.textContent = `${cleaned.steps.join(" ")} JAIne läste in repositoryt igen. Inget finns kvar med testets titel.`;
    } else {
      status.textContent = `Rensningen blev inte komplett. Kvar: ${cleaned.leftovers.join(", ")}. Ta bort resten i Modeling Tool.`;
    }
  } catch (error) {
    status.textContent = `Smoketestet kunde inte rensas bort: ${error.message}`;
  } finally {
    $("g2-smoke-cleanup").disabled = false;
  }
});

// One click: check the repository and the write lock, run the smoke test, remove it again and
// save what was found. The person only approves the result.
let g2AutoRunning = false;

async function runG2Auto() {
  const run = activeRun;
  if (!activeProject || !run || run.phase !== "g2" || g2AutoRunning) return;
  g2AutoRunning = true;
  $("g2-auto-start").disabled = true;
  const current = () => activeRun?.id === run.id;
  const smoke = $("g2-smoke-status");
  smoke.textContent = "";
  try {
    busy("g2-auto-status", "Kontrollerar målrepositoryt och skrivlåset i 2c8 …");
    await runG2Check({ force: true });
    if (!current()) return;
    if (!["g2-repository-confirmed", "g2-empty-confirmed", "g2-scope-locked"].every(id => $(id).checked)) {
      finished("g2-auto-status", "Kontrollerna kunde inte slutföras: repositoryt eller skrivlåset är inte godkänt. Läs resultatet nedan, rätta det och kör kontrollerna igen.");
      return;
    }
    busy("g2-auto-status", "Kör smoketestet: skapar en tillfällig modell och länkar ett testdokument …");
    let created;
    try {
      created = await g2SmokeCreate();
    } catch (error) {
      // A half-made fixture must not stay behind; the cleanup reads back what exists.
      await g2SmokeCleanup().catch(() => {});
      throw error;
    }
    if (!current()) return;
    busy("g2-auto-status", "Rensar bort smoketestet i 2c8 …");
    const cleaned = await g2SmokeCleanup();
    if (!current()) return;
    smoke.textContent = [...created.steps, ...cleaned.steps].join(" ");
    if (cleaned.status !== "removed") {
      finished("g2-auto-status", `Rensningen av smoketestet blev inte komplett. Kvar: ${cleaned.leftovers.join(", ")}. Ta bort resten i Modeling Tool och kör kontrollerna igen.`);
      return;
    }
    await saveG2Progress();
    if (!current()) return;
    finished("g2-auto-status", created.linkVerified === true
      ? "Klart: repositoryt, skrivlåset och dokumentlänken är kontrollerade och smoketestet är borttaget. Godkänn G2 för att gå vidare till piloten."
      : "Kontrollen av dokumentlänken misslyckades: länken godkändes inte för alla språk. Smoketestet är borttaget. Kontrollera dokumentroten och kör kontrollerna igen.");
  } catch (error) {
    if (current()) finished("g2-auto-status", `Kontrollerna kunde inte slutföras: ${error.message}`);
  } finally {
    g2AutoRunning = false;
    $("g2-auto-start").disabled = false;
  }
}

$("g2-auto-start").addEventListener("click", runG2Auto);

$("g2-approve").addEventListener("click", async () => {
  if (!activeProject || !activeRun || activeRun.phase !== "g2") return;
  const button = $("g2-approve");
  button.disabled = true;
  $("g2-status").textContent = "Sparar G2-evidens och konsultbeslut …";
  try {
    const targetRepositoryId = activeRun.targetRepositoryId;
    const setup = readG2SetupFromForm(targetRepositoryId);
    if (!g2FormIsComplete()) {
      throw new Error("Fyll i och bekräfta alla G2-kontroller innan du godkänner.");
    }
    const artifact = {
      version: 1,
      projectId: activeProject.id,
      runId: activeRun.id,
      targetRepositoryId,
      setup
    };
    const saved = await saveArtifact(activeProject.id, "G2-REPOSITORY.json",
      JSON.stringify(artifact, null, 2));
    const evidence = [...activeRun.gateEvidence];
    if (!evidence.some(item => item.gate === "g2"
        && item.artifactName === "G2-REPOSITORY.json" && item.artifactRevision === saved.revision)) {
      evidence.push({ gate: "g2", artifactName: "G2-REPOSITORY.json", artifactRevision: saved.revision });
    }
    const decision = {
      id: randomId(), gate: "g2", actor: "consultant", outcome: "accepted", decidedAtMs: Date.now()
    };
    const updated = workflowRunUpdate("pilot", targetRepositoryId, setup, evidence,
      [...activeRun.decisions, decision]);
    const applied = await patchWorkflowRun(updated,
      run => run.phase === "pilot" && run.g2Setup
        && JSON.stringify(run.g2Setup) === JSON.stringify(setup)
        && run.gateEvidence.some(item => item.gate === "g2"
          && item.artifactName === "G2-REPOSITORY.json" && item.artifactRevision === saved.revision)
        && run.decisions.some(item => item.gate === "g2"
          && item.actor === "consultant" && item.outcome === "accepted"),
      "G2 godkänd. Körningen fortsätter till pilot.");
    $("g2-status").textContent = applied ? "G2 godkänd. Körningen fortsätter till pilot." : "";
  } catch (error) {
    $("g2-status").textContent = `G2 kunde inte godkännas: ${error.message}`;
  } finally {
    button.disabled = false;
    updateG2ApprovalButton();
  }
});

async function savePilotState(evidence, status, decision = null) {
  const projectId = activeProject.id;
  const runId = activeRun.id;
  const revision = activeRun.revision;
  const targetRepositoryId = activeRun.targetRepositoryId;
  if (!targetRepositoryId || !workflowUuidPattern.test(targetRepositoryId)) {
    throw new Error("Körningen saknar ett giltigt målrepository. Läs om projektet.");
  }
  const artifact = {
    version: 2,
    projectId,
    runId,
    targetRepositoryId,
    evidence
  };
  const saved = await saveArtifact(projectId, "PILOT-DELIVERY.json",
    JSON.stringify(artifact, null, 2));
  if (activeProject?.id !== projectId || activeRun?.id !== runId || activeRun.revision !== revision) {
    throw new Error("Körningen ändrades medan underlaget sparades. Läs om läget innan du fortsätter.");
  }
  const gateEvidence = [...activeRun.gateEvidence, {
    gate: "g3",
    artifactName: "PILOT-DELIVERY.json",
    artifactRevision: saved.revision
  }];
  const consultantDecision = status === "submitted" ? {
    id: randomId(), gate: "g3", actor: "consultant", outcome: "accepted",
    decidedAtMs: Date.now(), artifactRevision: saved.revision
  } : null;
  const decisions = [...activeRun.decisions, ...[consultantDecision, decision].filter(Boolean)];
  return patchWorkflowRun({
    expectedRevision: activeRun.revision,
    phase: status === "accepted" ? "expansion" : "pilot",
    status: status === "submitted" ? "waiting_for_user"
      : status === "rejected" ? "needs_correction" : "in_progress",
    targetRepositoryId,
    gateEvidence,
    decisions,
    g2Setup: activeRun.g2Setup,
    pilotEvidence: evidence,
    generatedModels: activeRun.generatedModels
  }, run => {
    if (status === "accepted") {
      return run.phase === "expansion" && run.status === "in_progress"
        && run.decisions.some(item => item.gate === "g3"
          && item.actor === "business_specialist" && item.outcome === "accepted");
    }
    if (status === "submitted") {
      return run.phase === "pilot" && run.status === "waiting_for_user"
        && run.decisions.some(item => item.gate === "g3" && item.actor === "consultant"
          && item.outcome === "accepted" && item.artifactRevision === saved.revision)
        && run.pilotEvidence && JSON.stringify(run.pilotEvidence) === JSON.stringify(evidence);
    }
    if (status === "rejected") {
      return run.phase === "pilot" && run.status === "needs_correction"
        && run.decisions.some(item => item.gate === "g3"
          && item.actor === "business_specialist" && item.outcome === "rejected");
    }
    return run.phase === "pilot" && run.status === "in_progress"
      && run.pilotEvidence && JSON.stringify(run.pilotEvidence) === JSON.stringify(evidence);
  }, status === "accepted" ? "Piloten godkänd. Körningen fortsätter till expansion."
    : status === "submitted" ? "Piloten skickad till verksamheten. Modellskrivningar är pausade."
      : status === "rejected" ? "Avslaget är sparat. Pilotens modellskrivningar är pausade."
        : "Pilotframsteg sparade.");
}

async function saveWorkflowArtifactCheckpoint(gate, artifactName, artifact, options = {}) {
  const projectId = activeProject.id;
  const runId = activeRun.id;
  const revision = activeRun.revision;
  const saved = await saveArtifact(projectId, artifactName, JSON.stringify(artifact, null, 2));
  if (activeProject?.id !== projectId || activeRun?.id !== runId || activeRun.revision !== revision) {
    throw new Error("Körningen ändrades medan underlaget sparades. Läs om läget innan du fortsätter.");
  }
  const gateEvidence = appendGateEvidence(
    [...activeRun.gateEvidence], gate, artifactName, saved.revision
  );
  const update = workflowRunUpdate(
    options.phase || activeRun.phase,
    activeRun.targetRepositoryId,
    activeRun.g2Setup,
    gateEvidence,
    options.decisions || [...activeRun.decisions]
  );
  update.status = options.status || "in_progress";
  update.generatedModels = options.generatedModels || activeRun.generatedModels;
  const applied = await patchWorkflowRun(
    update,
    options.applied || (run => run.phase === update.phase
      && run.gateEvidence.some(item => item.gate === gate
        && item.artifactName === artifactName && item.artifactRevision === saved.revision)),
    options.message || `${artifactName} sparad.`
  );
  return { saved, applied };
}

function expansionAreaChanged() {
  expansionAreaDirty = true;
  $("expansion-status").textContent = "";
  updatePostWorkflowButtons(true);
}

function activeExpansionArea() {
  if (workflowToolEventsRunId !== activeRun?.id || workflowToolEventsProjectId !== activeRun?.projectId
      || workflowToolEventsError) return null;
  return workflowToolEvents.filter(item => item.tool === "__ims_active_area" && item.storageOrigin === "server")
    .sort((left, right) => left.recordedAtMs - right.recordedAtMs).at(-1)?.area || null;
}

function renderActiveArea() {
  const area = activeExpansionArea();
  $("expansion-active-area").textContent = area
    ? `Aktivt område för skrivningar: ${area}. Modeller och kontroller som chatten registrerar knyts till det.`
    : "Inget aktivt område. Välj ett område och gör det aktivt innan chatten skriver modeller.";
}

$("expansion-activate-area").addEventListener("click", async () => {
  const area = $("expansion-area-select").value;
  if (!activeRun || activeRun.phase !== "expansion" || !area) return;
  const run = activeRun;
  $("expansion-activate-area").disabled = true;
  try {
    await request(`/v1/projects/${encodeURIComponent(run.projectId)}/ims/runs/${encodeURIComponent(run.id)}/active-area`,
      { method: "POST", body: JSON.stringify({ area }) });
    await loadWorkflowToolEvents(run, true);
    $("expansion-status").textContent = `${area} är aktivt område. Starta en ny chatt för området.`;
  } catch (error) {
    $("expansion-status").textContent = `Området kunde inte göras aktivt: ${error.message}`;
  } finally {
    $("expansion-activate-area").disabled = false;
    renderActiveArea();
  }
});

function expansionSelectionChanged() {
  if (expansionAreaDirty) {
    $("expansion-area-select").value = selectedExpansionArea;
    $("expansion-status").textContent = "Spara det aktuella området innan du väljer ett annat.";
    return;
  }
  selectedExpansionArea = $("expansion-area-select").value;
  restoreExpansionAreaForm(
    expansionEvidence?.areas.find(area => area.name === selectedExpansionArea)
  );
  updatePostWorkflowButtons();
}

function updateExpansionDisposition() {
  const outOfScope = $("expansion-disposition").value === "outOfScope";
  $("expansion-completed-fields").hidden = outOfScope;
  $("expansion-out-of-scope-fields").hidden = !outOfScope;
  expansionAreaChanged();
}

async function saveExpansionProgress(areas, message) {
  const plannedAreas = readPlannedAreas();
  const artifact = expansionArtifact(plannedAreas, areas);
  const savedModelIds = expansionModelIds(artifact);
  const generatedModels = mergeGeneratedModels(generatedModelIdsForRun(savedModelIds));
  expansionEvidence = artifact;
  renderExpansionAreaSelector();
  return saveWorkflowArtifactCheckpoint("expansion", "IMS-EXPANSION.json", artifact, {
    generatedModels,
    message,
    applied: run => run.phase === "expansion" && run.status === "in_progress"
      && run.gateEvidence.some(item => item.gate === "expansion"
        && item.artifactName === "IMS-EXPANSION.json")
  });
}

for (const event of ["input", "change"]) {
  $("expansion-workflow").addEventListener(event, event => {
    if (event.target?.id === "expansion-area-select") return;
    if (event.target?.id === "expansion-planned-areas") {
      updatePostWorkflowButtons(true);
      return;
    }
    if (event.target?.id === "expansion-disposition") {
      updateExpansionDisposition();
      return;
    }
    if (event.target?.id === "expansion-reviewed") {
      updatePostWorkflowButtons();
      return;
    }
    renderExpansionModelReviews();
    expansionAreaChanged();
  });
  $("consolidation-workflow").addEventListener(event, () => updatePostWorkflowButtons(true));
  $("l0-workflow").addEventListener(event, () => {
    $("l0-status").textContent = "";
    renderL0NavigationWarnings();
    updatePostWorkflowButtons(true);
  });
  $("q4q5-workflow").addEventListener(event, () => {
    $("q4-status").textContent = "";
    $("q5-status").textContent = "";
    updatePostWorkflowButtons(true);
  });
  $("q4-section").addEventListener(event, () => {
    q4FormDirty = true;
    q4EditRevision += 1;
  });
  $("q5-section").addEventListener(event, () => {
    q5FormDirty = true;
    q5EditRevision += 1;
  });
  $("acceptance-workflow").addEventListener(event, () => {
    $("delivery-status").textContent = "";
    updatePostWorkflowButtons();
  });
}

$("expansion-area-select").addEventListener("change", expansionSelectionChanged);
$("expansion-disposition").addEventListener("change", updateExpansionDisposition);
$("expansion-save-plan").addEventListener("click", async () => {
  if (!activeRun || activeRun.phase !== "expansion") return;
  $("expansion-save-plan").disabled = true;
  $("expansion-status").textContent = "Sparar områdesplanen …";
  try {
    if (expansionAreaDirty) {
      throw new Error("Spara det aktuella området innan du ändrar eller sparar områdesplanen.");
    }
    const saved = await saveExpansionProgress(expansionEvidence?.areas || [], "Områdesplan sparad.");
    $("expansion-status").textContent = saved.applied
      ? "Områdesplanen är sparad i den här körningen." : "";
  } catch (error) {
    $("expansion-status").textContent = `Områdesplanen kunde inte sparas: ${error.message}`;
  } finally {
    updatePostWorkflowButtons();
  }
});

$("expansion-save-area").addEventListener("click", async () => {
  if (!activeRun || activeRun.phase !== "expansion") return;
  $("expansion-save-area").disabled = true;
  $("expansion-status").textContent = "Sparar områdets evidens …";
  try {
    const area = readExpansionArea();
    const areas = [...(expansionEvidence?.areas || []).filter(item => item.name !== area.name), area];
    const plannedAreas = readPlannedAreas();
    areas.sort((left, right) => plannedAreas.indexOf(left.name) - plannedAreas.indexOf(right.name));
    const saved = await saveExpansionProgress(areas, `Området ${area.name} sparat.`);
    expansionAreaDirty = false;
    $("expansion-status").textContent = saved.applied
      ? `Området ${area.name} är sparat. Fortsätt med nästa område.` : "";
  } catch (error) {
    $("expansion-status").textContent = `Området kunde inte sparas: ${error.message}`;
  } finally {
    updatePostWorkflowButtons();
  }
});

function approveExpansion(artifact) {
  const decision = {
    id: randomId(), gate: "expansion", actor: "consultant",
    outcome: "accepted", decidedAtMs: Date.now()
  };
  const generatedModels = mergeGeneratedModels(generatedModelIdsForRun(expansionModelIds(artifact)));
  expansionEvidence = artifact;
  return saveWorkflowArtifactCheckpoint("expansion", "IMS-EXPANSION.json", artifact, {
    phase: "l0",
    decisions: [...activeRun.decisions, decision],
    generatedModels,
    message: "Expansion godkänd. Fortsätt med L0.",
    applied: run => run.phase === "l0" && run.status === "in_progress"
      && run.decisions.some(item => item.gate === "expansion"
        && item.actor === "consultant" && item.outcome === "accepted")
  });
}

// The areas are built and checked by JAIne on the server. The result is kept per run; the person
// only approves it. Names and counts are shown, never model IDs.
const expansionAutoResults = new Map();

function currentExpansionAuto() {
  return activeRun ? expansionAutoResults.get(`${activeRun.projectId}/${activeRun.id}`) || null : null;
}

const EXPANSION_NOT_A_PROBLEM = /^(Inga överlämningar|Området har en enda detaljmodell|Oförändrade egennamn)/;

function expansionAreaResult(area) {
  if (area.disposition === "outOfScope") return `Utanför omfattning: ${area.reason}`;
  const failed = [...area.modelReviews.map(item => item.check), ...area.modelBreakdowns.map(item => item.check), ...area.checks]
    .filter(check => !check.passed && !EXPANSION_NOT_A_PROBLEM.test(check.exception || ""));
  const count = area.detailModelIds.length;
  return `${count} ${count === 1 ? "process" : "processer"}${area.overviewModelId ? " och en översikt" : ""}. ${failed.length ? "Inte godkänd" : "Godkänd"}.`;
}

function fillList(id, texts) {
  $(id).replaceChildren(...texts.map(text => {
    const item = document.createElement("li");
    item.textContent = text;
    return item;
  }));
}

function renderExpansionAuto() {
  const auto = currentExpansionAuto();
  const writable = Boolean(activeRun?.phase === "expansion" && activeRun.status === "in_progress"
    && activeRun.id === projectRuns[0]?.id);
  $("expansion-target-summary").textContent = activeRun?.targetRepositoryId
    ? `Målrepository: ${targetRepositoryName()}.` : "";
  $("expansion-auto-result").hidden = !auto;
  $("expansion-run").hidden = !writable || Boolean(auto?.allPassed);
  $("expansion-run").textContent = auto ? "Kör om och fortsätt där det saknas" : "Bygg och kontrollera områdena";
  $("expansion-auto-approve").disabled = !(writable && auto?.allPassed);
  if (!auto) return;
  $("expansion-auto-areas").replaceChildren(...auto.areas.map(area => {
    const row = document.createElement("tr");
    for (const text of [area.name, expansionAreaResult(area)]) {
      const cell = document.createElement("td");
      cell.textContent = text;
      row.append(cell);
    }
    return row;
  }));
  fillList("expansion-auto-steps", auto.steps || []);
  fillList("expansion-auto-notes", auto.notes || []);
  fillList("expansion-auto-problems", auto.problems || []);
}

const expansionJob = phaseJob({
  path: "expansion-run",
  status: "expansion-auto-status",
  button: "expansion-run",
  working: "JAIne bygger områdena",
  failed: "Områdena kunde inte byggas",
  done: (auto) => auto.allPassed
    ? "Alla områden är byggda och kontrollerade. Granska resultatet och godkänn."
    : "Områdena byggdes, men något måste rättas. Se resultatet nedan.",
  applyResult(run, auto) {
    expansionAutoResults.set(`${run.projectId}/${run.id}`, auto);
    $("expansion-auto-partial").textContent = "";
    renderExpansionAuto();
  },
});

async function loadExpansionAuto(run) {
  const key = `${run.projectId}/${run.id}`;
  if (expansionAutoResults.has(key) || run.phase !== "expansion") return;
  try {
    const artifact = await readArtifact(run.projectId, `EXPANSION-AUTO-${run.id}.json`);
    if (artifact && typeof artifact.text === "string" && activeRun?.id === run.id) {
      const saved = JSON.parse(artifact.text);
      if (Array.isArray(saved.areas)) {
        expansionAutoResults.set(key, saved);
        renderExpansionAuto();
      } else if (saved.state === "partial") {
        const done = Object.keys(saved.builtAreas || {}).length;
        $("expansion-auto-partial").textContent =
          `En tidigare körning stannade efter ${done} byggda områden. Starta igen så fortsätter JAIne med resten.`;
      }
    }
  } catch {
    // No saved result means the areas have not been built yet.
  }
  if (!expansionAutoResults.has(key) && activeRun?.id === run.id) {
    try {
      const job = await request(phaseJobUrl(run, "expansion-run"));
      if (job.state === "running") void expansionJob.watch(run);
      if (job.state === "failed" && activeRun?.id === run.id) {
        $("expansion-auto-partial").textContent = `Senaste körningen avbröts: ${job.error}`;
      }
    } catch {
      // Not running.
    }
  }
}

$("expansion-run").addEventListener("click", async () => {
  if (!activeProject || !activeRun || activeRun.phase !== "expansion" || activeRun.status !== "in_progress") return;
  $("expansion-auto-partial").textContent = "";
  await expansionJob.start(activeRun, { provider: $("provider").value, model: $("model").value.trim(), ...reasoningChoice() });
});

$("expansion-auto-approve").addEventListener("click", async () => {
  const auto = currentExpansionAuto();
  if (!activeProject || !activeRun || activeRun.phase !== "expansion" || !auto?.allPassed) return;
  $("expansion-auto-approve").disabled = true;
  busy("expansion-auto-status", "Sparar godkännandet …");
  try {
    const artifact = expansionArtifact(readPlannedAreas(), auto.areas);
    if (!expansionIsComplete(artifact)) {
      throw new Error("Varje planerat område måste vara byggt eller föreslaget som utanför omfattning.");
    }
    const saved = await approveExpansion(artifact);
    if (saved.applied) finished("expansion-auto-status", "Expansion godkänd. Körningen fortsätter till L0.");
    else finished("expansion-auto-status", "Expansion kunde inte godkännas. Läs om läget och försök igen.");
  } catch (error) {
    finished("expansion-auto-status", `Expansion kunde inte godkännas: ${error.message}`);
    renderExpansionAuto();
  }
});

$("expansion-approve").addEventListener("click", async () => {
  if (!activeRun || activeRun.phase !== "expansion") return;
  $("expansion-approve").disabled = true;
  $("expansion-status").textContent = "Sparar full täckning och konsultens beslut …";
  try {
    const plannedAreas = readPlannedAreas();
    const artifact = expansionArtifact(plannedAreas, expansionEvidence?.areas || []);
    if (!expansionIsComplete(artifact) || !$("expansion-reviewed").checked) {
      throw new Error("Spara och granska varje planerat område innan du godkänner Expansion.");
    }
    const saved = await approveExpansion(artifact);
    $("expansion-status").textContent = saved.applied
      ? "Expansion godkänd. Körningen fortsätter till L0." : "";
  } catch (error) {
    $("expansion-status").textContent = `Expansion kunde inte godkännas: ${error.message}`;
  } finally {
    updatePostWorkflowButtons();
  }
});

function parseProcessModels(value) {
  const items = value.split(/\r?\n/).filter(line => line.trim()).map(line => {
    const parts = line.split("|").map(part => part.trim());
    if (parts.length !== 2 || !parts[0] || !workflowUuidPattern.test(parts[1])) {
      throw new Error("Ange varje process som registerprocess | modell-UUID.");
    }
    return { processTitle: parts[0], modelId: parts[1] };
  });
  if (!items.length || new Set(items.map(item => item.processTitle)).size !== items.length
      || new Set(items.map(item => item.modelId)).size !== items.length) {
    throw new Error("Ange minst en process; varje process och modell får förekomma en gång.");
  }
  return items;
}

function readConsolidationEvidence() {
  return {
    version: 1,
    projectId: activeProject.id,
    runId: activeRun.id,
    targetRepositoryId: targetRepositoryId(),
    processModels: parseProcessModels($("consolidation-process-models").value),
    checks: readToolChecksFromForm("consolidation", checksForLanguages(consolidationChecks))
  };
}

function renderConsolidationEvidence() {
  const current = consolidationEvidence || {};
  $("consolidation-target-summary").textContent = `Målrepository: ${targetRepositoryName()}.`;
  const checks = ensureLanguageCheckFields("consolidation", consolidationChecks, "consolidation-checks");
  $("consolidation-process-models").value = (current.processModels || [])
    .map(item => `${item.processTitle} | ${item.modelId}`).join("\n");
  restoreToolChecks("consolidation", checks, current.checks || []);
  $("consolidation-reviewed").checked = false;
}

$("consolidation-save").addEventListener("click", async () => {
  if (!activeRun || activeRun.phase !== "consolidation") return;
  $("consolidation-save").disabled = true;
  $("consolidation-status").textContent = "Sparar konsolideringen …";
  try {
    const artifact = readConsolidationEvidence();
    consolidationEvidence = artifact;
    const saved = await saveWorkflowArtifactCheckpoint("consolidation", "CONSOLIDATION.json", artifact, {
      message: "Konsolideringen sparad."
    });
    $("consolidation-status").textContent = saved.applied ? "Konsolideringen sparad." : "";
  } catch (error) {
    $("consolidation-status").textContent = `Konsolideringen kunde inte sparas: ${error.message}`;
  } finally {
    updatePostWorkflowButtons();
  }
});

// Consolidation is done by JAIne on the server. The result is kept per run; the person only approves it.
const consolidationAutoResults = new Map();

function currentConsolidationAuto() {
  return activeRun ? consolidationAutoResults.get(`${activeRun.projectId}/${activeRun.id}`) || null : null;
}

const CONSOLIDATION_CHECK_LABELS = {
  verify_handoffs: "Överlämningar mot hela kontraktet",
  list_orphan_symbols: "Symboler utan användning",
  list_untranslated_symbols: "Översättningar",
  describe_role: "Stickprov på en roll",
  verify_document_links: "Dokumentlänkar"
};

function renderConsolidationAuto() {
  const auto = currentConsolidationAuto();
  const writable = Boolean(activeRun?.phase === "consolidation" && activeRun.status === "in_progress"
    && activeRun.id === projectRuns[0]?.id);
  $("consolidation-auto-result").hidden = !auto;
  $("consolidation-run").hidden = !writable || Boolean(auto?.allPassed);
  $("consolidation-run").textContent = auto ? "Kör om konsolideringen" : "Konsolidera och kontrollera";
  $("consolidation-auto-approve").disabled = !(writable && auto?.allPassed);
  if (!auto) return;
  $("consolidation-auto-checks").replaceChildren(...auto.checks.map(check => {
    const row = document.createElement("tr");
    const none = /^(Inga överlämningar|Det finns ingen roll|Oförändrade egennamn)/.test(check.exception || "");
    for (const text of [CONSOLIDATION_CHECK_LABELS[check.tool] || check.tool,
      check.passed ? "Godkänd" : none ? "Inget att kontrollera" : "Inte godkänd"]) {
      const cell = document.createElement("td");
      cell.textContent = text;
      row.append(cell);
    }
    return row;
  }));
  fillList("consolidation-auto-steps", auto.steps || []);
  fillList("consolidation-auto-notes", auto.notes || []);
  fillList("consolidation-auto-problems", auto.problems || []);
}

const consolidationJob = phaseJob({
  path: "consolidation-run",
  status: "consolidation-auto-status",
  button: "consolidation-run",
  working: "JAIne konsoliderar",
  failed: "Konsolideringen kunde inte köras",
  done: (auto) => auto.allPassed
    ? "Konsolideringen är klar och alla kontroller är godkända. Granska resultatet och godkänn."
    : "Konsolideringen kördes, men något måste rättas. Se resultatet nedan.",
  applyResult(run, auto) {
    consolidationAutoResults.set(`${run.projectId}/${run.id}`, auto);
    $("consolidation-auto-partial").textContent = "";
    renderConsolidationAuto();
  },
});

async function loadConsolidationAuto(run) {
  const key = `${run.projectId}/${run.id}`;
  if (consolidationAutoResults.has(key) || run.phase !== "consolidation") return;
  try {
    const artifact = await readArtifact(run.projectId, `CONSOLIDATION-AUTO-${run.id}.json`);
    if (artifact && typeof artifact.text === "string" && activeRun?.id === run.id) {
      const saved = JSON.parse(artifact.text);
      if (Array.isArray(saved.checks)) {
        consolidationAutoResults.set(key, saved);
        renderConsolidationAuto();
      }
    }
  } catch {
    // No saved result means the consolidation has not been run yet.
  }
  if (!consolidationAutoResults.has(key) && activeRun?.id === run.id) {
    try {
      const job = await request(phaseJobUrl(run, "consolidation-run"));
      if (job.state === "running") void consolidationJob.watch(run);
      if (job.state === "failed" && activeRun?.id === run.id) {
        $("consolidation-auto-partial").textContent = `Senaste körningen avbröts: ${job.error}`;
      }
    } catch {
      // Not running.
    }
  }
}

$("consolidation-run").addEventListener("click", async () => {
  if (!activeProject || !activeRun || activeRun.phase !== "consolidation" || activeRun.status !== "in_progress") return;
  $("consolidation-auto-partial").textContent = "";
  await consolidationJob.start(activeRun, { provider: $("provider").value, model: $("model").value.trim(), ...reasoningChoice() });
});

$("consolidation-auto-approve").addEventListener("click", async () => {
  const auto = currentConsolidationAuto();
  if (!activeProject || !activeRun || activeRun.phase !== "consolidation" || !auto?.allPassed) return;
  $("consolidation-auto-approve").disabled = true;
  busy("consolidation-auto-status", "Sparar godkännandet …");
  try {
    const saved = await approveConsolidation({
      version: 1,
      projectId: activeProject.id,
      runId: activeRun.id,
      targetRepositoryId: targetRepositoryId(),
      processModels: auto.processModels,
      checks: auto.checks
    });
    finished("consolidation-auto-status", saved.applied
      ? "Konsolideringen godkänd. Körningen fortsätter till Q4/Q5."
      : "Konsolideringen kunde inte godkännas. Läs om läget och försök igen.");
  } catch (error) {
    finished("consolidation-auto-status", `Konsolideringen kunde inte godkännas: ${error.message}`);
    renderConsolidationAuto();
  }
});

function approveConsolidation(artifact) {
  const decision = {
    id: randomId(), gate: "consolidation", actor: "consultant",
    outcome: "accepted", decidedAtMs: Date.now()
  };
  consolidationEvidence = artifact;
  return saveWorkflowArtifactCheckpoint("consolidation", "CONSOLIDATION.json", artifact, {
    phase: "q4_q5",
    decisions: [...activeRun.decisions, decision],
    message: "Konsolideringen godkänd. Fortsätt med Q4/Q5.",
    applied: run => run.phase === "q4_q5" && run.status === "in_progress"
      && run.decisions.some(item => item.gate === "consolidation"
        && item.actor === "consultant" && item.outcome === "accepted")
  });
}

$("consolidation-approve").addEventListener("click", async () => {
  if (!activeRun || activeRun.phase !== "consolidation") return;
  $("consolidation-approve").disabled = true;
  $("consolidation-status").textContent = "Sparar konsolideringen och konsultens beslut …";
  try {
    const artifact = readConsolidationEvidence();
    if (!$("consolidation-reviewed").checked) {
      throw new Error("Bekräfta att konsolideringen och kontrollresultaten är granskade.");
    }
    const saved = await approveConsolidation(artifact);
    $("consolidation-status").textContent = saved.applied
      ? "Konsolideringen godkänd. Körningen fortsätter till Q4/Q5." : "";
  } catch (error) {
    $("consolidation-status").textContent = `Konsolideringen kunde inte godkännas: ${error.message}`;
  } finally {
    updatePostWorkflowButtons();
  }
});

$("l0-save").addEventListener("click", async () => {
  if (!activeRun || activeRun.phase !== "l0") return;
  $("l0-save").disabled = true;
  $("l0-status").textContent = "Sparar L0-kontroller …";
  try {
    const artifact = readL0Evidence();
    const generatedModels = mergeGeneratedModels(generatedModelIdsForRun([artifact.modelId]));
    l0Evidence = artifact;
    const saved = await saveWorkflowArtifactCheckpoint("l0", "L0-DELIVERY.json", artifact, {
      generatedModels,
      message: "L0-kontroller sparade."
    });
    $("l0-status").textContent = saved.applied ? "L0-kontroller sparade." : "";
  } catch (error) {
    $("l0-status").textContent = `L0-kontroller kunde inte sparas: ${error.message}`;
  } finally {
    updatePostWorkflowButtons();
  }
});

// L0 is built and checked by JAIne on the server. The result is kept per run; the person only approves it.
const l0AutoResults = new Map();

function currentL0Auto() {
  return activeRun ? l0AutoResults.get(`${activeRun.projectId}/${activeRun.id}`) || null : null;
}

function renderL0Auto() {
  const auto = currentL0Auto();
  const writable = Boolean(activeRun?.phase === "l0" && activeRun.status === "in_progress"
    && activeRun.id === projectRuns[0]?.id);
  $("l0-auto-result").hidden = !auto;
  $("l0-run").hidden = !writable || Boolean(auto?.allPassed);
  $("l0-run").textContent = auto ? "Kör om kontrollerna" : "Bygg och kontrollera L0";
  $("l0-auto-approve").disabled = !(writable && auto?.allPassed);
  if (!auto) return;
  $("l0-auto-bands").replaceChildren(...(auto.bands || []).filter(band => band.areas.length).map(band => {
    const row = document.createElement("tr");
    for (const text of [band.band, band.areas.join(", ")]) {
      const cell = document.createElement("td");
      cell.textContent = text;
      row.append(cell);
    }
    return row;
  }));
  $("l0-auto-checks").replaceChildren(...[
    ["Granskning av L0", auto.review.passed], ["Alla modeller går att nå från L0", auto.navigation.passed]
  ].map(([label, passed]) => {
    const row = document.createElement("tr");
    for (const text of [label, passed ? "Godkänd" : "Inte godkänd"]) {
      const cell = document.createElement("td");
      cell.textContent = text;
      row.append(cell);
    }
    return row;
  }));
  fillList("l0-auto-steps", auto.steps || []);
  fillList("l0-auto-problems", auto.problems || []);
}

const l0Job = phaseJob({
  path: "l0-run",
  status: "l0-auto-status",
  button: "l0-run",
  working: "JAIne bygger L0",
  failed: "L0 kunde inte byggas",
  done: (auto) => auto.allPassed
    ? "L0 är byggd och alla kontroller är godkända. Granska resultatet och godkänn."
    : "L0 byggdes, men något måste rättas. Se resultatet nedan.",
  applyResult(run, auto) {
    l0AutoResults.set(`${run.projectId}/${run.id}`, auto);
    $("l0-auto-partial").textContent = "";
    renderL0Auto();
  },
});

async function loadL0Auto(run) {
  const key = `${run.projectId}/${run.id}`;
  if (l0AutoResults.has(key) || run.phase !== "l0") return;
  try {
    const artifact = await readArtifact(run.projectId, `L0-AUTO-${run.id}.json`);
    if (artifact && typeof artifact.text === "string" && activeRun?.id === run.id) {
      const saved = JSON.parse(artifact.text);
      if (saved.review && saved.navigation) {
        l0AutoResults.set(key, saved);
        renderL0Auto();
      } else if (saved.state === "partial") {
        $("l0-auto-partial").textContent = "L0 är skapad men kontrollerna blev inte klara. Starta igen så körs de om.";
      }
    }
  } catch {
    // No saved result means L0 has not been built yet.
  }
  if (!l0AutoResults.has(key) && activeRun?.id === run.id) {
    try {
      const job = await request(phaseJobUrl(run, "l0-run"));
      if (job.state === "running") void l0Job.watch(run);
      if (job.state === "failed" && activeRun?.id === run.id) {
        $("l0-auto-partial").textContent = `Senaste körningen avbröts: ${job.error}`;
      }
    } catch {
      // Not running.
    }
  }
}

$("l0-run").addEventListener("click", async () => {
  if (!activeProject || !activeRun || activeRun.phase !== "l0" || activeRun.status !== "in_progress") return;
  $("l0-auto-partial").textContent = "";
  const name = activeProject.definition?.name;
  await l0Job.start(activeRun, {
    provider: $("provider").value, model: $("model").value.trim(), ...reasoningChoice(),
    ...(name ? { title: `L0 – ${name}`.slice(0, 160) } : {})
  });
});

$("l0-auto-approve").addEventListener("click", async () => {
  const auto = currentL0Auto();
  if (!activeProject || !activeRun || activeRun.phase !== "l0" || !auto?.allPassed) return;
  $("l0-auto-approve").disabled = true;
  busy("l0-auto-status", "Sparar godkännandet …");
  try {
    const saved = await approveL0({
      version: 2,
      projectId: activeProject.id,
      runId: activeRun.id,
      targetRepositoryId: targetRepositoryId(),
      modelId: auto.modelId,
      review: auto.review,
      navigation: auto.navigation
    });
    finished("l0-auto-status", saved.applied
      ? "L0 godkänd. Körningen fortsätter till konsolideringen."
      : "L0 kunde inte godkännas. Läs om läget och försök igen.");
  } catch (error) {
    finished("l0-auto-status", `L0 kunde inte godkännas: ${error.message}`);
    renderL0Auto();
  }
});

function approveL0(artifact) {
  const decision = {
    id: randomId(), gate: "l0", actor: "consultant",
    outcome: "accepted", decidedAtMs: Date.now()
  };
  const generatedModels = mergeGeneratedModels(generatedModelIdsForRun([artifact.modelId]));
  l0Evidence = artifact;
  return saveWorkflowArtifactCheckpoint("l0", "L0-DELIVERY.json", artifact, {
    phase: "consolidation",
    decisions: [...activeRun.decisions, decision],
    generatedModels,
    message: "L0 godkänd. Fortsätt med konsolideringen.",
    applied: run => run.phase === "consolidation" && run.status === "in_progress"
      && run.decisions.some(item => item.gate === "l0"
        && item.actor === "consultant" && item.outcome === "accepted")
  });
}

$("l0-approve").addEventListener("click", async () => {
  if (!activeRun || activeRun.phase !== "l0") return;
  $("l0-approve").disabled = true;
  $("l0-status").textContent = "Sparar L0-evidens och konsultens beslut …";
  try {
    const artifact = readL0Evidence();
    if (!$("l0-reviewed").checked) throw new Error("Bekräfta att L0 och båda kontrollresultaten är granskade.");
    const saved = await approveL0(artifact);
    $("l0-status").textContent = saved.applied
      ? "L0 godkänd. Körningen fortsätter till konsolideringen." : "";
  } catch (error) {
    $("l0-status").textContent = `L0 kunde inte godkännas: ${error.message}`;
  } finally {
    updatePostWorkflowButtons();
  }
});

async function saveQ4(approve) {
  const artifact = readQ4Evidence();
  if (approve && !$("q4-reviewed").checked) {
    throw new Error("Bekräfta att Q4-resultaten och eventuella undantag är granskade.");
  }
  const decision = approve ? {
    id: randomId(), gate: "q4", actor: "consultant",
    outcome: "accepted", decidedAtMs: Date.now()
  } : null;
  q4Evidence = artifact;
  return saveWorkflowArtifactCheckpoint("q4", "Q4-VALIDATION.json", artifact, {
    decisions: decision ? [...activeRun.decisions, decision] : [...activeRun.decisions],
    message: approve ? "Q4-kontrollen godkänd." : "Q4-resultat sparade."
  });
}

$("q4-save").addEventListener("click", async () => {
  if (!activeRun || activeRun.phase !== "q4_q5") return;
  $("q4-save").disabled = true;
  $("q4-status").textContent = "Sparar Q4-resultat …";
  try {
    const formKey = q4FormRunKey;
    const editRevision = q4EditRevision;
    const saved = await saveQ4(false);
    if (saved.applied && formKey === q4FormRunKey && editRevision === q4EditRevision) q4FormDirty = false;
    $("q4-status").textContent = saved.applied ? "Q4-resultat sparade." : "";
  } catch (error) {
    $("q4-status").textContent = `Q4-resultat kunde inte sparas: ${error.message}`;
  } finally {
    updatePostWorkflowButtons();
  }
});

$("q4-approve").addEventListener("click", async () => {
  if (!activeRun || activeRun.phase !== "q4_q5") return;
  $("q4-approve").disabled = true;
  $("q4-status").textContent = "Sparar Q4-resultat och konsultens beslut …";
  try {
    const formKey = q4FormRunKey;
    const editRevision = q4EditRevision;
    const saved = await saveQ4(true);
    if (saved.applied && formKey === q4FormRunKey && editRevision === q4EditRevision) q4FormDirty = false;
    $("q4-status").textContent = saved.applied ? "Q4 godkänd. Fortsätt med Q5." : "";
  } catch (error) {
    $("q4-status").textContent = `Q4 kunde inte godkännas: ${error.message}`;
  } finally {
    updatePostWorkflowButtons();
  }
});

async function saveQ5(approve) {
  const artifact = readQ5Evidence();
  if (approve && (!q5ModelEvidenceReady || q5ModelEvidenceKey !== q5ModelKey(activeRun))) {
    throw new Error("Läs in modellernas skapande och readback innan Q5 godkänns.");
  }
  if (approve && !$("q5-reviewed").checked) {
    throw new Error("Bekräfta att samtliga baslinje-ID:n är mappade och granskade.");
  }
  const decision = approve ? {
    id: randomId(), gate: "q5", actor: "consultant",
    outcome: "accepted", decidedAtMs: Date.now()
  } : null;
  q5Evidence = artifact;
  return saveWorkflowArtifactCheckpoint("q5", "Q5-SOURCE-MAP.json", artifact, {
    decisions: decision ? [...activeRun.decisions, decision] : [...activeRun.decisions],
    message: approve ? "Q5-källkartan godkänd." : "Q5-källkarta sparad."
  });
}

$("q5-model-evidence-retry").addEventListener("click", () => {
  if (activeRun?.phase === "q4_q5") void loadQ5ModelEvidence(activeRun);
});

$("q5-save").addEventListener("click", async () => {
  if (!activeRun || activeRun.phase !== "q4_q5") return;
  $("q5-save").disabled = true;
  $("q5-status").textContent = "Sparar Q5-källkartan …";
  try {
    const formKey = q4FormRunKey;
    const editRevision = q5EditRevision;
    const saved = await saveQ5(false);
    if (saved.applied && formKey === q4FormRunKey && editRevision === q5EditRevision) q5FormDirty = false;
    $("q5-status").textContent = saved.applied ? "Q5-källkarta sparad." : "";
  } catch (error) {
    $("q5-status").textContent = `Q5-källkartan kunde inte sparas: ${error.message}`;
  } finally {
    updatePostWorkflowButtons();
  }
});

$("q5-approve").addEventListener("click", async () => {
  if (!activeRun || activeRun.phase !== "q4_q5") return;
  $("q5-approve").disabled = true;
  $("q5-status").textContent = "Sparar Q5-källkarta och konsultens beslut …";
  try {
    const formKey = q4FormRunKey;
    const editRevision = q5EditRevision;
    const saved = await saveQ5(true);
    if (saved.applied && formKey === q4FormRunKey && editRevision === q5EditRevision) q5FormDirty = false;
    $("q5-status").textContent = saved.applied ? "Q5 godkänd." : "";
  } catch (error) {
    $("q5-status").textContent = `Q5 kunde inte godkännas: ${error.message}`;
  } finally {
    updatePostWorkflowButtons();
  }
});

async function continueToAcceptance() {
  if (latestDecision(activeRun, "q4")?.outcome !== "accepted"
      || latestDecision(activeRun, "q5")?.outcome !== "accepted") {
    throw new Error("Godkänn både Q4 och Q5 innan du fortsätter.");
  }
  const update = workflowRunUpdate("acceptance", activeRun.targetRepositoryId,
    activeRun.g2Setup, [...activeRun.gateEvidence], [...activeRun.decisions]);
  const saved = await patchWorkflowRun(update,
    run => run.phase === "acceptance" && run.status === "in_progress",
    "Q4/Q5 godkända. Leveransgranskning är redo.");
  if (saved) {
    try {
      await loadDeliverySupport();
      $("delivery-support-status").textContent = "";
    } catch (error) {
      $("delivery-support-status").textContent = `Underlaget kunde inte läsas: ${error.message}`;
    }
    renderProjectWorkspace();
  }
  return saved;
}

// Q4 and Q5 are run by JAIne on the server. The result is kept per run; the person only approves it.
const qaAutoResults = new Map();

function currentQaAuto() {
  return activeRun ? qaAutoResults.get(`${activeRun.projectId}/${activeRun.id}`) || null : null;
}

const QA_CHECK_LABELS = {
  get_navigation_tree: "Allt går att nå från L0",
  verify_process_coverage: "Varje process i registret har en modell",
  verify_handoffs: "Överlämningar",
  verify_document_links: "Dokumentlänkar",
  list_orphan_symbols: "Symboler utan användning",
  list_untranslated_symbols: "Översättningar"
};

function renderQaAuto() {
  const auto = currentQaAuto();
  const writable = Boolean(activeRun?.phase === "q4_q5" && activeRun.status === "in_progress"
    && activeRun.id === projectRuns[0]?.id);
  $("q4q5-auto-result").hidden = !auto;
  $("q4q5-run").hidden = !writable || Boolean(auto?.allPassed);
  $("q4q5-run").textContent = auto ? "Kör om kontrollerna" : "Kör Q4 och bygg källkartan";
  $("q4q5-auto-approve").disabled = !(writable && auto?.allPassed);
  if (!auto) return;
  const cells = texts => {
    const row = document.createElement("tr");
    for (const text of texts) {
      const cell = document.createElement("td");
      cell.textContent = text;
      row.append(cell);
    }
    return row;
  };
  $("q4q5-auto-checks").replaceChildren(...auto.checks.map(check => cells([
    QA_CHECK_LABELS[check.tool] || check.tool,
    check.passed ? "Godkänd" : /^Inga överlämningar/.test(check.exception || "") ? "Inga överlämningar"
      : /^Oförändrade egennamn/.test(check.exception || "") ? "Godkänd (oförändrade egennamn)" : "Inte godkänd"])));
  $("q4q5-auto-sources").replaceChildren(...auto.sources.map(source => cells([
    source.name, source.linked ? `Modeller för: ${source.processes.join(", ")}` : `Ingen modell. ${source.note}`])));
  fillList("q4q5-auto-steps", auto.steps || []);
  fillList("q4q5-auto-problems", auto.problems || []);
}

const qaJob = phaseJob({
  path: "qa-run",
  status: "q4q5-auto-status",
  button: "q4q5-run",
  working: "JAIne kör slutkontrollerna",
  failed: "Slutkontrollerna kunde inte köras",
  done: (auto) => auto.allPassed
    ? "Q4 är godkänd och källkartan är byggd. Granska resultatet och godkänn."
    : "Kontrollerna kördes, men något måste rättas. Se resultatet nedan.",
  applyResult(run, auto) {
    qaAutoResults.set(`${run.projectId}/${run.id}`, auto);
    $("q4q5-auto-partial").textContent = "";
    renderQaAuto();
  },
});

async function loadQaAuto(run) {
  const key = `${run.projectId}/${run.id}`;
  if (qaAutoResults.has(key) || run.phase !== "q4_q5") return;
  try {
    const artifact = await readArtifact(run.projectId, `QA-AUTO-${run.id}.json`);
    if (artifact && typeof artifact.text === "string" && activeRun?.id === run.id) {
      const saved = JSON.parse(artifact.text);
      if (Array.isArray(saved.checks) && Array.isArray(saved.sourceLinks)) {
        qaAutoResults.set(key, saved);
        renderQaAuto();
      }
    }
  } catch {
    // No saved result means the checks have not been run yet.
  }
  if (!qaAutoResults.has(key) && activeRun?.id === run.id) {
    try {
      const job = await request(phaseJobUrl(run, "qa-run"));
      if (job.state === "running") void qaJob.watch(run);
      if (job.state === "failed" && activeRun?.id === run.id) {
        $("q4q5-auto-partial").textContent = `Senaste körningen avbröts: ${job.error}`;
      }
    } catch {
      // Not running.
    }
  }
}

$("q4q5-run").addEventListener("click", async () => {
  if (!activeProject || !activeRun || activeRun.phase !== "q4_q5" || activeRun.status !== "in_progress") return;
  $("q4q5-auto-partial").textContent = "";
  await qaJob.start(activeRun, { provider: $("provider").value, model: $("model").value.trim() });
});

// Q4 and Q5 are two decisions, saved one after the other, then the run moves on to delivery.
$("q4q5-auto-approve").addEventListener("click", async () => {
  const auto = currentQaAuto();
  if (!activeProject || !activeRun || activeRun.phase !== "q4_q5" || !auto?.allPassed) return;
  $("q4q5-auto-approve").disabled = true;
  busy("q4q5-auto-status", "Sparar godkännandet av Q4 och Q5 …");
  try {
    const base = () => ({
      projectId: activeProject.id, runId: activeRun.id, targetRepositoryId: targetRepositoryId()
    });
    const accept = gate => ({ id: randomId(), gate, actor: "consultant", outcome: "accepted", decidedAtMs: Date.now() });
    if (latestDecision(activeRun, "q4")?.outcome !== "accepted") {
      const q4 = await saveWorkflowArtifactCheckpoint("q4", "Q4-VALIDATION.json",
        { version: 1, ...base(), checks: auto.checks },
        { decisions: [...activeRun.decisions, accept("q4")], message: "Q4-kontrollen godkänd." });
      if (!q4.applied) throw new Error("Q4 kunde inte sparas. Läs om läget och försök igen.");
    }
    if (latestDecision(activeRun, "q5")?.outcome !== "accepted") {
      const q5 = await saveWorkflowArtifactCheckpoint("q5", "Q5-SOURCE-MAP.json", {
        version: 2, ...base(), mappedSourceIds: auto.mappedSourceIds, sourceMap: auto.sourceMap, sourceLinks: auto.sourceLinks
      }, { decisions: [...activeRun.decisions, accept("q5")], message: "Q5-källkartan godkänd." });
      if (!q5.applied) throw new Error("Q5 kunde inte sparas. Läs om läget och försök igen.");
    }
    const moved = await continueToAcceptance();
    finished("q4q5-auto-status", moved
      ? "Q4 och Q5 godkända. Körningen fortsätter till leveransen."
      : "Q4 och Q5 är godkända men körningen kunde inte gå vidare. Läs om läget och försök igen.");
  } catch (error) {
    finished("q4q5-auto-status", `Q4 och Q5 kunde inte godkännas: ${error.message}`);
    renderQaAuto();
  }
});

$("q4q5-continue").addEventListener("click", async () => {
  if (!activeRun || activeRun.phase !== "q4_q5") return;
  $("q4q5-continue").disabled = true;
  $("q4q5-review-summary").textContent = "Sparar grindövergången …";
  try {
    const saved = await continueToAcceptance();
    $("q4q5-review-summary").textContent = saved
      ? "Q4 och Q5 är godkända. Körningen fortsätter till leveransgranskning." : "";
  } catch (error) {
    $("q4q5-review-summary").textContent = `Grindövergången kunde inte sparas: ${error.message}`;
  } finally {
    updatePostWorkflowButtons();
  }
});

$("recovery-source").addEventListener("change", () => {
  recoveryGeneration++;
  recoverySource = null;
  $("recovery-source-events").textContent = "";
  $("recovery-status").textContent = "";
  $("recovery-notes").value = "";
  $("recovery-confirm").checked = false;
});

$("recovery-inspection").addEventListener("change", () => {
  $("recovery-confirm").checked = false;
});

$("recovery-load").addEventListener("click", async () => {
  const run = activeRun;
  const sourceId = $("recovery-source").value;
  const generation = ++recoveryGeneration;
  recoverySource = null;
  $("recovery-source-events").textContent = "";
  $("recovery-confirm").checked = false;
  if (!run || !sourceId) {
    $("recovery-status").textContent = "Välj en tidigare körning.";
    return;
  }
  try {
    const base = `/v1/projects/${encodeURIComponent(run.projectId)}/ims/runs/${encodeURIComponent(sourceId)}`;
    const [source, events] = await Promise.all([request(base), request(`${base}/tool-events`)]);
    if (generation !== recoveryGeneration || activeRun?.id !== run.id
        || activeRun?.projectId !== run.projectId || activeRun?.revision !== run.revision
        || $("recovery-source").value !== sourceId) return;
    if (source.targetRepositoryId !== run.targetRepositoryId || !events.unresolvedWrites) {
      throw new Error("Körningen saknar ett oklart skrivutfall i samma målrepository.");
    }
    recoverySource = { runId: run.id, source, writeSnapshot: events.writeSnapshot };
    $("recovery-source-events").textContent = JSON.stringify(events.events, null, 2);
    $("recovery-status").textContent = "Granska de tidigare händelserna och aktuell läsning innan beslut.";
  } catch (error) {
    if (generation !== recoveryGeneration || activeRun?.id !== run.id
        || activeRun?.projectId !== run.projectId) return;
    $("recovery-status").textContent = `Tidigare händelser kunde inte läsas: ${error.message}`;
  }
});

$("recovery-save").addEventListener("click", async () => {
  const run = activeRun;
  if (!run || recoverySource?.runId !== run.id
      || recoverySource.source.id !== $("recovery-source").value
      || !$("recovery-inspection").value || !$("recovery-notes").value.trim()
      || !$("recovery-confirm").checked) {
    $("recovery-status").textContent = "Läs händelserna, välj en aktuell läsning och bekräfta ett motiverat beslut.";
    return;
  }
  const generation = recoveryGeneration;
  $("recovery-save").disabled = true;
  try {
    await request(`/v1/projects/${encodeURIComponent(run.projectId)}/ims/runs/${encodeURIComponent(run.id)}/recovery-decisions`, {
      method: "POST",
      body: JSON.stringify({
        expectedRevision: run.revision, sourceRunId: recoverySource.source.id,
        sourceRevision: recoverySource.source.revision, sourceWriteSnapshot: recoverySource.writeSnapshot,
        inspectionEventId: $("recovery-inspection").value, notes: $("recovery-notes").value.trim(),
        confirmed: true
      })
    });
    if (generation !== recoveryGeneration || activeRun?.id !== run.id
        || activeRun?.projectId !== run.projectId) return;
    recoverySource = null;
    $("recovery-confirm").checked = false;
    $("recovery-status").textContent = "Återhämtningsbeslutet är sparat. Inga anrop har upprepats.";
    await loadWorkflowToolEvents(run, true);
  } catch (error) {
    if (generation !== recoveryGeneration || activeRun?.id !== run.id
        || activeRun?.projectId !== run.projectId) return;
    recoverySource = null;
    $("recovery-confirm").checked = false;
    $("recovery-status").textContent = `Beslutet kunde inte sparas: ${error.message}. Läs in händelserna igen.`;
  } finally {
    $("recovery-save").disabled = false;
  }
});

$("delivery-support-retry").addEventListener("click", async () => {
  if (activeRun?.phase !== "acceptance") return;
  $("delivery-support-retry").disabled = true;
  try {
    await loadDeliverySupport();
    $("delivery-support-status").textContent = "Underlaget är inläst.";
    renderDeliveryEvidence();
  } catch (error) {
    deliverySupport = null;
    $("delivery-support-status").textContent = `Underlaget kunde inte läsas: ${error.message}`;
  } finally {
    $("delivery-support-retry").disabled = false;
    updatePostWorkflowButtons();
  }
});

// JAIne puts the delivery text together from the reports of the earlier steps, then sends it the
// same way a hand-written one is sent. The person only approves it afterwards.
const deliveryJob = phaseJob({
  path: "delivery-run",
  status: "delivery-auto-status",
  button: "delivery-auto",
  working: "JAIne sammanställer leveransen",
  failed: "Leveransen kunde inte sammanställas",
  done: () => "Leveransen är sammanställd och skickad. Väntar på verksamhetens beslut.",
  applyResult(run, auto) {
    $("delivery-summary").value = auto.summary || "";
    $("delivery-human-tasks").value = auto.humanTasks || "";
    if (activeRun?.status === "needs_correction") $("delivery-corrections-confirmed").checked = true;
    updatePostWorkflowButtons();
    $("delivery-submit").click();
  },
});

$("delivery-auto").addEventListener("click", async () => {
  if (!activeProject || !activeRun || activeRun.phase !== "acceptance"
      || !["in_progress", "needs_correction"].includes(activeRun.status)) return;
  await deliveryJob.start(activeRun, { repositoryName: targetRepositoryName() });
});

$("delivery-submit").addEventListener("click", async () => {
  if (!activeRun || activeRun.phase !== "acceptance"
      || !["in_progress", "needs_correction"].includes(activeRun.status)) return;
  $("delivery-submit").disabled = true;
  $("delivery-status").textContent = "Sparar leveransunderlaget och skickar till verksamheten …";
  try {
    if (activeRun.status === "needs_correction" && !$("delivery-corrections-confirmed").checked) {
      throw new Error("Bekräfta att korrigeringarna i leveransunderlaget är genomförda.");
    }
    const artifact = readDeliveryEvidence();
    deliveryEvidence = artifact;
    const savedArtifact = await saveArtifact(activeProject.id, "IMS-DELIVERY.json",
      JSON.stringify(artifact, null, 2));
    const gateEvidence = appendGateEvidence(
      [...activeRun.gateEvidence], "delivery", "IMS-DELIVERY.json", savedArtifact.revision
    );
    const update = workflowRunUpdate("acceptance", activeRun.targetRepositoryId,
      activeRun.g2Setup, gateEvidence, [...activeRun.decisions]);
    update.status = "waiting_for_user";
    const saved = await patchWorkflowRun(update,
      run => run.phase === "acceptance" && run.status === "waiting_for_user"
        && run.gateEvidence.some(item => item.gate === "delivery"
          && item.artifactName === "IMS-DELIVERY.json"
          && item.artifactRevision === savedArtifact.revision),
      "Leveransen skickad till verksamheten.");
    $("delivery-status").textContent = saved ? "Leveransen är inskickad. Väntar på verksamhetens beslut." : "";
  } catch (error) {
    $("delivery-status").textContent = `Leveransen kunde inte skickas: ${error.message}`;
  } finally {
    updatePostWorkflowButtons();
  }
});

$("delivery-accept").addEventListener("click", async () => {
  if (!activeRun || activeRun.phase !== "acceptance" || activeRun.status !== "waiting_for_user") return;
  $("delivery-accept").disabled = true;
  $("delivery-status").textContent = "Sparar verksamhetens slutliga godkännande …";
  try {
    if (!$("delivery-business-reviewed").checked) {
      throw new Error("Bekräfta att verksamhetsspecialisten har granskat leveransen.");
    }
    const decision = {
      id: randomId(), gate: "delivery", actor: "business_specialist",
      outcome: "accepted", decidedAtMs: Date.now()
    };
    const update = workflowRunUpdate("acceptance", activeRun.targetRepositoryId,
      activeRun.g2Setup, [...activeRun.gateEvidence], [...activeRun.decisions, decision]);
    update.status = "complete";
    const saved = await patchWorkflowRun(update,
      run => run.phase === "acceptance" && run.status === "complete"
        && latestDecision(run, "delivery")?.outcome === "accepted",
      "Leveransen godkänd. IMS-projektet är slutfört.");
    $("delivery-status").textContent = saved ? "Leveransen är godkänd och IMS-projektet slutfört." : "";
  } catch (error) {
    $("delivery-status").textContent = `Leveransen kunde inte godkännas: ${error.message}`;
  } finally {
    updatePostWorkflowButtons();
  }
});

$("delivery-reject").addEventListener("click", async () => {
  if (!activeRun || activeRun.phase !== "acceptance" || activeRun.status !== "waiting_for_user") return;
  $("delivery-reject").disabled = true;
  $("delivery-status").textContent = "Sparar korrigeringsbegäran …";
  try {
    if (!$("delivery-business-reviewed").checked || !$("delivery-review-notes").value.trim()) {
      throw new Error("Bekräfta verksamhetsgranskningen och skriv vad som behöver korrigeras.");
    }
    const artifact = readDeliveryEvidence($("delivery-review-notes").value.trim());
    deliveryEvidence = artifact;
    const savedArtifact = await saveArtifact(activeProject.id, "IMS-DELIVERY.json",
      JSON.stringify(artifact, null, 2));
    const gateEvidence = appendGateEvidence(
      [...activeRun.gateEvidence], "delivery", "IMS-DELIVERY.json", savedArtifact.revision
    );
    const decision = {
      id: randomId(), gate: "delivery", actor: "business_specialist",
      outcome: "rejected", decidedAtMs: Date.now()
    };
    const update = workflowRunUpdate("acceptance", activeRun.targetRepositoryId,
      activeRun.g2Setup, gateEvidence, [...activeRun.decisions, decision]);
    update.status = "needs_correction";
    const saved = await patchWorkflowRun(update,
      run => run.phase === "acceptance" && run.status === "needs_correction"
        && latestDecision(run, "delivery")?.outcome === "rejected",
      "Avslag sparat. Uppdatera underlaget och skicka in på nytt.");
    $("delivery-status").textContent = saved
      ? "Avslag sparat. Modellskrivningar är spärrade tills nästa spårbara körning." : "";
  } catch (error) {
    $("delivery-status").textContent = `Avslaget kunde inte sparas: ${error.message}`;
  } finally {
    updatePostWorkflowButtons();
  }
});

for (const event of ["input", "change"]) {
  $("pilot-workflow").addEventListener(event, () => {
    $("pilot-status").textContent = "";
    renderPilotModelReviews();
    updatePilotButtons(true);
  });
}

// The pilot is built and checked by JAIne. The result is kept per run; the person only approves it.
const pilotAutoResults = new Map();

function currentPilotAuto() {
  if (!activeRun) return null;
  return pilotAutoResults.get(`${activeRun.projectId}/${activeRun.id}`) || null;
}

const PILOT_CHECK_LABELS = {
  verify_handoffs: "Överlämningar mellan processerna",
  verify_document_links: "Dokumentlänkar",
  list_untranslated_symbols: "Översättningar"
};

function targetRepositoryName() {
  const id = activeRun?.targetRepositoryId;
  const option = id ? [...$("repository").children].find(item => item.value === id) : null;
  return (option?.textContent || activeRun?.g2Setup?.repositoryName || "").trim() || "det valda repositoryt";
}

function renderPilotAuto() {
  const auto = currentPilotAuto();
  const result = $("pilot-auto-result");
  result.hidden = !auto;
  const waiting = activeRun?.status === "waiting_for_user";
  const writable = activeRun?.phase === "pilot" && activeRun.status === "in_progress";
  $("pilot-run").hidden = Boolean(auto) || !writable;
  if (!auto) {
    $("pilot-approve").disabled = !waiting;
    return;
  }
  $("pilot-auto-steps").replaceChildren(...[...(auto.steps || []), ...(auto.skipped || [])].map(text => {
    const item = document.createElement("li");
    item.textContent = text;
    return item;
  }));
  const rows = [
    ...auto.modelReviews.map((item, index) => [`Granskning av modell ${index + 1}`, item.check.passed]),
    ...auto.modelBreakdowns.map((item, index) => [`Nedbrytning av modell ${index + 1}`, item.check.passed]),
    ...auto.checks.map(item => [PILOT_CHECK_LABELS[item.tool] || item.tool, item.passed,
      /^(Inga överlämningar|Oförändrade egennamn)/.test(item.exception || "")])
  ];
  $("pilot-auto-checks").replaceChildren(...rows.map(([label, passed, none]) => {
    const row = document.createElement("tr");
    for (const text of [label, passed ? "Godkänd" : none ? "Inget att åtgärda" : "Inte godkänd"]) {
      const cell = document.createElement("td");
      cell.textContent = text;
      row.append(cell);
    }
    return row;
  }));
  $("pilot-auto-problems").replaceChildren(...(auto.problems || []).map(text => {
    const item = document.createElement("li");
    item.textContent = text;
    return item;
  }));
  $("pilot-approve").disabled = !(waiting || (writable && auto.allPassed));
}

async function loadPilotAuto(run) {
  const key = `${run.projectId}/${run.id}`;
  if (pilotAutoResults.has(key) || run.phase !== "pilot") return;
  try {
    const artifact = await readArtifact(run.projectId, `PILOT-AUTO-${run.id}.json`);
    if (artifact && typeof artifact.text === "string" && activeRun?.id === run.id) {
      pilotAutoResults.set(key, JSON.parse(artifact.text));
      renderPilotAuto();
      updatePilotButtons();
    }
  } catch {
    // No saved result means the pilot has not been built yet.
  }
  if (!pilotAutoResults.has(key) && activeRun?.id === run.id) {
    try {
      const job = await request(pilotUrl(run));
      if (job.state === "running") void watchPilot(run);
      if (job.state === "failed" && activeRun?.id === run.id) {
        $("pilot-status").textContent = `Senaste bygget av piloten misslyckades: ${job.error}`;
      }
    } catch {
      // Not running.
    }
  }
}

function pilotUrl(run) {
  return phaseJobUrl(run, "pilot-run");
}

function phaseJobUrl(run, path) {
  return `/v1/projects/${encodeURIComponent(run.projectId)}/ims/runs/${encodeURIComponent(run.id)}/${path}`;
}

// Every phase the agent does itself runs the same way: the agent works on the server (closing the
// page does not stop it), the page shows an inline progress line while it works and one result
// message when it ends. `watch` follows a job that is already running, `start` begins one.
function phaseJob({ path, status, button, working, done, failed, applyResult }) {
  async function watch(run) {
    $(button).disabled = true;
    try {
      let result = null;
      for (;;) {
        const job = await request(phaseJobUrl(run, path));
        if (job.state === "finished") { result = job.result; break; }
        if (job.state === "failed") throw new Error(job.error);
        if (job.state === "idle") return;
        if (activeRun?.id !== run.id) return;
        busy(status, `${working}: ${job.message || "arbetar"}`);
        await new Promise((resolve) => setTimeout(resolve, 3000));
      }
      applyResult(run, result);
      finished(status, done(result));
    } catch (error) {
      finished(status, `${failed}: ${error.message}`);
    } finally {
      $(button).disabled = false;
    }
  }
  async function start(run, body) {
    $(button).disabled = true;
    busy(status, `${working} startar …`);
    try {
      await request(phaseJobUrl(run, path), { method: "POST", body: JSON.stringify(body) });
    } catch (error) {
      $(status).textContent = `${failed}: ${error.message}`;
      $(button).disabled = false;
      return;
    }
    await watch(run);
  }
  return { watch, start };
}

const pilotJob = phaseJob({
  path: "pilot-run",
  status: "pilot-status",
  button: "pilot-run",
  working: "JAIne bygger piloten",
  failed: "Piloten kunde inte byggas",
  done: (auto) => auto.allPassed
    ? "Piloten är byggd och alla kontroller är godkända. Granska resultatet och godkänn."
    : "Piloten byggdes, men några kontroller blev inte godkända. Se resultatet nedan.",
  applyResult(run, auto) {
    pilotAutoResults.set(`${run.projectId}/${run.id}`, auto);
    renderPilotAuto();
    updatePilotButtons();
  },
});

function watchPilot(run) {
  return pilotJob.watch(run);
}

$("pilot-run").addEventListener("click", async () => {
  if (!activeProject || !activeRun || activeRun.phase !== "pilot" || activeRun.status !== "in_progress") return;
  await pilotJob.start(activeRun, { provider: $("provider").value, model: $("model").value.trim(), ...reasoningChoice() });
});

async function submitPilotAuto() {
  for (const id of ["pilot-models-reviewed", "pilot-findings-resolved", "pilot-breakdowns-linked",
    "pilot-translations-verified", "pilot-documents-verified", "pilot-handoffs-verified"]) {
    $(id).checked = true;
  }
  const evidence = readPilotEvidenceFromForm();
  if (!pilotEvidenceReadyForReview(evidence)) {
    throw new Error("Underlaget från bygget är inte komplett.");
  }
  return savePilotState(evidence, "submitted");
}

$("pilot-approve").addEventListener("click", async () => {
  if (!activeProject || !activeRun || activeRun.phase !== "pilot") return;
  $("pilot-approve").disabled = true;
  $("pilot-status").textContent = "Sparar godkännandet …";
  try {
    if (activeRun.status === "in_progress") await submitPilotAuto();
    $("pilot-client-reviewed").checked = true;
    $("pilot-source-fidelity-reviewed").checked = true;
    updatePilotButtons();
    $("pilot-accept").click();
  } catch (error) {
    $("pilot-status").textContent = `Piloten kunde inte godkännas: ${error.message}`;
    renderPilotAuto();
  }
});

async function waitForRunStatus(status) {
  for (let tries = 0; tries < 40; tries += 1) {
    if (activeRun?.status === status) return true;
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
  return false;
}

// A rejection is a correction order: JAIne records it, takes the pilot up again and rebuilds it
// with the note as an instruction. The person only approves the corrected result.
$("pilot-reject-auto").addEventListener("click", async () => {
  if (!activeProject || !activeRun || activeRun.phase !== "pilot") return;
  const notes = $("pilot-reject-notes").value.trim();
  if (!notes) {
    $("pilot-status").textContent = "Skriv vad som behöver rättas innan du avslår piloten.";
    return;
  }
  const run = activeRun;
  $("pilot-reject-auto").disabled = true;
  try {
    if (activeRun.status === "in_progress") await submitPilotAuto();
    $("pilot-client-reviewed").checked = true;
    $("pilot-review-notes").value = notes;
    updatePilotButtons();
    $("pilot-reject").click();
    if (!(await waitForRunStatus("needs_correction"))) throw new Error("avslaget sparades inte");
    busy("pilot-status", "JAIne förbereder rättningen …");
    $("pilot-corrections-confirmed").checked = true;
    updatePilotButtons();
    $("pilot-resume").click();
    if (!(await waitForRunStatus("in_progress"))) throw new Error("piloten kunde inte tas upp igen");
    pilotAutoResults.delete(`${run.projectId}/${run.id}`);
    $("pilot-reject-notes").value = "";
    await pilotJob.start(activeRun, {
      provider: $("provider").value, model: $("model").value.trim(), ...reasoningChoice(), corrections: notes,
    });
  } catch (error) {
    finished("pilot-status", `Piloten kunde inte rättas: ${error.message}`);
  } finally {
    $("pilot-reject-auto").disabled = false;
  }
});

$("pilot-save").addEventListener("click", async () => {
  if (!activeProject || !activeRun || activeRun.phase !== "pilot") return;
  $("pilot-save").disabled = true;
  $("pilot-status").textContent = "Sparar pilotframsteg …";
  try {
    const evidence = readPilotEvidenceFromForm();
    const saved = await savePilotState(evidence, "saved");
    $("pilot-status").textContent = saved ? "Pilotframsteg sparade." : "";
  } catch (error) {
    $("pilot-status").textContent = `Pilotframsteg kunde inte sparas: ${error.message}`;
  } finally {
    updatePilotButtons();
  }
});

$("pilot-submit-review").addEventListener("click", async () => {
  if (!activeProject || !activeRun || activeRun.phase !== "pilot"
      || activeRun.status !== "in_progress") return;
  $("pilot-submit-review").disabled = true;
  $("pilot-status").textContent = "Sparar pilotunderlag och skickar det till granskning …";
  try {
    const evidence = readPilotEvidenceFromForm();
    if (!pilotEvidenceReadyForReview(evidence)) {
      throw new Error("Fyll i pilotens modell-ID:n och bekräfta alla kontroller innan inskickning.");
    }
    const saved = await savePilotState(evidence, "submitted");
    if (saved) $("pilot-status").textContent = "Skickad till verksamheten. Modellskrivningar är pausade.";
  } catch (error) {
    $("pilot-status").textContent = `Piloten kunde inte skickas till granskning: ${error.message}`;
  } finally {
    updatePilotButtons();
  }
});

$("pilot-accept").addEventListener("click", async () => {
  if (!activeProject || !activeRun || activeRun.phase !== "pilot"
      || activeRun.status !== "waiting_for_user") return;
  $("pilot-accept").disabled = true;
  $("pilot-status").textContent = "Sparar verksamhetens godkännande …";
  try {
    const evidence = readPilotEvidenceFromForm();
    if (!pilotEvidenceComplete(evidence)) {
      throw new Error("Verksamhetsspecialistens beslut och källtrohetsgranskning måste vara bekräftade.");
    }
    if (!pilotReviewResults(evidence)) {
      throw new Error("Pilotens modellgranskningsresultat kunde inte läsas. Läs om projektet innan du fortsätter.");
    }
    const decision = {
      id: randomId(), gate: "g3", actor: "business_specialist",
      outcome: "accepted", decidedAtMs: Date.now()
    };
    const saved = await savePilotState(evidence, "accepted", decision);
    if (saved) $("pilot-status").textContent = "Piloten godkänd. Körningen fortsätter till expansion.";
  } catch (error) {
    $("pilot-status").textContent = `Piloten kunde inte godkännas: ${error.message}`;
  } finally {
    updatePilotButtons();
  }
});

$("pilot-reject").addEventListener("click", async () => {
  if (!activeProject || !activeRun || activeRun.phase !== "pilot"
      || activeRun.status !== "waiting_for_user") return;
  $("pilot-reject").disabled = true;
  $("pilot-status").textContent = "Sparar verksamhetens avslag …";
  try {
    const evidence = readPilotEvidenceFromForm();
    if (!evidence.clientReviewed || !evidence.reviewNotes.trim()) {
      throw new Error("Bekräfta verksamhetsgranskningen och skriv vad som ska korrigeras.");
    }
    const decision = {
      id: randomId(), gate: "g3", actor: "business_specialist",
      outcome: "rejected", decidedAtMs: Date.now()
    };
    const saved = await savePilotState(evidence, "rejected", decision);
    if (saved) $("pilot-status").textContent = "Avslag sparat. Modellskrivningar är pausade.";
  } catch (error) {
    $("pilot-status").textContent = `Avslaget kunde inte sparas: ${error.message}`;
  } finally {
    updatePilotButtons();
  }
});

$("pilot-resume").addEventListener("click", async () => {
  if (!activeProject || !activeRun || activeRun.phase !== "pilot"
      || activeRun.status !== "needs_correction") return;
  if (!$("pilot-corrections-confirmed").checked) {
    $("pilot-status").textContent = "Bekräfta först att korrigeringarna är genomförda och verifierade i 2c8.";
    return;
  }
  $("pilot-resume").disabled = true;
  $("pilot-status").textContent = "Sparar korrigerat underlag och återupptar piloten …";
  try {
    const evidence = readPilotEvidenceFromForm();
    if (!pilotEvidenceReadyForReview(evidence)) {
      throw new Error("Gör korrigeringarna och bekräfta pilotens kontroller innan du återupptar.");
    }
    evidence.clientReviewed = false;
    evidence.sourceFidelityReviewed = false;
    evidence.reviewNotes = "";
    const saved = await savePilotState(evidence, "resumed");
    $("pilot-status").textContent = saved ? "Piloten återupptagen. Modelländringar kräver fortfarande godkännande." : "";
  } catch (error) {
    $("pilot-status").textContent = `Piloten kunde inte återupptas: ${error.message}`;
  } finally {
    updatePilotButtons();
  }
});

$("g0-form").addEventListener("submit", async event => {
  event.preventDefault();
  if (!$("g0-plan-reviewed").checked) {
    $("project-status").textContent = "Bekräfta först att du har läst och granskat planen.";
    return;
  }
  const text = splitG0State($("g0-state").value).narrative.trim();
  if (text.length < 20) {
    $("project-status").textContent = "Skriv de faktiskt avstämda förutsättningarna i STATE.md innan du godkänner G0.";
    return;
  }
  const targetRepository = $("g0-target-repository").value.trim().replace(/\s+/g, " ");
  const targetRepositoryReviewed = $("g0-target-repository-reviewed").checked;
  if (targetRepository && !targetRepositoryReviewed) {
    $("project-status").textContent =
      "Bekräfta först att målrepositorynamnet är avstämt, eller ta bort namnet.";
    return;
  }
  if (!targetRepository && targetRepositoryReviewed) {
    $("project-status").textContent =
      "Ange målrepositorynamnet eller avmarkera bekräftelsen.";
    return;
  }
  const repositoryEvidence = targetRepository
    ? `- Avstämt namn: ${targetRepository}\n- Åtkomst verifieras i G2.`
    : "- Status: Inte fastställt; målrepository väljs och verifieras i G2.";
  await approveGate(
    "g0", "consultant", "STATE.md",
    `${text}${g0TargetRepositoryHeading}${repositoryEvidence}`, "g1"
  );
});

// ---------------------------------------------------------------------------
// G1 analysis: the agent reads every proposed process document and writes a card per
// process. It runs on the server (it survives a closed page); this page only starts it,
// stops it and shows how far it has come.
// ---------------------------------------------------------------------------
let g1Watching = "";

function g1CardsName(runId) { return `G1-CARDS-${runId}.json`; }

// The card as the person sees it. modelM8's own rendering (the answer to propose_model_from_text,
// laid out per step) is used when the card has one and the setting asks for it; the free-text
// reading stays the default until the two have been compared.
function g1CardText(card) {
  const fromModelm8 = card.modelm8Card && globalThis.localStorage?.getItem("jaine.g1Card") === "modelm8";
  return fromModelm8 ? card.modelm8Card : card.text;
}

function g1ComposeDesign(draft, cards) {
  const done = draft.processRegister.filter(entry => cards[entry.title]?.status === "done");
  const failed = draft.processRegister.filter(entry => cards[entry.title]?.status === "error");
  let section = "## Processkort (JAIne-analys, EJ GRANSKAD)\n\n";
  for (const entry of done) section += `### ${entry.title}\nKälla: ${entry.file}\n\n${g1CardText(cards[entry.title])}\n\n`;
  if (failed.length) {
    section += "### Kunde inte analyseras\n" +
      failed.map(entry => `- ${entry.title}: ${cards[entry.title].text}`).join("\n") + "\n\n";
  }
  const pending = draft.processRegister.length - done.length - failed.length;
  if (pending) section += `_${pending} processer är inte analyserade ännu._\n\n`;
  const start = draft.design.indexOf("## Processkort");
  const end = draft.design.indexOf("## CATALOG.md");
  let text = start < 0 || end < start ? `${draft.design}\n\n${section}`
    : draft.design.slice(0, start) + section + draft.design.slice(end);
  return g1WithOtherSources(text, draft.otherSources || []);
}

// Documents that are not descriptions of the business (requirements, support), with the reason
// and whether they were sorted from the name or changed when the document was read.
function g1WithOtherSources(text, others) {
  const heading = "## Dokument som inte blev processer";
  const from = text.indexOf(heading);
  if (from >= 0) {
    const next = text.indexOf("\n## ", from + heading.length);
    text = text.slice(0, from) + text.slice(next < 0 ? text.length : next + 1);
  }
  if (!others.length) return text;
  const rows = others.map(item => `| ${String(item.file).replace(/\|/g, "/")} | ${item.kind} | ${item.reason} (${item.decidedBy === "genomläsning" ? "ändrat vid genomläsning" : "förslag"}) |`);
  const table = `${heading} (FÖRSLAG)\n\nKrav och stöd beskriver inte hur verksamheten arbetar. De används som kravkälla och stöd, inte som processer.\n\n| Dokument | Typ | Varför |\n|---|---|---|\n${rows.join("\n")}\n\n`;
  const anchor = text.indexOf("## Föreslagen dokumentrot");
  return anchor < 0 ? `${text}\n\n${table}` : text.slice(0, anchor) + table + text.slice(anchor);
}

function g1HandoffRows(cards) {
  const rows = new Set();
  for (const card of Object.values(cards)) {
    if (card.status !== "done") continue;
    for (const row of card.handoffRows || []) rows.add(row);
    for (const line of (card.text || "").split(/\r?\n/)) {
      const match = line.match(/^\s*(?:[-*]\s*)?Överlämning:\s*(.+)$/i);
      if (!match) continue;
      const parts = match[1].split("|").map(part => part.trim());
      if (parts.length === 3 && parts.every(Boolean)) rows.add(parts.join(" | "));
    }
  }
  return [...rows];
}

function g1AutoSetupText() {
  const label = select => select.selectedOptions?.[0]?.textContent || select.value || "";
  const provider = label($("provider")), model = $("model").value.trim(), repository = label($("repository"));
  return model && provider
    ? `Analysen använder ${provider} · ${model} · repo ${repository || "inget valt"}. Byt i chatten (Ny chatt) om det är fel.`
    : "Ingen provider eller modell är vald än. Välj dem i chatten (Ny chatt) först.";
}

function g1AutoPath(run) {
  return `/v1/projects/${encodeURIComponent(run.projectId)}/ims/runs/${encodeURIComponent(run.id)}/analysis`;
}

// One way to show anything that takes a while, in every step: busy() puts the text in the progress
// line (spinner, never a notice); finished() ends it and gives the notice, green or red.
function busy(id, text) {
  const element = $(id);
  element.dataset.busy = text;
  element.textContent = text;
}

function finished(id, text) {
  const element = $(id);
  delete element.dataset.busy;
  element.textContent = text;
}

function g1AutoStatusText(status) {
  const progress = `${status.done} av ${status.total} processkort klara${status.failed ? `, ${status.failed} misslyckade` : ""}`;
  if (status.state === "running") return `Analyserar på servern: ${progress}${status.current ? ` — nu: ${status.current}` : ""}. Du kan lämna sidan.`;
  if (status.state === "stopping") return `Stoppar efter pågående dokument. ${progress}.`;
  if (status.state === "finished") return `Klart: ${progress}. Granska designunderlaget innan du godkänner G1.`;
  if (status.state === "stopped") return `Stoppad: ${progress}. Starta igen för att fortsätta.`;
  if (status.state === "failed") return `Analysen avbröts: ${status.message || "okänt fel"}. ${progress}.`;
  return status.total ? `${progress}.` : "";
}

async function g1ShowCards(run) {
  const [draft, cards] = await Promise.all([
    readArtifact(run.projectId, `G1-DRAFT-${run.id}.json`),
    readArtifact(run.projectId, g1CardsName(run.id))
  ]);
  if (draft && cards && activeRun?.id === run.id) {
    $("g1-design").value = g1ComposeDesign(JSON.parse(draft.text), JSON.parse(cards.text));
  }
}

// Follows the server job while this run is open in G1; one watcher per run.
async function g1AutoWatch() {
  const run = activeRun;
  if (!run || run.phase !== "g1") return;
  const key = `${run.projectId}/${run.id}`;
  if (g1Watching === key) return;
  g1Watching = key;
  let shown = "";
  try {
    for (;;) {
      if (activeRun?.id !== run.id || activeRun.phase !== "g1") return;
      const status = await request(g1AutoPath(run));
      const active = status.state === "running" || status.state === "stopping";
      (active ? busy : finished)("g1-auto-status", g1AutoStatusText(status));
      $("g1-auto-start").disabled = active;
      $("g1-auto-stop").hidden = !active;
      const signature = `${status.done}/${status.failed}/${status.state}`;
      if (signature !== shown && (status.done || status.failed)) {
        shown = signature;
        await g1ShowCards(run);
      }
      if (!active) return;
      await new Promise(resolve => setTimeout(resolve, 3000));
    }
  } catch (error) {
    finished("g1-auto-status", `Kunde inte läsa analysens status: ${error.message}`);
  } finally {
    if (g1Watching === key) g1Watching = "";
  }
}

async function g1AutoStart() {
  if (!activeProject || !activeRun || activeRun.phase !== "g1") return;
  const status = $("g1-auto-status");
  const setup = {
    repositoryId: $("repository").value, provider: $("provider").value, model: $("model").value.trim()
  };
  $("g1-auto-setup").textContent = g1AutoSetupText();
  if (!setup.repositoryId || !setup.model) {
    status.textContent = "Välj repository och modell i inställningarna först.";
    return;
  }
  $("g1-auto-start").disabled = true;
  try {
    await request(g1AutoPath(activeRun), { method: "POST", body: JSON.stringify({ ...setup, ...reasoningChoice() }) });
    await g1AutoWatch();
  } catch (error) {
    status.textContent = `Analysen kunde inte startas: ${error.message}`;
    $("g1-auto-start").disabled = false;
  }
}

$("g1-auto-start").addEventListener("click", g1AutoStart);
$("g1-auto-stop").addEventListener("click", async () => {
  if (!activeRun) return;
  $("g1-auto-stop").disabled = true;
  try {
    await request(`${g1AutoPath(activeRun)}/stop`, { method: "POST", body: "{}" });
  } catch (error) {
    $("g1-auto-status").textContent = error.message;
  } finally {
    $("g1-auto-stop").disabled = false;
  }
});

$("g1-form").addEventListener("submit", async event => {
  event.preventDefault();
  if (!$("g1-specialist-reviewed").checked) {
    $("project-status").textContent = "G1 kräver verksamhetsspecialistens uttryckliga granskning och godkännande.";
    return;
  }
  const text = $("g1-design").value.trim();
  if (text.length < 40) {
    $("project-status").textContent = "Lägg in ett granskningsbart designunderlag i G1-DESIGN.md innan du godkänner.";
    return;
  }
  try {
    const scope = {
      version: 2, projectId: activeRun.projectId, runId: activeRun.id,
      pilotArea: $("g1-pilot-area").value.trim(),
      pilotProcess: $("g1-pilot-process").value.trim(),
      plannedAreas: g1AreaList($("g1-planned-areas").value),
      processRegister: g1ProcessRegister($("g1-process-register").value)
    };
    const design = `<!-- IMS-G1-SCOPE\n${JSON.stringify(scope)}\n-->\n${text}`;
    parseG1Design(design, activeRun);
    await approveGate("g1", "business_specialist", "G1-DESIGN.md", design, "handoff");
  } catch (error) {
    $("project-status").textContent = `G1-designen kunde inte godkännas: ${error.message}`;
  }
});

$("step-back").addEventListener("click", () => {
  focusedStage = null;
  renderProjectWorkspace();
});

function stepPrompt(stage) {
  const instructions = stage.instructions.map((instruction, index) => `${index + 1}. ${instruction}`).join("\n");
  const g1Output = stage.id === "g1"
    ? "\n\nFör G1: lämna ett kopierbart designutkast med rubriker för processkort, CATALOG.md, SOURCE-MAP.md, föreslagna dokumentrötter och öppna frågor. Föreslå också ett processregister med en rad per process i formen titel | käll-UUID från den låsta baslinjen, inklusive pilotprocessen. Påstå inte att registret är fullständigt om alla källor inte lästs; be om mänsklig granskning. Märk varje punkt som KÄLLSTÖD, FÖRSLAG eller BEHÖVER BEKRÄFTAS. Gissa inte saknade fakta; formulera frågor."
    : "";
  const g2Context = stage.id === "g2"
    ? `\n\nG2-scope för den här körningen:\n- Målrepository-ID: ${activeRun.targetRepositoryId}\n- Språk-ID:n: ${(activeRun.g2Setup?.languageIds || []).join(", ")}\n- Dokumentrot: ${activeRun.g2Setup?.documentRootKey || ""} → ${activeRun.g2Setup?.documentRootValue || ""}\n- Smoke-symbol-ID (om användaren har skapat den): ${activeRun.g2Setup?.smokeSymbolId || "inte angivet"}\n- Tillåt endast lock_write_repository, create_document_root och link_document enligt G2-verktygspolicyn. Saknas dokument- eller beskrivningstyp (kontrollera med list_document_types och list_description_types) får create_document_type eller create_description_type användas med enbart repositoryId, title och languageId för primärspråket (första språket).\n- Kör verify_document_links utan languageId efter smoke-länken och efter G2:s sista skrivning.\n- Kör get_write_scope efter låsningen. G2 kan inte godkännas utan ett registrerat svar från modelM8 3.0 eller senare som visar direktskrivning, krav på lås och lås på målrepositoryt.\n- Skriv aldrig till ett annat repository. Skapa eller ta bort inte smoketestet; användaren gör det manuellt.\n- Läs tillbaka varje ändring och be användaren bekräfta observerade resultat. Checklistor är mänskliga intyg, inte automatiska 2c8-kontroller.`
    : "";
  const designRevision = (activeRun.gateEvidence || []).filter(item =>
    item.gate === "g1" && item.artifactName === "G1-DESIGN.md").at(-1)?.artifactRevision || "";
  const pilotScope = pilotDesignScopeKey === `${activeRun.projectId}/${activeRun.id}/${designRevision}`
    ? pilotDesignScope : null;
  const handoffRevision = (activeRun.gateEvidence || []).filter(item => item.gate === "handoff").at(-1)?.artifactRevision || "";
  const handoff = pilotHandoffKey === `${activeRun.projectId}/${activeRun.id}/${handoffRevision}`
    ? pilotHandoff : null;
  const handoffCharacters = Array.from(handoff?.handoffContract || "");
  const handoffExcerpt = handoffCharacters.slice(0, 1200).join("") +
    (handoffCharacters.length > 1200 ? "\n[Avkortat: be användaren tillföra relevanta delar ur hela handoff-underlaget i Pilot-vyn.]" : "");
  const baselineContext = `\n\nLåst plan: ${activeRun.plan.sourceId}; kompletterande baslinjekällor: ${(activeRun.sourceBaseline || []).length}. ` +
    `Källorna visas i projektet och väljs en åt gången i chatten. ` +
    `Endast den valda källan bifogas aktuellt meddelande och den kan vara avkortad. ` +
    `Anta inte att du har läst övriga källor; be användaren välja relevanta underlag och redovisa saknat källstöd.`;
  const pilotContext = stage.id === "pilot"
    ? `\n\nPilotens målrepository-ID: ${activeRun.targetRepositoryId}\n` +
      `Godkänt pilotområde: ${pilotScope?.pilotArea || "G1-designen är inte inläst"}\n` +
      `Godkänd pilotprocess: ${pilotScope?.pilotProcess || "G1-designen är inte inläst"}\n` +
      `Granskat handoff-kontrakt:\n${handoffExcerpt || "Handoff är inte inläst; stoppa och be användaren läsa in det."}\n` +
      `Detaljmodell-ID:n: ${(activeRun.pilotEvidence?.detailModelIds || []).join(", ") || "inte sparade"}\n` +
      `Översiktsmodell-ID: ${activeRun.pilotEvidence?.overviewModelId || "inte angivet"}\n` +
      `Håll alla ändringar inom målrepositoryt. Föreslå eller utför inga ändringar utan separat verktygsgodkännande. ` +
      `Följ recept 9.1: detaljmodeller först (find_models med en sökning som ingår i titeln före varje ny modell, propose_model_from_text, apply_model_proposal, review_process_model, get_detail_process_scope, link_breakdown direkt och update_titles med verklig text på sekundärspråket i samma omgång). Skapa aldrig en modell vars titel redan finns; reparera den. Bygg pilotens översikt först när get_detail_process_scope finns för varje detaljmodell; den första områdesöversikten görs ofta manuellt. ` +
      `Efter den sista pilotskrivningen: kör review_process_model för varje detaljmodell och eventuell översiktsmodell; översikten granskas med detailModelIds lika med pilotens detaljmodeller (och layoutMode "peerRows" när kartan har parallella rader). ` +
      `Kör get_breakdowns för varje detaljmodell, verify_handoffs, verify_document_links och list_untranslated_symbols ${translationInstruction(activeRun.g2Setup)}. ` +
      `Påstå aldrig att en kontroll är godkänd utan att användaren verifierat resultatet i 2c8. ` +
      `Pilotens kontrollrutor är mänskliga intyg, inte automatiska mätningar. Vid verktygsfel: stoppa och rapportera felet. ` +
      `Gör bara säkra readbacks för att förstå felet; repetera inga mutationer förrän resultatet är avstämt.`
    : "";
  const expansionContext = stage.id === "expansion"
    ? `\n\nExpansionens målrepository-ID: ${activeRun.targetRepositoryId}\n` +
     `Områden från sparad expansionsplan: ${(expansionEvidence?.plannedAreas || []).join(", ") || "inte sparade"}\n` +
     `Aktivt område för skrivningar: ${activeExpansionArea() || "inget – be användaren göra ett område aktivt innan du skriver"}\n` +
     `Följ recept 9.1: kör find_models med en sökning som ingår i titeln före varje ny modell (skapa aldrig en modell med en titel som redan finns; reparera den), propose_model_from_text, apply_model_proposal, review_process_model, get_detail_process_scope, link_breakdown direkt och update_titles med verklig text på sekundärspråket. Bygg områdets översikt först när get_detail_process_scope finns för varje detaljmodell. Kör get_breakdowns för varje detaljmodell efter länkningen.\n` +
     `Arbeta med ett område i taget. Använd review_process_model för varje detaljmodell och eventuell översiktsmodell i området (översikten med detailModelIds lika med områdets detaljmodeller), verify_handoffs och verify_document_links. ` +
     `Kör list_untranslated_symbols utan objectType-filter ${translationInstruction(activeRun.g2Setup)}; ` +
     `läs tillbaka varje resultat och be användaren registrera det. Hitta inte på resultat eller modell-ID:n.`
    : "";
  const l0Context = stage.id === "l0"
    ? `\n\nL0:s målrepository-ID: ${activeRun.targetRepositoryId}\n` +
     `Bygg L0 med create_process_map och layout.mode threeBand (coreDetailModelIds för den linjära kedjan, coreProcessIds för områdesöversikterna). Länka breakdown för varje chevron. Verifiera sedan med review_process_model för L0 med layoutMode "threeBand" och detailModelIds för modellerna på kärnkedjan, och med get_navigation_tree med rootModelId satt till L0-modellens ID. get_breakdowns(L0) är tomt eller 404 eftersom breakdowns ligger på detaljmodellerna; använd det inte som kontroll. Godkända three-band-fynd (process-missing-input-bo-approved) är förväntade. Samla faktiska resultat innan konsulten godkänner.`
    : "";
  const consolidationContext = stage.id === "consolidation"
    ? `\n\nKonsolidering (mallens fas 6) i målrepository ${activeRun.targetRepositoryId}. Skapa inga nya modeller, kartor eller breakdown-länkar; tillåtna rättelser är retarget_vertex_symbol, reuse_symbol, update_titles, confirm_translations, link_document mot G2:s dokumentrot, update_symbol_description, update_model_description och lätta layouträttelser.\n` +
     `Kör verify_handoffs med contract[] för varje rad i handoff-kontraktet (producentens och konsumentens detaljmodell), list_orphan_symbols, list_untranslated_symbols ${translationInstruction(activeRun.g2Setup)}, describe_role för minst en roll och verify_document_links utan languageId. ` +
     `Kör kontrollerna efter den sista rättelsen. Rapportera avvikelser och be användaren registrera resultaten.`
    : "";
  const q4q5Context = stage.id === "q4_q5"
    ? `\n\nQ4/Q5 körs mot målrepository ${activeRun.targetRepositoryId} och den låsta baslinjen.\n` +
     `Q4: get_navigation_tree och verify_process_coverage med rootModelId ${l0Evidence?.modelId || "(ange det verifierade L0-ID:t)"}, samt verify_handoffs, verify_document_links och list_orphan_symbols. ` +
     `Använd exakt expected=${q4Register && q4RegisterKey === `${activeRun.projectId}/${activeRun.id}/${activeRun.gateEvidence.filter(item => item.gate === "g1" && item.artifactName === "G1-DESIGN.md").at(-1)?.artifactRevision || ""}` ? JSON.stringify(q4Register.map(item => ({ title: item.title }))) : "(processregistret har inte kunnat läsas; läs det innan kontrollen körs)"} för verify_process_coverage. ` +
     `Kör list_untranslated_symbols utan objectType-filter ${translationInstruction(activeRun.g2Setup)}.\n` +
     `Q5: mappa plan- och käll-ID:n från baslinjen. Endast verifiering/readback; gör inga reparationsskrivningar eller modelländringar. ` +
     `Rapportera avvikelser som de är och be användaren granska dem.`
    : "";
  const deliveryContext = stage.id === "acceptance"
    ? `\n\nLeverans för målrepository ${activeRun.targetRepositoryId}. Sammanfatta avstämt arbete och kvarvarande mänskliga uppgifter. ` +
     `Ta med de manuella uppgifterna i Modeling Tool: matcha dokumentrötterna efter massländningen, eventuell manuell områdesöversikt och verksamhetens granskning i 2c8 (dokumentpanel, sekundärspråk, breakdown-klick). Lista alla öppna undantag. ` +
     `Modellskrivningar är spärrade i Acceptance; föreslå korrigering som ny spårbar körning, inte som en mutation här.`
    : "";
  return `Vi arbetar i IMS-projektet "${activeProject.definition.name}", steg ${stage.label}: ${stage.title}.\n\n` +
    `${stage.purpose}\n\nGör så här:\n${instructions}${g1Output}\n\n` +
    `Följ IMS-from-plan-arbetsgången. Hjälp mig med just det här steget, skilj tydligt på sådant du vet från källorna och sådant jag behöver bekräfta. ` +
    `Föreslå inga modellskrivningar när steget säger att de är spärrade. Avsluta med ett konkret utkast eller nästa fråga.` +
    `${baselineContext}${g2Context}${pilotContext}${expansionContext}${l0Context}${consolidationContext}${q4q5Context}${deliveryContext}`;
}

$("step-chat").addEventListener("click", async () => {
  if (!activeProject) return;
  const stage = workflowStages[focusedStage ?? currentStageIndex()];
  if (!stage || stage.id === "baseline") return;
  if (session && (!sessionWorkflowScope
      || sessionWorkflowScope.projectId !== activeProject.id
      || sessionWorkflowScope.runId !== activeRun?.id
      || sessionWorkflowScope.phase !== stage.phase)) {
    resetSession();
  }
  const repositoryScopedStages = ["g2", "pilot", "expansion", "l0", "q4_q5", "acceptance"];
  if (repositoryScopedStages.includes(stage.id)) {
    const activeStatus = stage.id === "acceptance"
     ? ["in_progress", "needs_correction"].includes(activeRun?.status)
     : activeRun?.status === "in_progress";
    if (activeRun?.phase !== stage.phase || activeRun.id !== projectRuns[0]?.id || !activeStatus) {
     $("project-status").textContent = `${stage.label}-chatten är endast tillgänglig för den aktiva, pågående körningen.`;
     return;
    }
    const targetRepositoryId = activeRun.targetRepositoryId;
    if (!targetRepositoryId) {
     $("project-status").textContent = `${stage.label} saknar målrepository. Läs om projektet innan du öppnar arbetschatten.`;
     return;
    }
    try {
      if (![...$("repository").children].some(option => option.value === targetRepositoryId)) {
        await loadRepositories();
      }
      const target = [...$("repository").children].find(option => option.value === targetRepositoryId);
      if (!target) throw new Error("Målrepositoryt finns inte i den aktuella 2c8-anslutningen.");
      if ($("repository").value !== targetRepositoryId) {
        $("repository").value = targetRepositoryId;
        saveLast({ repositoryId: targetRepositoryId });
        resetSession();
        updateStart();
        refreshChats();
      }
    } catch (error) {
      $("project-status").textContent = `${stage.label}-chatten kunde inte låsas till målrepositoryt: ${error.message}`;
      return;
    }
  }
  selectedProjectSource = activeRun?.plan?.sourceId || "";
  renderProjectSources();
  $("message").value = stepPrompt(stage);
  workflowChatRepositoryLocked = repositoryScopedStages.includes(stage.id);
  showView("chat");
  $("message").focus();
});

$("chat-back").addEventListener("click", () => {
  showView("workspace");
  if (activeRun) void loadWorkflowToolEvents(activeRun, true);
});
armedDelete($("project-delete"), "Klicka igen för att radera projektet för gott",
  () => activeProject ? deleteProject(activeProject) : Promise.resolve());

$("workspace-back").addEventListener("click", () => {
  if (activeView === "chat" && activeProject) {
    showView("workspace");
    if (activeRun) void loadWorkflowToolEvents(activeRun, true);
  } else {
    showView("library");
  }
});

$("project-source").addEventListener("change", () => {
  selectedProjectSource = $("project-source").value;
});

function isAccepted(run, gate, actor) {
  const decision = run.decisions.filter(item => item.gate === gate).at(-1);
  return decision?.actor === actor && decision.outcome === "accepted" &&
    run.gateEvidence.some(evidence => evidence.gate === gate);
}

function rerunBaseline(run, planSourceId, sourceIds) {
  const oldSources = run.sourceBaseline.map(source => source.sourceId);
  const newSources = [...sourceIds];
  const oldByName = new Map(oldSources.map(id => [sourceName(id), id]));
  const newByName = new Map(newSources.map(id => [sourceName(id), id]));
  const added = newSources.filter(id => !oldSources.includes(id) && !oldByName.has(sourceName(id)));
  const removed = oldSources.filter(id => !newSources.includes(id) && !newByName.has(sourceName(id)));
  const changed = [];
  for (const [name, oldId] of oldByName) {
    const newId = newByName.get(name);
    if (newId && newId !== oldId) changed.push({ name, oldId, newId });
  }
  const planChanged = planSourceId !== run.plan.sourceId;
  return { added, removed, changed, planChanged,
    same: !planChanged && !added.length && !removed.length && !changed.length };
}

function populateRerunSources(run) {
  $("rerun-plan-source").replaceChildren();
  const plans = sourceEntries.filter(entry => entry.kind === "plan");
  for (const entry of plans) $("rerun-plan-source").add(new Option(entry.name, entry.sourceId));
  if (!plans.some(entry => entry.sourceId === run.plan.sourceId)) {
    $("rerun-plan-source").add(new Option(sourceName(run.plan.sourceId), run.plan.sourceId));
  }
  $("rerun-plan-source").value = run.plan.sourceId;
  $("rerun-source-list").replaceChildren();
  const legend = document.createElement("legend");
  legend.textContent = "Underlag i den nya baslinjen";
  $("rerun-source-list").append(legend);
  for (const entry of sourceEntries.filter(item => item.kind !== "plan")) {
    const label = document.createElement("label");
    label.className = "rerun-source-option";
    const checkbox = document.createElement("input");
    checkbox.type = "checkbox";
    checkbox.value = entry.sourceId;
    checkbox.checked = run.sourceBaseline.some(source => source.sourceId === entry.sourceId);
    const name = document.createElement("span");
    name.textContent = entry.name;
    label.append(checkbox, name);
    $("rerun-source-list").append(label);
  }
}

function selectedRerunSources() {
  return [...$("rerun-source-list").children]
    .flatMap(label => label.children || [])
    .filter(child => child.type === "checkbox" && child.checked)
    .map(child => child.value);
}

function allowedStartPhases(run, baselineSame) {
  const phases = [{ phase: "g0", label: "G0 — börja om från förberedelsen" }];
  if (!baselineSame || ["blocked", "needs_correction"].includes(run.status)) return phases;
  const candidates = [
    ["g1", [["g0", "consultant"]]],
    ["handoff", [["g0", "consultant"], ["g1", "business_specialist"]]],
    ["g2", [["g0", "consultant"], ["g1", "business_specialist"]]],
    ["pilot", [["g0", "consultant"], ["g1", "business_specialist"], ["g2", "consultant"]]],
    ["expansion", [["g0", "consultant"], ["g1", "business_specialist"], ["g2", "consultant"], ["g3", "business_specialist"]]],
    ["l0", [["g0", "consultant"], ["g1", "business_specialist"], ["g2", "consultant"], ["g3", "business_specialist"], ["expansion", "consultant"]]],
    ["consolidation", [["g0", "consultant"], ["g1", "business_specialist"], ["g2", "consultant"], ["g3", "business_specialist"], ["expansion", "consultant"], ["l0", "consultant"]]],
    ["q4_q5", [["g0", "consultant"], ["g1", "business_specialist"], ["g2", "consultant"], ["g3", "business_specialist"], ["expansion", "consultant"], ["l0", "consultant"], ["consolidation", "consultant"]]],
    ["acceptance", [["g0", "consultant"], ["g1", "business_specialist"], ["g2", "consultant"], ["g3", "business_specialist"], ["expansion", "consultant"], ["l0", "consultant"], ["consolidation", "consultant"], ["q4", "consultant"], ["q5", "consultant"]]]
  ];
  const rank = workflowPhaseOrder.indexOf(run.phase);
  for (const [phase, gates] of candidates) {
    if (workflowPhaseOrder.indexOf(phase) <= rank &&
        gates.every(([gate, actor]) => isAccepted(run, gate, actor))) {
      phases.push({ phase, label: `${workflowStages[workflowPhaseOrder.indexOf(phase) + 1].label} — fortsätt från godkänd grind` });
    }
  }
  return phases;
}

function updateRerunComparison() {
  const run = rerunSourceRun?.id === $("rerun-source-run").value ? rerunSourceRun : null;
  if (!run) return;
  const diff = rerunBaseline(run, $("rerun-plan-source").value, selectedRerunSources());
  $("rerun-diff").replaceChildren();
  const summary = document.createElement("strong");
  summary.textContent = diff.same ? "Baslinjen är oförändrad." : "Baslinjen skiljer sig från den valda körningen.";
  $("rerun-diff").append(summary);
  const changes = document.createElement("ul");
  if (diff.planChanged) {
    const item = document.createElement("li");
    item.textContent = `Plan ändrad: ${sourceName(run.plan.sourceId)} → ${sourceName($("rerun-plan-source").value)}`;
    changes.append(item);
  }
  for (const item of diff.changed) {
    const li = document.createElement("li");
    li.textContent = `Underlag ändrat: ${item.name}`;
    changes.append(li);
  }
  for (const id of diff.added) {
    const li = document.createElement("li");
    li.textContent = `Tillagt: ${sourceName(id)}`;
    changes.append(li);
  }
  for (const id of diff.removed) {
    const li = document.createElement("li");
    li.textContent = `Borttaget: ${sourceName(id)}`;
    changes.append(li);
  }
  $("rerun-diff").append(changes);
  const eligible = allowedStartPhases(run, diff.same);
  $("rerun-start-phase").replaceChildren();
  for (const option of eligible) $("rerun-start-phase").add(new Option(option.label, option.phase));
}

$("rerun-open").addEventListener("click", async () => {
  if (!projectRuns.length) return;
  $("rerun-source-run").replaceChildren();
  for (const run of projectRuns) {
    const stage = workflowStages[stageIndexFor(run)];
    $("rerun-source-run").add(new Option(
      `${formatTime(run.createdAtMs)} · ${stage?.label || run.phase} · ${runStatusLabel(run)}`, run.id
    ));
  }
  $("rerun-source-run").value = activeRun?.id || projectRuns[0].id;
  const sourceRunId = $("rerun-source-run").value;
  rerunSourceRun = null;
  $("rerun-status").textContent = "Hämtar baslinje …";
  $("rerun-dialog").showModal?.();
  try {
    rerunSourceRun = await request(
      `/v1/projects/${encodeURIComponent(activeProject.id)}/ims/runs/${encodeURIComponent(sourceRunId)}`
    );
    populateRerunSources(rerunSourceRun);
  } catch (error) {
    $("rerun-status").textContent = `Baslinjen kunde inte läsas: ${error.message}`;
    return;
  }
  $("rerun-source-changes").value = "";
  $("rerun-expected").value = "";
  $("rerun-current-state").value = "";
  $("rerun-status").textContent = "";
  updateRerunComparison();
});

$("rerun-source-run").addEventListener("change", async () => {
  const runId = $("rerun-source-run").value;
  if (!activeProject || !runId) return;
  rerunSourceRun = null;
  $("rerun-status").textContent = "Hämtar baslinje …";
  try {
    rerunSourceRun = await request(
      `/v1/projects/${encodeURIComponent(activeProject.id)}/ims/runs/${encodeURIComponent(runId)}`
    );
    populateRerunSources(rerunSourceRun);
    $("rerun-status").textContent = "";
    updateRerunComparison();
  } catch (error) {
    $("rerun-status").textContent = `Baslinjen kunde inte läsas: ${error.message}`;
  }
});
$("rerun-plan-source").addEventListener("change", updateRerunComparison);
$("rerun-source-list").addEventListener("change", updateRerunComparison);
$("rerun-cancel").addEventListener("click", () => {
  rerunSourceRun = null;
  $("rerun-dialog").close?.();
});

$("rerun-form").addEventListener("submit", async event => {
  event.preventDefault();
  const sourceRun = rerunSourceRun?.id === $("rerun-source-run").value ? rerunSourceRun : null;
  if (!sourceRun) {
    $("rerun-status").textContent = "Läs in den valda körningen innan du skapar en ny.";
    return;
  }
  const sourceIds = selectedRerunSources();
  const diff = rerunBaseline(sourceRun, $("rerun-plan-source").value, sourceIds);
  const startPhase = $("rerun-start-phase").value;
  if (!diff.same && startPhase !== "g0") {
    $("rerun-status").textContent = "En ändrad baslinje kan endast starta om från G0.";
    return;
  }
  const review = {
    sourceChanges: $("rerun-source-changes").value.trim(),
    expectedChanges: $("rerun-expected").value.trim(),
    observedCurrentState: $("rerun-current-state").value.trim()
  };
  if (Object.values(review).some(value => !value)) {
    $("rerun-status").textContent = "Beskriv källändringar, förväntade 2c8-ändringar och observerat nuläge innan du fortsätter.";
    return;
  }
  const bodyWithoutId = {
    planSourceId: $("rerun-plan-source").value,
    sourceIds,
    targetRepositoryId: sourceRun.targetRepositoryId,
    sourceRunId: sourceRun.id,
    startPhase,
    rerunReview: review
  };
  const signature = JSON.stringify(bodyWithoutId);
  if (!pendingFork || pendingFork.signature !== signature) {
    const runId = randomId();
    pendingFork = { signature, runId, body: { runId, ...bodyWithoutId } };
  }
  $("rerun-submit").disabled = true;
  $("rerun-status").textContent = "Skapar en ny, separat körning …";
  try {
    const created = await request(`/v1/projects/${encodeURIComponent(activeProject.id)}/ims/runs`, {
      method: "POST", body: JSON.stringify(pendingFork.body)
    });
    pendingFork = null;
    rerunSourceRun = null;
    $("rerun-dialog").close?.();
    projectRuns = await loadRuns(activeProject.id);
    activeRun = created;
    focusedStage = null;
    await restoreCurrentEvidence();
    $("project-status").textContent = "";
    renderProjectWorkspace();
  } catch (error) {
    $("rerun-status").textContent = `Ny körning kunde inte skapas: ${error.message}. Den gamla körningen är oförändrad.`;
  } finally {
    $("rerun-submit").disabled = false;
  }
});

function openProjectLibrary() {
  activeProject = null;
  activeRun = null;
  projectRuns = [];
  sourceEntries = [];
  selectedProjectSource = "";
  showView("library");
  refreshProjects();
}

$("workspace-back").addEventListener("click", () => {
  if (activeView === "chat" && activeProject) {
    showView("workspace");
  } else {
    openProjectLibrary();
  }
});

function updateStart() {
  $("start").disabled = !loggedIn || !$("repository").value || !$("model").value;
  // The chat starts with the first message, so it can be written as soon as one could start.
  if (!session) {
    $("message").disabled = $("start").disabled;
    $("send").disabled = $("start").disabled;
  }
}

// Asks the agent to end the session's running answer. A call already sent to 2c8
// is not interrupted.
function stopTurn(sessionId) {
  return request("/v1/chat/stop", {
    method: "POST", body: JSON.stringify({ sessionId }), keepalive: true
  });
}

function showSessionApproval(active) {
  sessionApproval = active;
  $("session-approval").hidden = !active;
  $("revoke-approval").disabled = false;
}

function revokeApproval(sessionId) {
  return request("/v1/session/approval/revoke", {
    method: "POST", body: JSON.stringify({ sessionId }), keepalive: true
  });
}

// Asks the agent, so a banner never claims an approval the agent does not hold.
async function refreshSessionApproval(sessionId, generation) {
  const state = await request(`/v1/session/approval?sessionId=${encodeURIComponent(sessionId)}`);
  if (generation === sessionGeneration) showSessionApproval(state.active === true);
}

// The provider choice of a new chat gives way to a line about the chat that is going on.
function showSetup(summary) {
  $("setup-notes").hidden = summary !== null;
  $("session-summary").hidden = summary === null;
  $("session-summary").textContent = summary ?? "";
}

function resetSession() {
  sessionGeneration++;
  // Leaving a chat stops its answer and denies the change it was asking about.
  if (chatPending && session) stopTurn(session).catch(() => {});
  openDecision?.(false);
  // A chat that is left asks again.
  if (sessionApproval && session) revokeApproval(session).catch(() => {});
  showSessionApproval(false);
  activeChat = null;
  showReasoning(undefined);
  $("model").disabled = models.length === 0;
  $("stop").hidden = true;
  chatPending = false;
  session = null;
  sessionProvider = null;
  sessionWorkflowScope = null;
  repository = null;
  showSetup(null);
  $("conversation").replaceChildren();
  $("session-status").textContent = "";
  $("chat-status").textContent = "";
  $("chat-progress").textContent = "";
  showDraft("");
  updateStart();
}

function showModelDetails() {
  const model = models.find(item => item.id === $("model").value);
  $("model-details-container").hidden = !model;
  $("model-details").textContent = model ? JSON.stringify(model.metadata, null, 2) : "";
  // The reasoning level of the chosen model is offered before the chat starts too.
  if (!session) showReasoning(model);
}

// A model that can only switch thinking lists off and on.
function reasoningLabel(level) {
  if (level === "off") return "av";
  return level === "on" ? "på" : level;
}

function showReasoning(model) {
  const metadata = model?.metadata;
  const listed = metadata?.supportedReasoningEfforts;
  reasoningLevels = (Array.isArray(listed) ? listed : [])
    .filter(level => typeof level === "string" && /^[a-z]{1,16}$/.test(level));
  const standard = metadata?.defaultReasoningEffort;
  const select = $("reasoning");
  sessionModel = model?.id ?? null;
  select.replaceChildren(
    new Option(typeof standard === "string"
      ? `Modellens standard (${reasoningLabel(standard)})` : "Modellens standard", ""),
    ...reasoningLevels.map(level => new Option(reasoningLabel(level), level)));
  const chosen = chosenReasoning.get(sessionModel);
  // Steerable models start on "low": long jobs such as document analysis and the pilot take far too
  // long on a model's own default. The person can still pick another level.
  select.value = reasoningLevels.includes(chosen) ? chosen : (reasoningLevels.includes("low") ? "low" : "");
  $("reasoning-container").hidden = !reasoningLevels.length;
}

// The level sent with a request; without one the model's default applies.
function reasoningChoice() {
  const level = $("reasoning").value;
  return reasoningLevels.includes(level) ? { reasoningEffort: level } : {};
}

// Lets a local model read the instructions and tools before the first question.
// Nothing depends on it, so a failure only means that question waits.
function warmUp() {
  if (!session || sessionProvider !== "ollama") return;
  request("/v1/chat/warmup", { method: "POST",
    body: JSON.stringify({ sessionId: session, ...reasoningChoice() }) }).catch(() => {});
}

$("reasoning").addEventListener("change", () => {
  if (!sessionModel) return;
  chosenReasoning.set(sessionModel, $("reasoning").value);
  warmUp();
});

// The model last used with a provider, kept by the agent. Without an answer the
// first listed model is chosen.
function savedModel(provider) {
  return request(`/simple/model-choice?provider=${encodeURIComponent(provider)}`)
    .then(choice => choice.model, () => undefined);
}

function saveModel(provider, model) {
  request("/simple/model-choice", { method: "POST",
    body: JSON.stringify({ provider, model }) }).catch(() => {});
}

// The provider and repository chosen last, kept by the agent like the model.
let lastChoice = {};
const lastChoiceLoaded = token
  ? request("/simple/last-choice").then(choice => { lastChoice = choice || {}; }, () => {})
  : Promise.resolve();

function saveLast(part) {
  Object.assign(lastChoice, part);
  request("/simple/last-choice", { method: "POST", body: JSON.stringify(part) }).catch(() => {});
}

async function loadModels() {
  const select = $("model");
  models = [];
  showModelDetails();
  select.disabled = true;
  select.replaceChildren(new Option("Hämtar modeller …", ""));
  $("retry-models").hidden = true;
  $("models-status").textContent = "Hämtar tillgängliga modeller …";
  const provider = $("provider").value;
  const generation = providerGeneration;
  updateStart();
  try {
    const [data, saved] = await Promise.all([
      request(`/v1/providers/${encodeURIComponent(provider)}/models`), savedModel(provider)]);
    if (generation !== providerGeneration) return;
    if (!Array.isArray(data.models) || !data.models.length) {
      throw new Error("Inga tillgängliga modeller hittades.");
    }
    models = data.models;
    select.replaceChildren();
    for (const model of data.models) select.add(new Option(model.name, model.id));
    select.value = data.models.some(model => model.id === saved) ? saved : data.models[0].id;
    select.disabled = false;
    showModelDetails();
    $("models-status").textContent = `${data.models.length} ${data.models.length === 1 ? "modell" : "modeller"} tillgänglig${data.models.length === 1 ? "" : "a"}.`;
  } catch (error) {
    if (generation !== providerGeneration) return;
    select.replaceChildren(new Option("Inga modeller hämtade", ""));
    $("models-status").textContent = error.message;
    $("retry-models").hidden = false;
  }
  updateStart();
}

$("retry-models").addEventListener("click", loadModels);
$("model").addEventListener("change", () => {
  if (session) return changeModel();
  if ($("model").value) saveModel($("provider").value, $("model").value);
  showModelDetails();
  updateStart();
});

async function selectProvider() {
  providerGeneration++;
  resetSession();
  loggedIn = false;
  models = [];
  showModelDetails();
  $("model").disabled = true;
  $("model").replaceChildren(new Option("Välj eller logga in på provider", ""));
  $("retry-models").hidden = true;
  $("models-status").textContent = "";
  const provider = providers.find(item => item.id === $("provider").value);
  const generation = providerGeneration;
  $("login").disabled = !provider || !provider.enabled || !provider.requiresLogin;
  $("login-status").textContent = provider?.requiresLogin ? "Logga in för att hämta modeller." : "";
  if (provider?.enabled && provider.requiresLogin) {
    try {
      const status = await request(`/v1/providers/${encodeURIComponent(provider.id)}/login`);
      if (generation !== providerGeneration) return;
      if (status.status === "ready") {
        loggedIn = true;
        $("login").disabled = true;
        $("login-status").textContent = "Inloggad.";
        await loadModels();
      } else if (status.status === "pending") {
        $("login").disabled = true;
        $("login-status").textContent = "Inloggning pågår.";
        await waitForLogin(provider.id, generation);
      } else if (status.status === "failed") {
        $("login-status").textContent = status.error || "Inloggningen misslyckades.";
      }
    } catch (error) {
      if (generation !== providerGeneration) return;
      $("login-status").textContent = error.message;
      $("login").disabled = false;
    }
  }
  if (provider?.enabled && !provider.requiresLogin) {
    loggedIn = true;
    await loadModels();
  }
  updateStart();
}

$("provider").addEventListener("change", selectProvider);

// The providers are listed in the middle until a chat has started.
function showProviderChoices() {
  $("provider-choices").replaceChildren(...providers.map(provider => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "choice";
    button.setAttribute("role", "radio");
    button.setAttribute("aria-checked", String(provider.id === $("provider").value));
    const name = document.createElement("span");
    name.textContent = provider.name || provider.id;
    button.append(name);
    button.addEventListener("click", () => {
      if ($("provider").value === provider.id) return;
      $("provider").value = provider.id;
      saveLast({ provider: provider.id });
      showProviderChoices();
      selectProvider();
    });
    return button;
  }));
}

async function loadProviders() {
  try {
    await lastChoiceLoaded;
    const data = await request("/v1/providers");
    if (!Array.isArray(data.providers)) throw new Error("Ogiltigt providersvar.");
    providers = data.providers.filter(provider => provider.enabled);
    if (!providers.length) throw new Error("Inga aktiva providers hittades.");
    $("provider").replaceChildren();
    for (const provider of providers) $("provider").add(new Option(provider.name || provider.id, provider.id));
    $("provider").value = (providers.find(item => item.id === lastChoice.provider) ?? providers[0]).id;
    $("provider").disabled = false;
    showProviderChoices();
    await selectProvider();
  } catch (error) {
    $("login-status").textContent = error.message;
  }
}

function showMessage(role, text) {
  const element = document.createElement("div");
  element.className = `message ${role === "Du" ? "user" : ""}`;
  const title = document.createElement("strong");
  title.textContent = role;
  const body = document.createElement("div");
  body.textContent = text;
  element.append(title, body);
  $("conversation").append(element);
  element.scrollIntoView({ block: "nearest" });
}

function decisionSummary(approvals) {
  const outcomes = { approved: "godkänt", denied: "nekat", timedOut: "inget svar i tid",
    unavailable: "kunde inte visas",
    notRecorded: "godkänt men inte sparat, utfördes inte" };
  return approvals.map(item => `${item.tool}: ${
    item.bySession === true && item.decision === "approved"
      ? "godkänt automatiskt för sessionen" : outcomes[item.decision] || "okänt"}`).join("\n");
}

function changeWarning(approved) {
  return `Svaret misslyckades, men godkända anrop kan redan ha utförts: ${approved.join(", ")}. ` +
    "Kontrollera i 2c8 innan du försöker igen.";
}

function progressText(progress) {
  if (!progress.running) return "";
  const steps = progress.steps || [];
  const count = progress.count || 0;
  const model = progress.draft ? "skriver svaret"
    : progress.thinking ? "modellen tänker" : "väntar på modellen";
  const doing = { model, tool: `kör ${progress.tool}` }[progress.phase];
  const calls = steps.map(step => step.failed ? `${step.tool} (misslyckades)` : step.tool);
  // Only the latest calls are listed.
  if (count > calls.length) calls.unshift("…");
  // Before the first request the agent checks the model and the write lock.
  if (!progress.phase && !count) return "Förbereder svaret …";
  return [
    doing ? `Steg ${count + 1}: ${doing} (${progress.seconds} s).` : "",
    calls.length ? `Anrop: ${calls.join(", ")}.` : ""
  ].filter(Boolean).join(" ");
}

// The answer being written. It is replaced by the finished one.
function showDraft(text) {
  const draft = $("chat-draft");
  if (draft.textContent === text && draft.hidden === (text === "")) return;
  const appears = draft.hidden && text !== "";
  // Follows the newest words of a long answer, unless the reader has scrolled up.
  const following = !(draft.scrollHeight - draft.clientHeight - draft.scrollTop > 24);
  draft.textContent = text;
  draft.hidden = text === "";
  if (appears) draft.scrollIntoView({ block: "nearest" });
  if (following) draft.scrollTop = draft.scrollHeight;
}

// Shows how far the running answer has come. Returns a function that ends it.
function watchProgress(sessionId, generation) {
  let busy = false;
  let ended = false;
  const timer = setInterval(async () => {
    // A chat that has been left is not asked about.
    if (busy || generation !== sessionGeneration) return;
    busy = true;
    try {
      const progress = await request(`/v1/chat/progress?sessionId=${encodeURIComponent(sessionId)}`);
      if (!ended && generation === sessionGeneration) {
        $("chat-progress").textContent = progressText(progress);
        showDraft(progress.running && typeof progress.draft === "string" ? progress.draft : "");
      }
    } catch {
      // The answer itself reports failures.
    } finally { busy = false; }
    // Often enough for the answer to appear as it is written.
  }, 400);
  return () => {
    ended = true;
    clearInterval(timer);
    if (generation !== sessionGeneration) return;
    $("chat-progress").textContent = "";
    showDraft("");
  };
}

const CALL_VERBS = {
  move_canvas_vertices: "Flytta symboler",
  update_titles: "Ändra titlar",
  update_model_description: "Ändra beskrivningen av modellen",
  update_symbol_description: "Ändra beskrivningen av symboler",
  add_process_step: "Lägga till processteg",
  place_in_swimlane: "Placera objekt i simbanor",
  create_canvas_edge: "Skapa kopplingar",
  update_canvas_edges: "Ändra kopplingar",
  reuse_symbol: "Återanvända symboler",
  retarget_vertex_symbol: "Byta symbol på objekt",
  set_step_io: "Ändra in- och utdata för ett steg",
  set_activity_performer: "Ändra vem som utför en aktivitet",
  set_activity_used_by: "Ändra vem som använder en aktivitet",
  set_activity_controls: "Ändra styrning av en aktivitet",
  create_breakdown: "Skapa nedbrytning",
  link_breakdown: "Länka nedbrytning",
  link_document: "Länka dokument",
  create_layer: "Skapa lager",
  create_process_model: "Skapa processmodell",
  create_process_map: "Skapa processkarta",
  apply_model_proposal: "Genomföra ett förslag till modellen",
  update_swimlane_settings: "Ändra inställningar för simbanor",
  confirm_translations: "Bekräfta översättningar",
  delete_model: "Ta bort modellen",
  lock_write_repository: "Låsa upp repot för skrivning",
};

// Says in plain words what is changed, so that the user knows what is approved.
function describeCall(approval) {
  const verb = CALL_VERBS[approval.tool] || `Köra ${approval.tool}`;
  const args = approval.arguments || {};
  let what = verb;
  if (approval.tool === "move_canvas_vertices" && Array.isArray(args.vertices)) {
    what = args.vertices.length === 1 ? "Flytta 1 symbol" : `Flytta ${args.vertices.length} symboler`;
  }
  if (approval.modelTitle) return `${what} i modellen "${approval.modelTitle}"`;
  return args.modelId ? `${what} i en modell` : what;
}

// Resolves with false, true or "session".
function askApproval(approval) {
  return new Promise(resolve => {
    const card = document.createElement("div");
    card.className = "message approval";
    const title = document.createElement("strong");
    title.textContent = "Bekräfta ändring i 2c8";
    const summary = document.createElement("div");
    summary.textContent = `${describeCall(approval)}. (Anrop: ${approval.tool}.)` +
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
    deny.className = "deny";
    // The answer is written below the card, as a message of its own.
    const answered = text => {
      const note = document.createElement("div");
      note.className = "approval-note";
      note.textContent = text;
      $("conversation").append(note);
    };
    const decide = (approved, text) => {
      if (openDecision !== decide) return;
      openDecision = null;
      clearTimeout(expiry);
      approve.disabled = deny.disabled = approveAll.disabled = true;
      answered(text || (approved === "session" ? "Godkänt för sessionen."
        : approved ? "Godkänt." : "Nekat."));
      resolve(approved);
    };
    openDecision = decide;
    // An unanswered question is denied here too, which also fetches the final reply.
    const expiry = setTimeout(() => {
      decide(false, "Tiden gick ut. Nekat.");
    }, approval.expiresInSeconds * 1000);
    approve.addEventListener("click", () => decide(true));
    deny.addEventListener("click", () => decide(false));
    approveAll.addEventListener("click", () => decide("session"));
    const choices = approval.sessionApprovable === true ? [approve, approveAll, deny] : [approve, deny];
    card.append(title, summary, details, ...choices);
    $("conversation").append(card);
    card.scrollIntoView({ block: "nearest" });
  });
}

async function waitForLogin(provider, generation) {
  for (let attempt = 0; attempt < 300; attempt++) {
    await new Promise(resolve => setTimeout(resolve, 1500));
    const result = await request(`/v1/providers/${encodeURIComponent(provider)}/login`);
    if (generation !== providerGeneration) return;
    if (result.status === "ready") {
      loggedIn = true;
      $("login-status").textContent = "Inloggad.";
      await loadModels();
      return;
    }
    if (result.status === "failed") throw new Error(result.error || "Inloggningen misslyckades.");
    if (result.status !== "pending") throw new Error("Ogiltig inloggningsstatus.");
  }
  throw new Error("Inloggningen tog för lång tid.");
}

$("login").addEventListener("click", async () => {
  $("login").disabled = true;
  $("login-status").textContent = "Slutför inloggningen i sidan som öppnas.";
  const provider = $("provider").value;
  const generation = providerGeneration;
  try {
    await request(`/v1/providers/${encodeURIComponent(provider)}/login`, { method: "POST" });
    await waitForLogin(provider, generation);
  } catch (error) {
    if (generation !== providerGeneration) return;
    $("login-status").textContent = error.message;
    $("login").disabled = false;
  }
});

// Once modelM8 has been started the fields stay editable: a change is saved for
// the next start, and the saved settings can be forgotten.
function lockConnection() {
  $("save-settings").hidden = false;
}

async function loadRepositories() {
  const data = await request("/simple/repositories");
  await lastChoiceLoaded;
  availableRepositories = Array.isArray(data.repositories) ? data.repositories : [];
  repositoriesLoaded = true;
  const select = $("repository");
  select.replaceChildren(new Option("Välj repo", ""));
  for (const repo of data.repositories) select.add(new Option(repo.name, repo.id));
  if (!data.repositories.length) {
    throw new Error("Inga repon hittades. Starta om JAIne och kontrollera 2c8-adressen och nyckeln.");
  }
  select.disabled = false;
  if (data.repositories.some(repo => repo.id === lastChoice.repositoryId)) {
    select.value = lastChoice.repositoryId;
    refreshChats();
  }
  $("connect-hint").hidden = true;
  $("connect").disabled = true;
  // Show the choice the running connection was started with, also after a reload.
  if (typeof data.writesAllowed === "boolean") $("writes").checked = data.writesAllowed;
  const access = $("writes").checked ? "tillåtna" : "avstängda";
  $("connect-status").textContent =
    `${data.repositories.length} repon hämtade. Ändring och radering är ${access}. ` +
    "Ändrade inställningar gäller efter att JAIne har startats om.";
  updateStart();
}

async function waitForModelm8() {
  for (let attempt = 0; attempt < 60; attempt++) {
    const health = await request("/health");
    if (health.modelm8ProcessConnected) return;
    if (health.modelm8Process?.state === "failed") {
      throw new Error(
        "modelM8 kunde inte starta med de här inställningarna. Ändra dem och spara, " +
        "starta sedan om JAIne.");
    }
    await new Promise(resolve => setTimeout(resolve, 1000));
  }
  throw new Error("Anslutningen tog för lång tid. Starta om JAIne och försök igen.");
}

async function connect() {
  $("connect").disabled = true;
  $("connect-status").textContent = "Ansluter till 2c8 …";
  try {
    const health = await request("/health");
    // modelM8 accepts settings once; a retry only waits and fetches the repositories again.
    if (health.modelm8Process?.state === "awaiting_key") {
      await request("/simple/connect", { method: "POST", body: JSON.stringify({
        baseUrl: $("base-url").value.trim(), apiKey: $("api-key").value,
        allowWrites: $("writes").checked
      }) });
      $("api-key").value = "";
    }
    lockConnection();
    await waitForModelm8();
    await loadRepositories();
  } catch (error) {
    $("connect-status").textContent = error.message;
    $("connect").disabled = false;
  }
}

$("connect").addEventListener("click", connect);

$("save-settings").addEventListener("click", async () => {
  $("connect-status").textContent = "Sparar …";
  try {
    const body = { baseUrl: $("base-url").value.trim(), allowWrites: $("writes").checked };
    // Left empty, the saved key is kept for the same address.
    if ($("api-key").value) body.apiKey = $("api-key").value;
    await request("/v1/settings/2c8", { method: "PUT", body: JSON.stringify(body) });
    $("api-key").value = "";
    $("connect-status").textContent = "Sparat. Starta om JAIne för att använda inställningarna.";
  } catch (error) {
    $("connect-status").textContent = error.message;
  }
});

confirmed($("forget-settings"), "Bekräfta: glöm sparade inställningar", async () => {
  try {
    await request("/v1/settings", { method: "DELETE" });
    $("api-key").value = "";
    $("connect-status").textContent =
      "Sparade inställningar borttagna. JAIne ansluter inte själv nästa gång.";
  } catch (error) {
    $("connect-status").textContent = error.message;
  }
});

async function resumeConnection() {
  try {
    const health = await request("/health");
    if (!health.modelm8ProcessConnected) {
      if (health.modelm8Process?.state === "starting") {
        // Started by itself with the settings saved at the last start.
        lockConnection();
        $("connect").disabled = true;
        $("connect-status").textContent = "Ansluter med sparade inställningar …";
        await waitForModelm8();
        await loadRepositories();
      } else if (health.modelm8Process?.state === "awaiting_key") {
        openSettings();
      } else if (health.modelm8Process?.state === "failed") {
        // The saved settings were not accepted. Say so where it is seen.
        lockConnection();
        $("connect-status").textContent =
          "Anslutningen med de sparade inställningarna misslyckades. Ändra dem och spara, " +
          "starta sedan om JAIne, eller glöm dem.";
        openSettings();
      }
      return;
    }
    lockConnection();
    $("connect").disabled = true;
    await loadRepositories();
  } catch (error) {
    $("connect-status").textContent = error.message;
    $("connect").disabled = false;
    // Saved settings that no longer work must be possible to change.
    lockConnection();
    openSettings();
  }
}

$("repository").addEventListener("change", () => {
  if ($("repository").value) saveLast({ repositoryId: $("repository").value });
  resetSession();
  updateStart();
  refreshChats();
});

// A destructive button acts on a second click that follows soon.
function confirmed(button, question, action) {
  const label = button.textContent;
  let asked = 0;
  const disarm = () => { asked = 0; button.textContent = label; };
  button.addEventListener("blur", disarm);
  button.addEventListener("click", async () => {
    if (button.textContent !== question || Date.now() - asked > 10000) {
      asked = Date.now();
      button.textContent = question;
      return;
    }
    disarm();
    await action();
  });
}

// Without an ID every saved chat is removed.
async function deleteChat(id) {
  try {
    await request(id ? `/simple/chats/${encodeURIComponent(id)}` : "/simple/chats",
      { method: "DELETE" });
    const active = activeChat && (!id || id === activeChat);
    if (active) activeChat = null;
    $("saved-status").textContent = active
      ? "Den pågående chatten sparas inte längre. Kryssa ur och i rutan för att spara den igen."
      : "";
  } catch (error) {
    $("saved-status").textContent = error.message;
  }
  await refreshChats();
}

function savedChatCard(chat) {
  const card = document.createElement("div");
  card.className = chat.id === activeChat ? "saved-chat active" : "saved-chat";
  const title = document.createElement("strong");
  title.textContent = chat.title;
  const details = document.createElement("small");
  details.textContent = `${new Date(chat.updated * 1000).toLocaleString("sv-SE")} · ` +
    `${providerName(chat.provider)} · ${chat.model} · ${chat.turns} meddelanden`;
  const open = document.createElement("button");
  open.type = "button";
  open.textContent = "Öppna";
  open.addEventListener("click", () => openChat(chat));
  const remove = document.createElement("button");
  remove.type = "button";
  remove.className = "deny";
  remove.textContent = "Ta bort";
  confirmed(remove, "Bekräfta borttagning", () => deleteChat(chat.id));
  card.append(title, details, open, remove);
  // The whole row opens the chat; its buttons keep their own meaning.
  card.addEventListener("click", event => {
    if (event?.target?.tagName !== "BUTTON") openChat(chat);
  });
  return card;
}

// The chats the agent keeps for the chosen repository.
async function refreshChats() {
  const generation = ++chatListGeneration;
  try {
    const data = await request(
      `/simple/chats?repositoryId=${encodeURIComponent($("repository").value)}`);
    if (generation !== chatListGeneration) return;
    $("save-chats").checked = data.saving === true;
    $("save-chats").disabled = false;
    $("saved-chats").replaceChildren(...data.chats.map(savedChatCard));
  } catch (error) {
    if (generation === chatListGeneration) $("saved-status").textContent = error.message;
  }
}

// Asks the agent to save the session. The chat goes on if it cannot.
async function saveChat(sessionId) {
  try {
    const result = await request("/simple/chats/track",
      { method: "POST", body: JSON.stringify({ sessionId }) });
    $("saved-status").textContent = "";
    return result.chatId;
  } catch (error) {
    $("saved-status").textContent = `Chatten sparas inte: ${error.message}`;
    return null;
  }
}

$("save-chats").addEventListener("change", async () => {
  const saving = $("save-chats").checked;
  $("save-chats").disabled = true;
  try {
    await request("/simple/chats/saving",
      { method: "POST", body: JSON.stringify({ saving }) });
    $("saved-status").textContent = saving
      ? "" : "Inget nytt sparas. Sparade chattar ligger kvar tills du tar bort dem.";
    if (saving && session) {
      const sessionId = session;
      const chatId = await saveChat(sessionId);
      if (session === sessionId) {
        activeChat = chatId;
        // An opened chat may have said that it would not be saved.
        if (chatId) $("session-status").textContent = "Chatten sparas.";
      }
    }
  } catch (error) {
    $("saved-status").textContent = error.message;
  }
  await refreshChats();
});

confirmed($("delete-chats"), "Bekräfta: ta bort alla sparade chattar",
  () => deleteChat());

function providerName(id) {
  return providers.find(item => item.id === id)?.name || id;
}

function showSummary(model) {
  showSetup(`${summaryPrefix} · ${providerName(sessionProvider)} · ${model}`);
}

// A line in the chat only; saved chats do not hold it.
function showNote(text) {
  const element = document.createElement("div");
  element.className = "model-note";
  element.textContent = text;
  $("conversation").append(element);
  element.scrollIntoView({ block: "nearest" });
}

// The model can be changed in a chat, but not the provider.
async function changeModel() {
  const model = $("model").value;
  const previous = sessionModel;
  if (!session || !model || model === previous || chatPending) return;
  const generation = sessionGeneration;
  $("model").disabled = true;
  $("chat-status").textContent = "";
  try {
    const result = await request("/v1/session/model", { method: "POST",
      body: JSON.stringify({ sessionId: session, provider: sessionProvider, model }) });
    if (generation !== sessionGeneration) return;
    if (result.model !== model) throw new Error("Ogiltigt svar från agenten.");
    saveModel(sessionProvider, model);
    showReasoning(models.find(item => item.id === model));
    showSummary(model);
    warmUp();
    showNote(`Modell: ${models.find(item => item.id === model)?.name || model}`);
  } catch (error) {
    if (generation !== sessionGeneration) return;
    $("model").value = previous;
    $("chat-status").textContent = `Modellen kunde inte bytas: ${error.message}`;
  } finally {
    if (generation === sessionGeneration) $("model").disabled = chatPending;
  }
}

// Makes the new session the active chat.
function enterSession(sessionId, repositoryId, provider, model, status) {
  // Also releases a reply still pending in the previous chat.
  resetSession();
  repository = repositoryId;
  session = sessionId;
  sessionProvider = provider;
  saveModel(provider, model);
  showReasoning(models.find(item => item.id === model));
  warmUp();
  $("session-status").textContent = status;
  summaryPrefix = $("repository").selectedOptions[0]?.textContent ?? "";
  showSummary(model);
  $("message").disabled = false;
  $("send").disabled = false;
  $("message").focus();
}

async function openChat(chat) {
  activeProject = null;
  selectedProjectSource = "";
  showView("chat");
  if ($("provider").value !== chat.provider || !loggedIn || !$("model").value) {
    $("saved-status").textContent =
      `Klicka på Ny chatt, välj providern ${providerName(chat.provider)}, logga in om den kräver det ` +
      "och välj en modell.";
    return;
  }
  // Opening it again would lose the answer on its way.
  if (chatPending && chat.id === activeChat) {
    $("saved-status").textContent =
      "Vänta på svaret eller avbryt det innan du öppnar chatten igen.";
    return;
  }
  const selectedRepository = $("repository").value;
  const selectedModel = $("model").value;
  const generation = providerGeneration;
  const previousSessionGeneration = sessionGeneration;
  if (openingChat) return;
  openingChat = true;
  $("saved-status").textContent = "Öppnar chatten …";
  try {
    const result = await request(`/simple/chats/${encodeURIComponent(chat.id)}/open`,
      { method: "POST", body: JSON.stringify({ model: selectedModel }) });
    if (generation !== providerGeneration || previousSessionGeneration !== sessionGeneration
        || selectedRepository !== $("repository").value) {
      throw new Error("Repo eller provider ändrades; öppna chatten igen.");
    }
    if (typeof result.sessionId !== "string" || !result.sessionId ||
        result.provider !== chat.provider || result.model !== selectedModel ||
        result.repositoryId !== selectedRepository || !Array.isArray(result.turns)) {
      throw new Error("Ogiltigt sessionssvar från agenten.");
    }
    enterSession(result.sessionId, selectedRepository, result.provider, result.model,
      "Sparad chatt öppnad. JAIne ser de 16 senaste meddelandena." +
      (result.saving ? "" : " Fortsättningen sparas inte.") +
      (result.modelWritesBlocked ? " Modellskrivningar är spärrade eftersom chattens ursprungliga scope saknas. Öppna en ny chatt för ändringar." : ""));
    activeChat = result.chatId;
    for (const turn of result.turns) {
      showMessage(turn.role === "User" ? "Du" : "JAIne", turn.content);
    }
    $("saved-status").textContent = "";
  } catch (error) {
    $("saved-status").textContent = error.message;
  } finally {
    openingChat = false;
  }
}
// Starts the chat from the choices; true if it started.
async function startChat() {
  $("start").disabled = true;
  try {
    const selectedRepository = $("repository").value;
    const selectedProvider = $("provider").value;
    const selectedModel = $("model").value.trim();
    const selectedProjectId = activeProject?.id || null;
    const workflowScope = activeProject && activeRun
      ? { projectId: activeProject.id, runId: activeRun.id, phase: activeRun.phase }
      : null;
    const generation = providerGeneration;
    const previousSessionGeneration = sessionGeneration;
    const result = await request("/v1/sessions", { method: "POST", body: JSON.stringify({
      repositoryId: selectedRepository, model: selectedModel,
      authMode: "server", provider: selectedProvider
    }) });
    if (generation !== providerGeneration || previousSessionGeneration !== sessionGeneration
        || selectedRepository !== $("repository").value
        || (activeProject?.id || null) !== selectedProjectId) {
      throw new Error("Projekt, repo eller provider ändrades; starta sessionen igen.");
    }
    if (typeof result.sessionId !== "string" || !result.sessionId ||
        result.provider !== selectedProvider || result.model !== selectedModel) {
      throw new Error("Ogiltigt sessionssvar från agenten.");
    }
    if (selectedProjectId) {
      if (selectedProvider === "copilot-chat-only") {
        throw new Error("Den här Copilot-varianten kan inte bindas till IMS-projekt. Välj Copilot 2c8 eller Ollama.");
      }
      await request("/v1/session/project", {
        method: "POST",
        body: JSON.stringify({
          sessionId: result.sessionId,
          projectId: selectedProjectId,
          ...(workflowScope ? { runId: workflowScope.runId, phase: workflowScope.phase } : {})
        })
      });
    }
    // Saved before the first question can be sent.
    const chatId = $("save-chats").checked ? await saveChat(result.sessionId) : null;
    if (generation !== providerGeneration || previousSessionGeneration !== sessionGeneration
        || selectedRepository !== $("repository").value
        || (activeProject?.id || null) !== selectedProjectId
        || (workflowScope && (activeProject?.id !== workflowScope.projectId
          || activeRun?.id !== workflowScope.runId || activeRun?.phase !== workflowScope.phase))) {
      throw new Error("Projekt, körning, repo eller provider ändrades; starta sessionen igen.");
    }
    enterSession(result.sessionId, selectedRepository, result.provider, selectedModel,
      `Chatt för ${$("repository").selectedOptions[0].textContent} är klar.`);
    sessionWorkflowScope = workflowScope;
    activeChat = chatId;
    return true;
  } catch (error) {
    $("session-status").textContent = error.message;
    return false;
  } finally { updateStart(); }
}

$("start").addEventListener("click", startChat);

$("chat-form").addEventListener("submit", async event => {
  event.preventDefault();
  const message = $("message").value.trim();
  if (!message || chatPending) return;
  // The chat starts with the first message.
  if (!session && ($("start").disabled || !(await startChat()))) return;
  if (!session) return;
  const generation = sessionGeneration;
  const activeSession = session;
  const activeRepository = repository;
  const activeProvider = sessionProvider;
  const projectSource = activeProject && $("project-source").value
    ? { projectId: activeProject.id, sourceId: $("project-source").value } : undefined;
  $("message").value = "";
  showMessage("Du", message);
  $("send").disabled = true;
  chatPending = true;
  $("model").disabled = true;
  $("stop").hidden = false;
  $("stop").disabled = false;
  $("chat-status").textContent = "JAIne arbetar …";
  const approved = [];
  // Identifies this turn to the stop button.
  const turn = { stopRequested: false, automatic: sessionApproval };
  activeTurn = turn;
  const endProgress = watchProgress(activeSession, generation);
  try {
    let result = await request("/v1/chat", { method: "POST", body: JSON.stringify({
      sessionId: activeSession, message, context: { repositoryId: activeRepository },
      expectedProvider: activeProvider, interactiveApproval: true,
      ...(projectSource ? { projectSource } : {}),
      ...reasoningChoice()
    }) });
    while (result.approval) {
      const { approval } = result;
      // The question replaces whatever the model wrote before asking.
      if (generation === sessionGeneration) showDraft("");
      let answer = false;
      if (generation === sessionGeneration && !turn.stopRequested) {
        showSessionApproval(result.sessionApproval === true);
        $("chat-status").textContent = "Väntar på din bekräftelse.";
        answer = await askApproval(approval);
      }
      if (generation !== sessionGeneration) answer = false;
      else $("chat-status").textContent = "JAIne arbetar …";
      const approve = answer !== false;
      const forSession = answer === "session";
      if (approve) approved.push(approval.tool);
      if (forSession) {
        // Shown at once, so it can be revoked while the turn runs.
        turn.automatic = true;
        showSessionApproval(true);
      }
      result = await request(`/v1/approvals/${encodeURIComponent(approval.id)}`, {
        method: "POST",
        body: JSON.stringify({ sessionId: activeSession, approve,
          ...(forSession ? { forSession: true } : {}) }),
        // A denial must still arrive when the page is closing.
        keepalive: !approve
      });
    }
    if (generation !== sessionGeneration) {
      // The chat was left while its approval was still being delivered.
      if (result.sessionApproval === true) revokeApproval(activeSession).catch(() => {});
      return;
    }
    showSessionApproval(result.sessionApproval === true);
    if (result.error) throw new Error(result.error);
    showMessage("JAIne", result.reply);
    if (result.approvals?.length) showMessage("Bekräftelser", decisionSummary(result.approvals));
    $("chat-status").textContent = "";
  } catch (error) {
    if (generation !== sessionGeneration) {
      // The chat was left; whatever it may have approved ends with it.
      if (turn.automatic) revokeApproval(activeSession).catch(() => {});
      return;
    }
    const reported = error.data?.approvals?.filter(item => item.decision === "approved")
      .map(item => item.tool) || [];
    const ran = [...new Set([...approved, ...reported])];
    // Without a report from the agent, automatic approvals may have run unseen.
    // A rejected request never started.
    const unseen = turn.automatic && error.data?.sessionApproval === undefined &&
      ![400, 401, 409].includes(error.status)
      ? "Ändringar som godkänts för sessionen kan också ha utförts. Kontrollera i 2c8." : "";
    const warning = [ran.length ? changeWarning(ran) : "", unseen].filter(Boolean).join(" ");
    if (warning) showMessage("Kontrollera i 2c8", warning);
    if (error.data?.sessionApproval !== undefined) {
      showSessionApproval(error.data.sessionApproval === true);
    } else if (turn.automatic) {
      refreshSessionApproval(activeSession, generation).catch(() => {});
    }
    $("chat-status").textContent = error.message;
  } finally {
    endProgress();
    if (generation === sessionGeneration) {
      chatPending = false;
      $("model").disabled = false;
      $("stop").hidden = true;
      $("send").disabled = false;
    }
    // A saved chat has a new title or length.
    if ($("save-chats").checked) refreshChats();
  }
});

$("revoke-approval").addEventListener("click", async () => {
  if (!session) return;
  const generation = sessionGeneration;
  $("revoke-approval").disabled = true;
  try {
    await revokeApproval(session);
    if (generation !== sessionGeneration) return;
    showSessionApproval(false);
  } catch (error) {
    if (generation !== sessionGeneration) return;
    $("chat-status").textContent = error.message;
    $("revoke-approval").disabled = false;
  }
});

$("stop").addEventListener("click", async () => {
  if (!session || !chatPending) return;
  const generation = sessionGeneration;
  const turn = activeTurn;
  const isCurrent = () => generation === sessionGeneration && chatPending && activeTurn === turn;
  turn.stopRequested = true;
  $("stop").disabled = true;
  $("chat-status").textContent = "Avbryter …";
  try {
    await stopTurn(session);
  } catch (error) {
    if (!isCurrent()) return;
    turn.stopRequested = false;
    $("chat-status").textContent = error.message;
    $("stop").disabled = false;
    return;
  }
  // The stopped turn no longer waits for the question shown.
  if (isCurrent()) openDecision?.(false);
});

globalThis.window?.addEventListener("pagehide", () => {
  if (chatPending && session) stopTurn(session).catch(() => {});
  openDecision?.(false);
  if (sessionApproval && session) {
    revokeApproval(session).catch(() => {});
    showSessionApproval(false);
  }
});

function openSettings() {
  const dialog = $("settings");
  if (!dialog.open) dialog.showModal?.();
}

$("settings-open").addEventListener("click", openSettings);
$("settings-close").addEventListener("click", () => $("settings").close?.());

// Narrow window: the panel slides over the page ("open"). Wide window: it is
// taken out of the layout ("collapsed"). Same button, so it works at any width.
let sidebarShown = true;
function setSidebar(shown) {
  sidebarShown = shown;
  const narrow = (globalThis.innerWidth || 1200) <= 800;
  const sidebar = $("sidebar");
  sidebar.classList.remove("open");
  sidebar.classList.remove("collapsed");
  if (narrow && shown) sidebar.classList.add("open");
  if (!narrow && !shown) sidebar.classList.add("collapsed");
  const app = document.querySelector?.(".app");
  app?.classList.remove("sidebar-collapsed");
  if (!narrow && !shown) app?.classList.add("sidebar-collapsed");
  $("sidebar-toggle").setAttribute("aria-expanded", String(shown));
}
setSidebar((globalThis.innerWidth || 1200) > 800);
$("sidebar-toggle").addEventListener("click", () => {
  const narrow = (globalThis.innerWidth || 1200) <= 800;
  // On a narrow screen the panel starts hidden, on a wide one it starts shown.
  const visible = narrow ? $("sidebar").className.split(/\s+/).includes("open") : sidebarShown;
  setSidebar(!visible);
});

$("new-chat").addEventListener("click", () => {
  activeProject = null;
  selectedProjectSource = "";
  resetSession();
  showView("chat");
  updateStart();
  $("sidebar").classList?.remove("open");
});

// Enter sends; Shift+Enter makes a new line.
$("message").addEventListener("keydown", event => {
  if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
    event.preventDefault();
    if (!$("send").disabled) $("chat-form").requestSubmit?.();
  }
});

async function copyText(text, what) {
  try {
    await navigator.clipboard.writeText(text);
    $("copy-status").textContent = `${what} kopierad.`;
  } catch {
    $("copy-status").textContent = "Kunde inte kopiera. Använd länken som JAIne skrev ut vid start.";
  }
}

$("copy-address").addEventListener("click", () => copyText(location.origin, "Adressen"));
$("copy-token").addEventListener("click", () => copyText(token, "Token"));

// Shows the address that is saved, so it need not be found again.
async function loadSettings() {
  try {
    const { twoC8 } = await request("/v1/settings");
    if (twoC8?.baseUrl && !$("base-url").value) $("base-url").value = twoC8.baseUrl;
  } catch {
    // The settings only help; connecting works without them.
  }
}

// Feedback has two places. Work in progress ("…") is shown inline where the status line sits, with a
// spinner, and goes away when the work ends. A notice (toast) is only for something that has just
// finished: green when it worked, red when it failed. Opening a page or loading a list is not an
// event, so it gives no notice. Persistent check results and anything inside a dialog stay where they are.
function setupFeedback() {
  if (typeof MutationObserver !== "function") return;
  const bar = $("app-feedback");
  const label = $("app-feedback-context");
  const text = $("app-feedback-text");
  let source = null;
  let timer = null;
  let paused = false;
  let lastAction = 0;
  for (const type of ["click", "submit", "change"]) {
    document.addEventListener(type, () => (lastAction = Date.now()), true);
  }
  // Status lines that only describe what is on the screen never give a notice.
  const quiet = new Set(["project-list-status", "saved-status", "project-status", "session-status"]);
  // Status lines for background jobs: they finish long after the click that started them.
  const jobs = new Set(["pilot-status", "g1-auto-status", "expansion-auto-status", "l0-auto-status", "consolidation-auto-status", "q4q5-auto-status", "delivery-auto-status"]);
  const isError = (message) => /kunde inte|misslyck|uppdaterades inte|nekade|nekad|avstängd|fel:|fel\b/i.test(message);
  // Says where the message comes from: the nearest heading above the status line.
  const contextOf = (element) => {
    for (let node = element.parentElement; node; node = node.parentElement) {
      const heading = node.querySelector(":scope > h1, :scope > h2, :scope > h3, :scope > legend, :scope > summary");
      if (heading && heading.textContent.trim()) {
        return heading.textContent.trim().replace(/^\d+\s*\/\s*\d+\s*·\s*/, "").replace(/^\d+\.\s*/, "").slice(0, 60);
      }
    }
    return "";
  };
  const hide = () => {
    bar.hidden = true;
    source = null;
    clearTimeout(timer);
  };
  const schedule = (milliseconds) => {
    clearTimeout(timer);
    timer = setTimeout(() => (paused ? schedule(2000) : hide()), milliseconds);
  };
  const show = (element) => {
    const message = element.textContent.trim();
    const working = element.dataset.busy === message || /…$/.test(message)
      || /^(Analyserar|Bygger|Läser|Sparar|Kör|Skapar|Hämtar|Kontrollerar|Startar|Stoppar|Översätter|Länkar|Ansluter|Väntar|Importerar|Rensar|Skickar)\b/.test(message);
    element.classList.toggle("inline-working", working && !isError(message));
    if (!message || working) {
      if (source === element) hide();
      return;
    }
    if (quiet.has(element.id)) return;
    const error = isError(message);
    const fresh = Date.now() - lastAction < 120000 || jobs.has(element.id);
    if (!error && !fresh) return;
    source = element;
    const where = element.getAttribute("data-context") || contextOf(element);
    label.textContent = where;
    label.hidden = !where;
    text.textContent = message;
    bar.classList.toggle("error", error);
    bar.classList.remove("working");
    bar.hidden = false;
    // Notices close by themselves; hovering or focusing the bar keeps it open.
    schedule(error ? 10000 : 6000);
  };
  document.querySelectorAll('[role="status"]').forEach((element) => {
    // Status that belongs to a control (provider and login state) stays beside it.
    const stays = element.id === "models-status" || element.id === "login-status";
    if (element === text || stays || element.classList.contains("check-status") || element.closest("dialog")) return;
    element.removeAttribute("role");
    element.setAttribute("data-feedback", "");
  });
  new MutationObserver((records) => {
    for (const record of records) {
      const element = record.target.nodeType === 3 ? record.target.parentElement : record.target;
      const owner = element && element.closest("[data-feedback]");
      if (owner) show(owner);
    }
  }).observe(document.body, { childList: true, characterData: true, subtree: true });
  for (const [start, end] of [["mouseenter", "mouseleave"], ["focusin", "focusout"]]) {
    bar.addEventListener(start, () => (paused = true));
    bar.addEventListener(end, () => (paused = false));
  }
  $("app-feedback-close").addEventListener("click", hide);
}
setupFeedback();

async function loadDebugLog() {
  const state = $("debug-log-state");
  try {
    const log = await request("/v1/debug-log?bytes=200000");
    state.textContent = log.enabled
      ? `Debugloggning är på. Filen: ${log.path || "okänd"}.`
      : "Debugloggning är av. Slå på den i tray-appens inställningar och försök igen.";
    $("debug-log-text").hidden = false;
    $("debug-log-clear").hidden = !log.enabled;
    $("debug-log-text").textContent = log.text || "(Loggen är tom.)";
    $("debug-log-text").scrollTop = $("debug-log-text").scrollHeight;
  } catch (error) {
    state.textContent = `Debugloggen kunde inte läsas: ${error.message}`;
  }
}
$("debug-log-open").addEventListener("click", loadDebugLog);
$("debug-log-clear").addEventListener("click", async () => {
  try {
    await request("/v1/debug-log", { method: "DELETE" });
    await loadDebugLog();
  } catch (error) {
    $("debug-log-state").textContent = `Loggen kunde inte rensas: ${error.message}`;
  }
});

showView("library");
if (!token) {
  $("login").disabled = true;
  $("connect").disabled = true;
  $("login-status").textContent = "Öppna länken som JAIne skrev ut vid start.";
  $("project-list-status").textContent = "Öppna länken som JAIne skrev ut vid start för att läsa projekt.";
  $("project-new").disabled = true;
  $("library-new").disabled = true;
  $("empty-new").disabled = true;
} else {
  loadProviders();
  resumeConnection();
  refreshChats();
  loadSettings();
  refreshProjects();
}
