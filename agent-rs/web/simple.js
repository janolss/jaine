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
    owner: "Du väljer och bekräftar underlaget", writes: "Ingen 2c8-skrivning",
    purpose: "En körning börjar alltid från en låst plan- och källbaslinje. Äldre underlag ändras aldrig.",
    instructions: ["Välj den ifyllda IMS-planen.", "Lägg till underlag som ska ingå i samma baslinje.",
      "JAIne sparar dokumenten oföränderliga och skapar en ny körning från G0."] },
  { id: "g0", phase: "g0", label: "G0", title: "Förbered uppdraget",
    owner: "Du – konsult", writes: "Ingen modellskrivning",
    purpose: "Säkerställ att planen är komplett, avgränsningen är tydlig och verksamheten har bekräftat förutsättningarna.",
    instructions: ["Läs planen och underlagen i baslinjen.", "Bekräfta mål, omfattning, språk och kända förutsättningar.",
      "Spara STATE.md och godkänn G0 först när du själv har stämt av innehållet."] },
  { id: "g1", phase: "g1", label: "G1", title: "Utforma innan något byggs",
    owner: "Du – verksamhetsspecialist", writes: "Ingen modellskrivning",
    purpose: "Skapa och granska processdesign, katalog, källkarta, dokumentrötter och öppna frågor innan handoff.",
    instructions: ["Be arbetschatten analysera vald plan eller ett underlag i taget.", "Samla förslag till processkort, katalog och källkarta i designunderlaget.",
      "Granska helheten och godkänn G1 uttryckligen. Avslag betyder korrigering, inte godkännande."] },
  { id: "handoff", phase: "handoff", label: "Handoff", title: "Stäm av handoff-kontraktet",
    owner: "Du och JAIne", writes: "Ingen modellskrivning",
    purpose: "Enas om kanoniska verksamhetsobjekt och vem som producerar eller använder dem innan målrepositoryt byggs.",
    instructions: ["Gå igenom gemensamma begrepp och olösta relationer.", "Bekräfta kontraktet innan målrepository och scope låses."] },
  { id: "g2", phase: "g2", label: "G2", title: "Förbered målrepositoryt",
    owner: "Du – konsult", writes: "Endast uttryckligen godkända G2-smoke-skrivningar",
    purpose: "Verifiera repository, språk, dokumentrot, tomt modellinventarium och låst skrivscope.",
    instructions: ["Förbered repository och eventuella saknade typer i Modeling Tool.", "Utför smoke-testet och verifiera resultatet i 2c8.",
      "Ta bort testfixturen manuellt och godkänn G2 först när scope är bekräftat."] },
  { id: "pilot", phase: "pilot", label: "Pilot", title: "Validera en pilot",
    owner: "JAIne bygger; du granskar; verksamhetsspecialisten beslutar",
    writes: "Varje modelländring kräver separat godkännande",
    purpose: "Prova designen på en avgränsad process innan den utökas till resten av IMS.",
    instructions: ["Bygg pilotens detaljmodeller och översikt.", "Kontrollera länkar, översättningar, breakdowns och handoffs.",
      "Skicka till verksamhetsgranskning. Avslag pausar arbetet tills du uttryckligen återupptar korrigering."] },
  { id: "expansion", phase: "expansion", label: "Expansion", title: "Bygg överenskomna områden",
    owner: "JAIne bygger; du följer upp", writes: "Varje modelländring kräver separat godkännande",
    purpose: "Utöka den godkända piloten område för område och behåll spårbar täckning.",
    instructions: ["Bearbeta varje planerat område.", "Registrera genomförd eller uttryckligen utanför omfattning.",
      "Gå vidare till L0 först när alla områden är avstämda."] },
  { id: "l0", phase: "l0", label: "L0", title: "Skapa helhet och navigering",
    owner: "JAIne bygger; du verifierar", writes: "Varje modelländring kräver separat godkännande",
    purpose: "Knyt ihop detaljmodellerna till en navigerbar ledningssystemöversikt med samma kanoniska objekt.",
    instructions: ["Bygg eller komplettera L0.", "Verifiera breakdowns och navigationsträd.",
      "Registrera observerade resultat och konsultens beslut."] },
  { id: "q4_q5", phase: "q4_q5", label: "Q4/Q5", title: "Kontrollera helheten mot källorna",
    owner: "JAIne kontrollerar; du bedömer avvikelser", writes: "Kontroller utan reparationsskrivningar",
    purpose: "Verifiera täckning, navigation, handoffs, dokumentlänkar och att källkartan omfattar baslinjen.",
    instructions: ["Kör Q4-kontrollerna utan att reparera modellen.", "Färdigställ Q5 SOURCE-MAP mot den låsta baslinjen.",
      "Granska avvikelser; lösningar kräver ett separat godkänt arbetssteg."] },
  { id: "acceptance", phase: "acceptance", label: "Leverans", title: "Lämna över ett avstämt IMS",
    owner: "Du – konsult och verksamhetsspecialist", writes: "Modellskrivningar spärras efter leverans",
    purpose: "Samla bevis, kvarvarande mänskliga uppgifter och verksamhetens slutliga beslut.",
    instructions: ["Verifiera att leveransunderlaget är komplett.", "Låt verksamhetsspecialisten acceptera eller begära korrigering.",
      "Den gamla körningen bevaras; korrigeringar fortsätter i en ny, spårbar körning."] },
];

const workflowPhaseOrder = workflowStages.filter(stage => stage.phase).map(stage => stage.phase);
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
let g2ChatRepositoryLocked = false;
let workspaceReady = false;
let workspaceError = "";
let evidenceLoadGeneration = 0;
const uploadAttempts = new Map();
let pendingProjectCreate = null;
let pendingFork = null;
let rerunSourceRun = null;

function showView(view) {
  activeView = view;
  if (view !== "chat" && g2ChatRepositoryLocked) {
    g2ChatRepositoryLocked = false;
    $("repository").disabled = availableRepositories.length === 0;
  }
  if (view === "chat" && g2ChatRepositoryLocked) $("repository").disabled = true;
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
}

function randomId() {
  if (!globalThis.crypto?.randomUUID) throw new Error("Webbläsaren kan inte skapa säkra projekt-ID:n.");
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
      baseline.textContent = `Baslinje ${summary.run.baselineSha256.slice(0, 12)}… · målrepo ${target} · startad ${formatTime(summary.run.createdAtMs)}`;
      meta.append(chip, baseline);
      nextAction.textContent = `Nästa: ${projectNextAction(summary.run)}`;
    }
    const open = projectButton(project, "quiet");
    open.textContent = "Öppna projekt";
    card.append(heading, description, nextAction, meta, open);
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
      throw new Error("Projektets källregister är oläsligt. Underlagen är kvar; bevara körningens baslinje och kontakta support.");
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
    item.textContent = "Inga kompletterande underlag i baslinjen.";
    $("run-sources").append(item);
  }
  $("run-target").textContent = run.targetRepositoryId
    ? `Målrepository: ${run.targetRepositoryId}` : "Målrepository väljs och bekräftas i G2.";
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
  for (const entry of sourceEntries) {
    $("project-source").add(new Option(`${entry.kind === "plan" ? "Plan" : "Underlag"} · ${entry.name}`, entry.sourceId));
  }
  $("project-source").value = sourceEntries.some(entry => entry.sourceId === selectedProjectSource)
    ? selectedProjectSource : (sourceEntries.find(entry => entry.kind === "plan")?.sourceId || "");
  selectedProjectSource = $("project-source").value;
  $("project-source").disabled = sourceEntries.length === 0;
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
  $("completed-step").hidden = true;
  $("later-step").hidden = true;
  const current = currentStageIndex();
  const selectedCurrent = index === current && !readOnly;
  $("step-chat").hidden = !activeRun || index === 0
    || (stage.id === "g2" && (readOnly || activeRun.phase !== "g2"))
    || (stage.id === "pilot" && (readOnly || activeRun.phase !== "pilot"
      || activeRun.status !== "in_progress"));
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
      ? `Baslinjen skapades ${formatTime(activeRun.createdAtMs)}. Den här körningen är skrivskyddad.`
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
  } else {
    $("later-step").hidden = false;
  }
  $("g0-submit").disabled = readOnly;
  $("g1-submit").disabled = readOnly;
  $("handoff-submit").disabled = readOnly;
  $("g2-save").disabled = readOnly;
  $("g2-approve").disabled = readOnly || !g2FormIsComplete();
}

async function showEvidenceForStage(index, run) {
  const generation = ++evidenceLoadGeneration;
  $("completed-evidence").textContent = "Hämtar avstämt underlag …";
  if (index === 3) {
    try {
      const artifact = await readArtifact(run.projectId, `HANDOFF-${run.id}.json`);
      if (generation === evidenceLoadGeneration) {
        $("completed-evidence").textContent = artifact?.text || "Inget handoff-underlag hittades.";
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

function parseLanguageIds(value) {
  const ids = value.split(/[\s,;]+/).filter(Boolean);
  if (!ids.length || ids.length > 16 || ids.some(id => !workflowUuidPattern.test(id))
      || new Set(ids).size !== ids.length) {
    throw new Error("Ange 1–16 unika, kanoniska språk-UUID:n, ett per rad.");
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
    throw new Error("Smoke-symbolens ID måste vara ett kanoniskt UUID.");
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

function restoreHandoffArtifact(text, run) {
  const artifact = JSON.parse(text);
  if (artifact.version !== 1 || artifact.projectId !== run.projectId || artifact.runId !== run.id
      || !workflowUuidPattern.test(artifact.targetRepositoryId || "")
      || !artifact.setup || !Array.isArray(artifact.setup.languageIds)
      || artifact.setup.writeScopeRepositoryId !== artifact.targetRepositoryId) {
    throw new Error("Handoff-underlaget hör inte till den här körningen.");
  }
  handoffRepositoryId = artifact.targetRepositoryId;
  $("handoff-contract").value = artifact.handoffContract || "";
  $("handoff-target-repository").value = handoffRepositoryId;
  $("handoff-language-ids").value = artifact.setup.languageIds.join("\n");
  $("handoff-root-key").value = artifact.setup.documentRootKey;
  $("handoff-root-value").value = artifact.setup.documentRootValue;
  $("handoff-contract-reviewed").checked = true;
  $("handoff-repository-confirmed").checked = artifact.setup.repositoryConfirmed;
  $("handoff-empty-confirmed").checked = artifact.setup.emptyRepositoryConfirmed;
}

function restoreG2SetupToForm(setup) {
  const current = setup || {};
  $("g2-target-summary").textContent = activeRun?.targetRepositoryId
    ? `Målrepository-ID: ${activeRun.targetRepositoryId}. Alla G2-skrivningar måste stanna inom detta scope.`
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
}

async function ensureG2Repositories() {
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
    if (!availableRepositories.length) throw new Error("Inga giltiga repositoryn hittades i 2c8.");
    select.replaceChildren(new Option("Välj målrepository", ""));
    for (const repo of availableRepositories) select.add(new Option(repo.name, repo.id));
    const chosen = availableRepositories.some(repo => repo.id === selected) ? selected : "";
    select.value = chosen;
    handoffRepositoryId = chosen;
    status.textContent = `${availableRepositories.length} repositoryn hämtade. Välj det avstämda målrepositoryt.`;
    select.disabled = false;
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
  const detailModelIds = $("pilot-detail-ids").value.split(/[\s,;]+/).filter(Boolean);
  if (detailModelIds.length > 32
      || detailModelIds.some(id => !workflowUuidPattern.test(id))
      || new Set(detailModelIds).size !== detailModelIds.length) {
    throw new Error("Ange högst 32 unika, kanoniska UUID:n för detaljmodellerna.");
  }
  const overviewValue = $("pilot-overview-id").value.trim();
  if (overviewValue && (!workflowUuidPattern.test(overviewValue)
      || detailModelIds.includes(overviewValue))) {
    throw new Error("Översiktsmodellens UUID måste vara kanoniskt och skilt från detaljmodellerna.");
  }
  const reviewNotes = $("pilot-review-notes").value.trim();
  if (new TextEncoder().encode(reviewNotes).length > 16_384) {
    throw new Error("Beslutsnoteringarna överskrider gränsen på 16 KiB.");
  }
  return {
    pilotArea,
    detailModelIds,
    overviewModelId: overviewValue || null,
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
    ? `Målrepository-ID: ${activeRun.targetRepositoryId}. Alla pilotändringar ska stanna inom detta scope.`
    : "Målrepository saknas. Läs om projektet innan du fortsätter.";
  $("pilot-area").value = current.pilotArea || "";
  $("pilot-detail-ids").value = (current.detailModelIds || []).join("\n");
  $("pilot-overview-id").value = current.overviewModelId || "";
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
  $("pilot-review-evidence").textContent = evidence ? JSON.stringify(evidence, null, 2) : "";
  $("pilot-correction-notes").textContent = current.reviewNotes || "Verksamheten har begärt korrigering.";
  $("pilot-corrections-confirmed").checked = false;
  updatePilotButtons();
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
    || !pilotEvidenceComplete(evidence);
  $("pilot-reject").disabled = activeRun?.status !== "waiting_for_user"
    || !evidence.clientReviewed || !evidence.reviewNotes.trim();
  $("pilot-resume").disabled = activeRun?.status !== "needs_correction"
    || !pilotEvidenceReadyForReview(evidence) || !$("pilot-corrections-confirmed").checked;
}

async function restoreCurrentEvidence() {
  if (!activeRun) return;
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
      const artifact = await readArtifact(activeProject.id, "G1-DESIGN.md");
      if (artifact) $("g1-design").value = artifact.text;
    } else if (activeRun.phase === "handoff") {
      handoffRepositoryId = "";
      $("handoff-contract").value = "";
      $("handoff-target-repository").value = "";
      $("handoff-language-ids").value = "";
      $("handoff-root-key").value = "";
      $("handoff-root-value").value = "";
      $("handoff-contract-reviewed").checked = false;
      $("handoff-repository-confirmed").checked = false;
      $("handoff-empty-confirmed").checked = false;
      const artifact = await readArtifact(activeProject.id, `HANDOFF-${activeRun.id}.json`);
      if (artifact) restoreHandoffArtifact(artifact.text, activeRun);
    }
  } catch (error) {
    $("project-status").textContent = `Kunde inte läsa sparat grindunderlag: ${error.message}`;
  }
}

async function openProject(project) {
  const projectChanged = activeProject?.id !== project.id;
  if (projectChanged && session) resetSession();
  if (projectChanged) {
    g2RepositoryLoadGeneration += 1;
    $("g0-state").value = "";
    $("g0-target-repository").value = "";
    $("g0-target-repository-reviewed").checked = false;
    $("g1-design").value = "";
    $("handoff-contract").value = "";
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

$("plan-import-form").addEventListener("submit", async event => {
  event.preventDefault();
  if (!activeProject) return;
  const planFile = $("plan-file").files?.[0];
  if (!planFile) {
    $("plan-import-status").textContent = "Välj en ifylld plan innan du startar G0.";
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
        `Fyll i eller ta bort återstående mallplatshållare innan baslinjen låses: ${placeholders.map(name => `{{${name}}}`).join(", ")}.`;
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
      `Baslinjen kunde inte slutföras: ${error.message}. Underlag som redan sparats behålls; försök igen med samma filer.`;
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
    $("additional-status").textContent = "Underlag sparat. Det ingår först i en ny körningsbaslinje.";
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
      id: randomId(), gate, actor, outcome: "accepted", decidedAtMs: Date.now()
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

$("handoff-target-repository").addEventListener("change", () => {
  handoffRepositoryId = $("handoff-target-repository").value;
});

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
  try {
    activeRun = await request(
      `/v1/projects/${encodeURIComponent(projectId)}/ims/runs/${encodeURIComponent(runId)}`,
      { method: "PATCH", body: JSON.stringify(update) }
    );
    projectRuns = await loadRuns(projectId);
    projectRunSummaries.set(projectId, { run: projectRuns[0] || null });
    renderProjectLibrary();
    focusedStage = null;
    $("project-status").textContent = savedMessage;
    renderProjectWorkspace();
    $("project-status").textContent = "";
    return true;
  } catch (error) {
    const failure = error.message;
    try {
      activeRun = await request(
        `/v1/projects/${encodeURIComponent(projectId)}/ims/runs/${encodeURIComponent(runId)}`
      );
      let historyError = "";
      try {
        projectRuns = await loadRuns(projectId);
        projectRunSummaries.set(projectId, { run: projectRuns[0] || null });
        renderProjectLibrary();
      } catch (refreshError) {
        historyError = refreshError.message;
      }
      renderProjectWorkspace();
      $("project-status").textContent = applied(activeRun)
        ? `Servern sparade ändringen, men svaret avbröts. Aktuellt läge har lästs om.${historyError ? ` Historiken kunde inte uppdateras: ${historyError}.` : ""}`
        : `Körningen uppdaterades inte: ${failure}. Läs om läget och försök igen.${historyError ? ` Historiken kunde inte uppdateras: ${historyError}.` : ""}`;
    } catch (refreshError) {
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
    const handoffContract = $("handoff-contract").value.trim();
    if (handoffContract.length < 20) {
      throw new Error("Skriv ett granskningsbart handoff-kontrakt med kanoniska objekt och relationer.");
    }
    if (!$("handoff-contract-reviewed").checked) {
      throw new Error("Bekräfta först att handoff-kontraktet är avstämt med verksamheten.");
    }
    const targetRepositoryId = $("handoff-target-repository").value;
    const selectedRepository = availableRepositories.find(repo => repo.id === targetRepositoryId);
    if (!selectedRepository) throw new Error("Välj ett målrepository från den hämtade 2c8-listan.");
    if (!$("handoff-repository-confirmed").checked || !$("handoff-empty-confirmed").checked) {
      throw new Error("Bekräfta både målrepositoryt och att dess modellinventarium är tomt.");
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
    const artifact = {
      version: 1,
      projectId: activeProject.id,
      runId: activeRun.id,
      targetRepositoryId,
      handoffContract,
      setup
    };
    $("project-status").textContent = "Sparar handoff-underlag och låser målrepositoryt för G2 …";
    await saveArtifact(activeProject.id, `HANDOFF-${activeRun.id}.json`, JSON.stringify(artifact, null, 2));
    const updated = workflowRunUpdate("g2", targetRepositoryId, setup,
      [...activeRun.gateEvidence], [...activeRun.decisions]);
    await patchWorkflowRun(updated,
      run => run.phase === "g2" && run.targetRepositoryId === targetRepositoryId
        && JSON.stringify(run.g2Setup) === JSON.stringify(setup),
      "Handoff sparat. G2 är redo för den avgränsade smoke-kontrollen.");
  } catch (error) {
    $("project-status").textContent = `Handoff kunde inte sparas: ${error.message}`;
  } finally {
    button.disabled = false;
  }
});

$("g2-form").addEventListener("submit", async event => {
  event.preventDefault();
  if (!activeProject || !activeRun || activeRun.phase !== "g2") return;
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
    $("g2-status").textContent = applied ? "G2-framsteg sparade." : "";
  } catch (error) {
    $("g2-status").textContent = `G2-framsteg kunde inte sparas: ${error.message}`;
  } finally {
    button.disabled = false;
  }
});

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
  const targetRepositoryId = activeRun.targetRepositoryId;
  if (!targetRepositoryId || !workflowUuidPattern.test(targetRepositoryId)) {
    throw new Error("Körningen saknar ett giltigt målrepository. Läs om projektet.");
  }
  const artifact = {
    version: 1,
    projectId: activeProject.id,
    runId: activeRun.id,
    targetRepositoryId,
    evidence
  };
  const saved = await saveArtifact(activeProject.id, "PILOT-DELIVERY.json",
    JSON.stringify(artifact, null, 2));
  const gateEvidence = [...activeRun.gateEvidence, {
    gate: "g3",
    artifactName: "PILOT-DELIVERY.json",
    artifactRevision: saved.revision
  }];
  const decisions = decision
    ? [...activeRun.decisions, decision]
    : [...activeRun.decisions];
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

for (const event of ["input", "change"]) {
  $("pilot-workflow").addEventListener(event, () => {
    $("pilot-status").textContent = "";
    updatePilotButtons(true);
  });
}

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
    ? `- Avstämt namn: ${targetRepository}\n- Repository-ID och åtkomst verifieras i G2.`
    : "- Status: Inte fastställt; målrepository väljs och verifieras i G2.";
  await approveGate(
    "g0", "consultant", "STATE.md",
    `${text}${g0TargetRepositoryHeading}${repositoryEvidence}`, "g1"
  );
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
  await approveGate("g1", "business_specialist", "G1-DESIGN.md", text, "handoff");
});

$("step-back").addEventListener("click", () => {
  focusedStage = null;
  renderProjectWorkspace();
});

function stepPrompt(stage) {
  const instructions = stage.instructions.map((instruction, index) => `${index + 1}. ${instruction}`).join("\n");
  const g1Output = stage.id === "g1"
    ? "\n\nFör G1: lämna ett kopierbart designutkast med rubriker för processkort, CATALOG.md, SOURCE-MAP.md, föreslagna dokumentrötter och öppna frågor. Märk varje punkt som KÄLLSTÖD, FÖRSLAG eller BEHÖVER BEKRÄFTAS. Gissa inte saknade fakta; formulera frågor."
    : "";
  const g2Context = stage.id === "g2"
    ? `\n\nG2-scope för den här körningen:\n- Målrepository-ID: ${activeRun.targetRepositoryId}\n- Språk-ID:n: ${(activeRun.g2Setup?.languageIds || []).join(", ")}\n- Dokumentrot: ${activeRun.g2Setup?.documentRootKey || ""} → ${activeRun.g2Setup?.documentRootValue || ""}\n- Smoke-symbol-ID (om användaren har skapat den): ${activeRun.g2Setup?.smokeSymbolId || "inte angivet"}\n- Tillåt endast lock_write_repository, create_document_root och link_document enligt G2-verktygspolicyn.\n- Skriv aldrig till ett annat repository. Skapa eller ta bort inte smoke-fixturen; användaren gör det manuellt.\n- Läs tillbaka varje ändring och be användaren bekräfta observerade resultat. Checklistor är mänskliga intyg, inte automatiska 2c8-kontroller.`
    : "";
  const pilotContext = stage.id === "pilot"
    ? `\n\nPilotens målrepository-ID: ${activeRun.targetRepositoryId}\n` +
      `Pilotområde i sparat underlag: ${activeRun.pilotEvidence?.pilotArea || "inte sparat"}\n` +
      `Detaljmodell-ID:n: ${(activeRun.pilotEvidence?.detailModelIds || []).join(", ") || "inte sparade"}\n` +
      `Översiktsmodell-ID: ${activeRun.pilotEvidence?.overviewModelId || "inte angivet"}\n` +
      `Håll alla ändringar inom målrepositoryt. Föreslå eller utför inga ändringar utan separat verktygsgodkännande. ` +
      `Påstå aldrig att en kontroll är godkänd utan att användaren verifierat resultatet i 2c8. ` +
      `Pilotens kontrollrutor är mänskliga intyg, inte automatiska mätningar. Vid verktygsfel: stoppa och rapportera felet. ` +
      `Gör bara säkra readbacks för att förstå felet; repetera inga mutationer förrän resultatet är avstämt.`
    : "";
  return `Vi arbetar i IMS-projektet "${activeProject.definition.name}", steg ${stage.label}: ${stage.title}.\n\n` +
    `${stage.purpose}\n\nGör så här:\n${instructions}${g1Output}\n\n` +
    `Följ IMS-from-plan-arbetsgången. Hjälp mig med just det här steget, skilj tydligt på sådant du vet från källorna och sådant jag behöver bekräfta. ` +
    `Föreslå inga modellskrivningar när steget säger att de är spärrade. Avsluta med ett konkret utkast eller nästa fråga.` +
    `${g2Context}${pilotContext}`;
}

$("step-chat").addEventListener("click", async () => {
  if (!activeProject) return;
  const stage = workflowStages[focusedStage ?? currentStageIndex()];
  if (!stage || stage.id === "baseline") return;
  if (stage.id === "g2") {
    if (activeRun?.phase !== "g2" || activeRun.id !== projectRuns[0]?.id
        || activeRun.status !== "in_progress") {
      $("project-status").textContent = "G2-chatten är endast tillgänglig för den aktiva G2-körningen.";
      return;
    }
    const targetRepositoryId = activeRun?.targetRepositoryId;
    if (!targetRepositoryId) {
      $("project-status").textContent = "G2 saknar målrepository. Läs om projektet innan du öppnar arbetschatten.";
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
      $("project-status").textContent = `G2-chatten kunde inte låsas till målrepositoryt: ${error.message}`;
      return;
    }
  }
  if (stage.id === "pilot" && (activeRun?.phase !== "pilot"
      || activeRun.id !== projectRuns[0]?.id || activeRun.status !== "in_progress")) {
    $("project-status").textContent = "Pilotchatten är endast tillgänglig för den aktiva, pågående pilotkörningen.";
    return;
  }
  selectedProjectSource = sourceEntries.find(entry => entry.kind === "plan")?.sourceId || "";
  renderProjectSources();
  $("message").value = stepPrompt(stage);
  g2ChatRepositoryLocked = stage.id === "g2";
  showView("chat");
  $("message").focus();
});

$("chat-back").addEventListener("click", () => showView("workspace"));
$("workspace-back").addEventListener("click", () => {
  if (activeView === "chat" && activeProject) {
    showView("workspace");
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
    ["q4_q5", [["g0", "consultant"], ["g1", "business_specialist"], ["g2", "consultant"], ["g3", "business_specialist"], ["expansion", "consultant"], ["l0", "consultant"]]],
    ["acceptance", [["g0", "consultant"], ["g1", "business_specialist"], ["g2", "consultant"], ["g3", "business_specialist"], ["expansion", "consultant"], ["l0", "consultant"], ["q4", "consultant"], ["q5", "consultant"]]]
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
  select.value = reasoningLevels.includes(chosen) ? chosen : "";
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
      (result.saving ? "" : " Fortsättningen sparas inte."));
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
    const generation = providerGeneration;
    const previousSessionGeneration = sessionGeneration;
    const result = await request("/v1/sessions", { method: "POST", body: JSON.stringify({
      repositoryId: selectedRepository, model: selectedModel,
      authMode: "server", provider: selectedProvider
    }) });
    if (generation !== providerGeneration || previousSessionGeneration !== sessionGeneration
        || selectedRepository !== $("repository").value) {
      throw new Error("Repo eller provider ändrades; starta sessionen igen.");
    }
    if (typeof result.sessionId !== "string" || !result.sessionId ||
        result.provider !== selectedProvider || result.model !== selectedModel) {
      throw new Error("Ogiltigt sessionssvar från agenten.");
    }
    if (activeProject) {
      if (selectedProvider === "copilot-chat-only") {
        throw new Error("Den här Copilot-varianten kan inte bindas till IMS-projekt. Välj Copilot 2c8 eller Ollama.");
      }
      await request("/v1/session/project", {
        method: "POST",
        body: JSON.stringify({ sessionId: result.sessionId, projectId: activeProject.id })
      });
    }
    // Saved before the first question can be sent.
    const chatId = $("save-chats").checked ? await saveChat(result.sessionId) : null;
    if (generation !== providerGeneration || previousSessionGeneration !== sessionGeneration
        || selectedRepository !== $("repository").value) {
      throw new Error("Repo eller provider ändrades; starta sessionen igen.");
    }
    enterSession(result.sessionId, selectedRepository, result.provider, selectedModel,
      `Chatt för ${$("repository").selectedOptions[0].textContent} är klar.`);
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

$("sidebar-toggle").addEventListener("click", () => $("sidebar").classList.toggle("open"));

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
