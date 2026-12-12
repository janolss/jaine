"use strict";

const $ = id => document.getElementById(id);

// The decision text is shown with a small fixed part of markdown, as in the chat answers (simple.js):
// "- " and "1. " lists, **bold**, `code` and "#" headings (as bold lines). Nothing the model writes
// becomes markup of its own.
const LIST_ITEM = /^\s*(?:[-*•]|\d+[.)])\s+(.*)$/;
const HEADING = /^\s{0,3}#{1,6}\s+(.*?)\s*#*\s*$/;
const INLINE = /\*\*([^*\n]+)\*\*|`([^`\n]+)`/g;

function addInline(parent, text) {
  let last = 0;
  for (const match of text.matchAll(INLINE)) {
    if (match.index > last) parent.append(document.createTextNode(text.slice(last, match.index)));
    const piece = document.createElement(match[1] !== undefined ? "strong" : "code");
    piece.textContent = match[1] ?? match[2];
    parent.append(piece);
    last = match.index + match[0].length;
  }
  if (last < text.length) parent.append(document.createTextNode(text.slice(last)));
}

function renderText(body, text) {
  const lines = String(text).split("\n");
  if (!lines.some(line => LIST_ITEM.test(line) || HEADING.test(line) || new RegExp(INLINE.source).test(line))) {
    body.textContent = text;
    return;
  }
  body.className = "rich";
  const blocks = [];
  let paragraph = null;
  let list = null;
  for (const line of lines) {
    const item = LIST_ITEM.exec(line);
    const heading = HEADING.exec(line);
    if (item) {
      const ordered = /^\s*\d/.test(line);
      if (!list || list.ordered !== ordered) {
        list = { ordered, element: document.createElement(ordered ? "ol" : "ul") };
        blocks.push(list.element);
      }
      const entry = document.createElement("li");
      addInline(entry, item[1]);
      list.element.append(entry);
      paragraph = null;
    } else if (line.trim() === "") {
      paragraph = null;
      list = null;
    } else if (heading) {
      const element = document.createElement("p");
      const strong = document.createElement("strong");
      addInline(strong, heading[1]);
      element.append(strong);
      blocks.push(element);
      paragraph = null;
      list = null;
    } else {
      list = null;
      if (!paragraph) {
        paragraph = document.createElement("p");
        blocks.push(paragraph);
      } else {
        paragraph.append(document.createElement("br"));
      }
      addInline(paragraph, line);
    }
  }
  body.append(...blocks);
}

const params = new URLSearchParams(location.search);
const projectId = params.get("projectId");
let runId = params.get("runId");
const token = decodeURIComponent(location.hash.slice(1));
let run = null;
let cursor = 0;
let initialEventsLoaded = false;
let startedAt = Date.now();
let startInitialized = false;
let lastTool = null;
let legacyModelWait = null;
let modelLoad = 0;
let pendingCreate = null;
let loadedManifestId = null;
let manifestSources = [];
let selectionToken = null;
let pendingMessage = null;
let sendingMessage = false;
let targetDecisionId = null;
let targetRepository = null;
let targetRepositoryError = "";
let stateEvents = [];

$("back").href = `/simple/${params.get("ims") === "run" ? "?ims=run" : ""}#${encodeURIComponent(token)}`;

// The open project's name and its first instruction give context in the left panel.
async function loadSidebarProject() {
  const project = await request(`/v1/projects/${encodeURIComponent(projectId)}`);
  const definition = project.definition || project;
  $("project-name").textContent = definition.name || "";
  if (definition.description) {
    $("project-instruction").textContent = definition.description;
    $("project-instruction").hidden = false;
  }
}
$("settings-link").href = `/simple/?settings=1#${encodeURIComponent(token)}`;
loadSidebarProject().catch(() => {});
JAIneFeedback.watch({ stays: ["connection", "model-status", "block-detail"] });

async function request(path, options = {}) {
  const response = await fetch(path, {
    ...options,
    cache: "no-store",
    headers: {
      Authorization: `Bearer ${token}`,
      ...(options.body ? { "Content-Type": "application/json" } : {}),
      ...options.headers,
    },
  });
  const body = await response.json();
  if (!response.ok) {
    throw Object.assign(new Error(body.error || `HTTP ${response.status}`), { status: response.status, body });
  }
  return body;
}

function showError(error) {
  JAIneFeedback.notify(`Kunde inte bekräfta körningens tillstånd: ${error.message}`, { error: true, key: "connection" });
  $("connection").textContent = "Tillståndet är inte bekräftat just nu.";
  $("connection").className = "";
  $("state").textContent = run ? `${run.state} (inaktuell)` : "Ej ansluten";
  for (const id of ["stop", "resume", "fork", "approve", "request-changes"]) $(id).disabled = true;
}

function fieldText(value) {
  if (typeof value === "string") return value;
  if (value == null) return "";
  return JSON.stringify(value);
}

function elapsed(at) {
  const seconds = Math.max(0, Math.floor((Date.now() - at) / 1000));
  const minutes = Math.floor(seconds / 60);
  if (minutes >= 60) return `${Math.floor(minutes / 60)} tim ${minutes % 60} min`;
  if (minutes > 0) return `${minutes} min ${seconds % 60} sek`;
  return `${seconds} s`;
}

// The run's five phases, in the order the server reports them.
const PHASES_INFO = {
  preparation: ["Inventera och förbered", "Inventera och förbered: underlaget läses", "Läser underlag, skapar processregister och förslag på pilotprocess."],
  pilot_scope: ["Välj pilotprocess", "Välj pilotprocess: välj första process att skapa ", "En process väljs som pilot och du ger ett begränsat för att skapa den i 2c8."],
  pilot_review: ["Bygg och granska pilot", "Bygg och granska pilotprocess: pilotprocessen byggs så att du kan granska den", "Pilotprocessen byggs i 2c8 och du granskar den. Pilotens upplägg används sedan som referens för resterande processer."],
  build: ["Bygg resterande processer", "Bygg resterande processer: processerna byggs en i taget", "Varje process byggs och granskas i 2c8 med utgångspunkt i den pilot du godkände som mall."],
  delivery: ["Godkänn leverans", "Godkänn leverans: slutkontroll och godkännande", "Helheten kontrolleras (språk, dokumentlänkar, navigation och täckning) och du godkänner leveransen."],
};
function clock(at) {
  return Number.isSafeInteger(at) ? new Date(at).toLocaleTimeString("sv-SE", { hour: "2-digit", minute: "2-digit" }) : "";
}
function showPhases() {
  const phases = Array.isArray(run.phases) ? run.phases.filter(phase => PHASES_INFO[phase.id]) : [];
  $("phases").hidden = !phases.length;
  $("phase-card").hidden = !phases.length;
  if (!phases.length) return;
  const waitingForUser = Boolean(run.pendingDecision);
  const items = phases.map(phase => {
    const item = document.createElement("li");
    item.className = phase.status;
    const label = document.createElement("span");
    label.textContent = PHASES_INFO[phase.id][0];
    const note = document.createElement("small");
    const time = clock(phase.at);
    note.textContent = phase.status === "done" ? (time ? (phase.id === "build" ? `klar ${time}` : `godkänd ${time}`) : "klar")
      : phase.status === "current" ? (waitingForUser ? "väntar på ditt beslut" : time ? `pågår · från ${time}` : "pågår")
      : "väntar";
    item.append(label, note);
    if (phase.status === "current") item.setAttribute?.("aria-current", "step");
    return item;
  });
  $("phase-list").replaceChildren(...items);
  const index = phases.findIndex(phase => phase.status === "current");
  const shown = index < 0 ? phases.length - 1 : index;
  const [, title, text] = PHASES_INFO[phases[shown].id];
  $("phase-title").textContent = title;
  $("phase-text").textContent = run.state === "completed" ? "Leveransen är godkänd och körningen är klar."
    : waitingForUser ? "Väntar på ditt beslut. Granska underlaget i kortet bredvid." : text;
  const work = Array.isArray(run.work) ? run.work : [];
  $("work").hidden = !work.length;
  if (!work.length) return;
  const done = work.filter(entry => entry.status === "done").length;
  $("work-count").textContent = `${done} av ${work.length} processer klara`;
  $("work-bar").max = work.length;
  $("work-bar").value = done;
  $("work-list").replaceChildren(...work.map(entry => {
    const item = document.createElement("li");
    const mark = { done: "✓ ", active: "▶ ", update: "↻ " }[entry.status] || "○ ";
    item.textContent = `${mark}${entry.kind === "L0" ? `Översikt (L0) ${entry.name}` : entry.name}`;
    if (entry.status === "active") item.className = "ims-active";
    return item;
  }));
}

function render(snapshot) {
  if (!snapshot || !Number.isSafeInteger(snapshot.revision) || !Number.isSafeInteger(snapshot.eventSeq)) {
    throw new Error("Ogiltig körningsbild från servern");
  }
  run = snapshot;
  $("start").hidden = true;
  $("run").hidden = false;
  $("connection").textContent = "";
  $("connection").className = "";
  JAIneFeedback.clear("connection");
  $("state").textContent = run.state;
  if (run.agent) $("state").title = [run.agent.provider, run.agent.model, run.agent.reasoningEffort].filter(Boolean).join(" · ");
  showRunReasoning();
  showPhases();
  $("step").textContent = fieldText(run.step) || "Förbereder nästa steg";
  const active = ["queued", "running", "stopping", "reconciling"].includes(run.state);
  $("progress").hidden = !active;
  if (!startInitialized && Number.isSafeInteger(run.createdAt)) {
    startedAt = run.createdAt;
    startInitialized = true;
  }
  const attempt = Object.hasOwn(run, "activeInference") ? run.activeInference : legacyModelWait;
  const progress = [fieldText(run.step) || "Arbete pågår"];
  if (attempt) {
    const status = {
      waiting: "väntar",
      headersReceived: "svar klart · inväntar data",
      receiving: "tar emot svar",
    }[attempt.state];
    if (status) progress.push(status);
    if (Number.isSafeInteger(attempt.startedAt)) progress.push(` tid: ${elapsed(attempt.startedAt)}`);
    if (Number.isSafeInteger(attempt.observedAt)) progress.push(`senaste aktivitet: för ${elapsed(attempt.observedAt)} sedan`);
  }
  if (lastTool) progress.push(`senaste verktyg: ${lastTool}`);
  $("progress-detail").textContent = run.state === "stopping"
    ? "Avbrott begärt; ett redan skickat anrop kan fortfarande slutföras."
    : progress.join(" · ");
  $("stop").disabled = !["queued", "running", "waitingForDecision", "reconciling"].includes(run.state);
  $("resume").disabled = !["stopped", "blocked"].includes(run.state);
  $("fork").disabled = !run.lastCheckpoint || !["stopped", "blocked", "completed"].includes(run.state);
  $("message-text").disabled = run.state === "completed" || pendingMessage !== null;
  $("message-send").disabled = run.state === "completed" || sendingMessage;
  $("stop-detail").textContent = run.stopInfo
    ? "Avbrott bekräftat. Redan utförda ändringar bevaras."
    : "";
  const unresolved = run.unresolvedOperations || [];
  $("block-detail").hidden = run.state !== "blocked" && !unresolved.length;
  const latestStateEvent = stateEvents.findLast(event => event.seq <= run.eventSeq);
  $("block-reason").textContent = run.state === "blocked"
    ? cursor < run.eventSeq ? "Hämtar blockeringsorsaken …"
      : latestStateEvent?.kind === "run.failed"
      ? `Blockerad: ${fieldText(latestStateEvent.message)}`
      : "Blockerad: orsaken är ännu inte tillgänglig i händelsehistoriken."
    : "";
  $("unresolved-operations").replaceChildren();
  for (const operation of unresolved) {
    const item = document.createElement("li");
    item.textContent = `${operation.summary || operation.tool || operation.opId} · ${operation.state === "unknown" ? "okänt utfall" : operation.state}`;
    $("unresolved-operations").append(item);
  }
  $("resume-guidance").textContent = unresolved.length
    ? ["stopped", "blocked"].includes(run.state)
      ? "Välj Fortsätt för att försöka stämma av skrivningarna innan nytt arbete kan börja. Avstämningen kan kräva ytterligare åtgärder."
      : "Skrivningarnas utfall behöver stämmas av innan nytt arbete kan fortsätta."
    : run.state === "blocked" ? "Åtgärda orsaken och välj Fortsätt för att försöka återuppta arbetet." : "";
  const decision = run.pendingDecision;
  if (targetDecisionId !== decision?.decisionId) {
    targetDecisionId = decision?.decisionId || null;
    targetRepository = null;
    targetRepositoryError = "";
  }
  $("decision-card").hidden = !decision;
  if (decision) {
    $("decision-detail").replaceChildren();
    const heading = document.createElement("p");
    const title = document.createElement("strong");
    title.textContent = decision.title || "Beslut";
    heading.append(title);
    const summary = document.createElement("div");
    renderText(summary, decision.summary || "");
    const revision = document.createElement("p");
    revision.className = "ims-muted";
    revision.textContent = `Underlag revision ${decision.evidenceRevision ?? "okänd"}.`;
    $("decision-detail").append(heading, summary, revision);
    for (const reference of decision.evidence || []) {
      const artifact = run.artifacts?.find(item => reference === item.artifactId || reference === `artifact:${item.name}`);
      const item = document.createElement(artifact ? "button" : "span");
      item.textContent = artifact ? `${artifact.name} · version ${artifact.version}` : reference;
      if (artifact) {
        item.type = "button";
        item.className = "quiet";
        item.onclick = () => openArtifact(artifact.artifactId);
      }
      $("decision-detail").append(item);
    }
    const writes = decision.classes?.some(value => ["create", "modify", "lock"].includes(value));
    const repo = targetRepository?.id === decision.repositoryId ? targetRepository : null;
    const target = repo && decision.repositoryName
      ? `${decision.repositoryName} (${repo.id.slice(0, 8)}…) · språk: ${decision.primaryLocale || "okänt"}${decision.secondaryLocale ? `, ${decision.secondaryLocale} (titlar skrivs på alla)` : ""} · ${repo.models === 0 && decision.modelsEmpty ? "Inga modeller hittades (dokument ej kontrollerade)" : decision.modelCount ? `Innehåller ${decision.modelCount} modeller` : "Innehåller modeller"}`
      : `${decision.repositoryId || "målrepo saknas"} · ${targetRepositoryError || (writes ? "kontrollerar repo och befintliga modeller …" : "ingen skrivning begärd")}`;
    const change = decision.previousRepositoryId ? `Byte av målrepo: ${decision.previousRepositoryName || decision.previousRepositoryId} → ${decision.repositoryName || decision.repositoryId}. ` : "";
    const warning = repo && (!decision.modelsEmpty || repo.models > 0) ? " Körningen får skriva i ett repo som redan har innehåll." : "";
    $("decision-policy").textContent = `${change}Målrepo: ${target}${decision.pilotTitle ? ` · pilotmodell: ${decision.pilotTitle}` : ""} · område: ${decision.area || "hela uppdraget"} · ${decision.classes?.map(value => ({
      create: "skapa modeller", modify: "ändra modeller", lock: "låsa målrepot",
    })[value] || value).join(", ") || "inga skrivrättigheter"}. Godkännandet gäller bara detta underlag och denna avgränsning.${warning}`;
    $("decision-policy").className = targetRepositoryError ? "ims-error"
      : repo && (!decision.modelsEmpty || repo.models > 0) ? "ims-warning" : "";
    const created = decision.newRepository;
    if (created) {
      $("decision-policy").textContent = `Nytt repo skapas i 2c8 när du godkänner: ${created.name} · språk: ${[created.primaryLocale, created.secondaryLocale].filter(Boolean).join(", ")}. JAIne kontrollerar att namnet är ledigt. Skrivning i repot kräver ett eget beslut.`;
      $("decision-policy").className = "";
    }
    if (decision.languages?.length) {
      $("decision-policy").textContent += ` Bindande språk när du godkänner: ${decision.languages.join(", ")} (först är huvudspråk).`;
    }
    $("approve").textContent = created ? "Godkänn och skapa repot" : "Godkänn";
    $("approve").disabled = run.state !== "waitingForDecision" || (writes && (!decision.repositoryId || !repo || !decision.repositoryName || typeof decision.modelsEmpty !== "boolean"));
    $("request-changes").disabled = run.state !== "waitingForDecision";
  }
  const artifacts = $("artifacts");
  artifacts.replaceChildren();
  appendList(artifacts, "Arbetsfiler", run.artifacts);
  renderSources();
}

function appendList(container, label, items) {
  const heading = document.createElement("h3");
  heading.textContent = label;
  container.append(heading);
  const list = document.createElement("ul");
  for (const item of items || []) {
    const li = document.createElement("li");
    const text = typeof item === "object" && item !== null
      ? [item.name || item.title || item.artifactId || item.modelId, item.verificationStatus || item.status,
        item.verified === true ? "verifierad" : item.verified === false ? "ej verifierad" : "",
        Array.isArray(item.sourceRefs) && item.sourceRefs.length ? `källor: ${item.sourceRefs.map(sourceName).join(", ")}` : ""]
        .filter(Boolean).join(" · ") || fieldText(item)
      : fieldText(item);
    if (item.artifactId) {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "quiet";
      button.textContent = text;
      button.onclick = () => openArtifact(item.artifactId);
      li.append(button);
    } else {
      li.textContent = text;
    }
    list.append(li);
  }
  if (!list.childElementCount) {
    const li = document.createElement("li");
    li.textContent = "Inga bekräftade resultat ännu";
    list.append(li);
  }
  container.append(list);
}


async function loadDecisionRepository(snapshot, force = false) {
  const decision = snapshot.pendingDecision;
  if (!decision?.classes?.some(value => ["create", "modify", "lock"].includes(value))) return;
  if (force) {
    targetRepository = null;
    render(snapshot);
  }
  if (!decision.repositoryId) {
    targetRepositoryError = "skrivmandat kräver ett utpekat målrepo";
    render(snapshot);
    return;
  }
  if (!force && targetRepository?.id === decision.repositoryId) return;
  const requestedRun = snapshot.runId;
  try {
    const result = await request("/v1/repositories");
    if (!Array.isArray(result.repositories)) throw new Error("Ogiltig repoförteckning");
    const repository = result.repositories.find(item => item.id === decision.repositoryId);
    if (!repository?.name) throw new Error("Målrepot hittades inte i 2c8");
    if (repository.name !== decision.repositoryName) throw new Error("Målrepots namn har ändrats; begär ett nytt godkännande");
    const setup = await request(`/simple/repository-setup?repositoryId=${encodeURIComponent(repository.id)}`);
    if (setup.models !== 0 && setup.models !== 1) {
      throw new Error("Kunde inte fastställa om målrepot redan innehåller modeller");
    }
    if (runId !== requestedRun || run?.revision !== snapshot.revision
      || run?.pendingDecision?.decisionId !== decision.decisionId) return;
    targetRepository = { id: repository.id, name: repository.name, models: setup.models };
    targetRepositoryError = "";
  } catch (error) {
    if (runId !== requestedRun || run?.revision !== snapshot.revision
      || run?.pendingDecision?.decisionId !== decision.decisionId) return;
    targetRepositoryError = `målrepot kunde inte kontrolleras: ${error.message}`;
  }
  render(snapshot);
}

// A source is told by its name; the id stays in the tooltip, for troubleshooting.
function sourceName(reference) {
  return manifestSources.find(source => source.sourceId === reference)?.name || "okänd källa";
}

// The sources only show while step 1 (inventory) is the active one, and never in any other step.
function renderSources() {
  const container = $("sources");
  const phase = Array.isArray(run?.phases) ? run.phases.find(item => item.status === "current")?.id : undefined;
  const show = phase === "preparation" && manifestSources.length > 0;
  $("sources-card").hidden = !show;
  if (!show) { container.replaceChildren(); return; }
  const list = document.createElement("ul");
  list.className = "plan-items";
  for (const source of manifestSources) {
    const item = document.createElement("li");
    item.textContent = source.status === "readable" ? `✓ ${source.name}` : `⚠ ${source.name} · kunde inte läsas`;
    list.append(item);
  }
  container.replaceChildren(list);
}

async function loadSources(snapshot) {
  if (!snapshot.sourceManifestId || loadedManifestId === snapshot.sourceManifestId) return;
  const container = $("sources");
  container.textContent = "Hämtar källförteckningen …";
  try {
    const data = await request(`/v1/ims/source-manifests/${encodeURIComponent(snapshot.sourceManifestId)}?projectId=${encodeURIComponent(snapshot.projectId)}`);
    if (runId !== snapshot.runId) return;
    if (data.manifestId !== snapshot.sourceManifestId || data.projectId !== snapshot.projectId || !Array.isArray(data.sources)) {
      throw new Error("Källmanifestet hör inte till körningen");
    }
    manifestSources = data.sources;
    renderSources();
    loadedManifestId = data.manifestId;
  } catch (error) {
    container.textContent = `Källförteckningen kunde inte läsas: ${error.message}`;
  }
}

async function openArtifact(artifactId) {
  const requestedRun = runId;
  const detail = $("artifact-detail");
  detail.textContent = "Hämtar versionsbundet underlag …";
  $("debug-card").open = true;
  try {
    const data = await request(`/v1/ims/runs/${encodeURIComponent(requestedRun)}/artifacts/${encodeURIComponent(artifactId)}`);
    if (runId !== requestedRun || data.artifact?.artifactId !== artifactId) return;
    detail.replaceChildren();
    const title = document.createElement("h3");
    title.textContent = `${data.artifact.name} · version ${data.artifact.version}`;
    const sources = document.createElement("p");
    sources.textContent = `Källor: ${data.sourceRefs?.map(sourceName).join(", ") || "inga angivna"}`;
    const content = document.createElement("pre");
    content.textContent = fieldText(data.content);
    detail.append(title, sources, content);
  } catch (error) {
    detail.textContent = `Underlaget kunde inte läsas: ${error.message}`;
  }
}

function toast(event) {
  const kind = event.kind === "run.failed" ? "error" : event.kind === "stop.confirmed" ? "info" : "success";
  JAIneFeedback.notify(event.kind === "stop.confirmed"
    ? `Avbrottet bekräftat. ${event.data?.unknownWrites ? "Skrivutfall behöver stämmas av." : "Inga okända skrivutfall."}`
    : fieldText(event.message).split("\nKvarstående granskningsfynd:\n")[0] || (kind === "error" ? "Körningen misslyckades" : "Körningen är klar"),
  { kind, context: "Körningen", key: "run" });
}

function appendEvents(events, notify) {
  for (const event of events) {
    if (!Number.isSafeInteger(event.seq) || event.seq <= cursor) continue;
    const li = document.createElement("li");
    li.textContent = `${event.at ? new Date(event.at).toLocaleString("sv-SE") : ""} · ${fieldText(event.message) || event.kind}`;
    $("events").append(li);
    cursor = event.seq;
    if (["run.failed", "resume.requested", "run.started", "stop.confirmed", "run.completed"].includes(event.kind)) {
      stateEvents.push(event);
    }
    if (event.kind === "run.completed") {
      const [summary, ...findingParts] = fieldText(event.message).split("\nKvarstående granskningsfynd:\n");
      $("completion").hidden = false;
      $("completion-summary").textContent = summary;
      $("completion-findings").replaceChildren();
      if (findingParts.length) {
        const heading = document.createElement("h3");
        heading.textContent = "Kvarstående granskningsfynd";
        const list = document.createElement("ul");
        for (const finding of findingParts.join("\nKvarstående granskningsfynd:\n").split(/\n- /)) {
          const item = document.createElement("li");
          item.textContent = finding.replace(/^- /, "");
          list.append(item);
        }
        $("completion-findings").append(heading, list);
      }
    }
    if (event.kind === "user.message" || event.kind === "progress") {
      const message = document.createElement("li");
      message.textContent = `${event.kind === "user.message" ? "Du" : "JAIne"}: ${fieldText(event.message)}`;
      $("chat-log").append(message);
    }
    if (["run.started", "resume.requested"].includes(event.kind) && Number.isSafeInteger(event.at)) {
      startedAt = event.at;
    }
    if (event.kind === "tool.started" || event.kind === "tool.completed" || event.kind === "write.intent") {
      lastTool = fieldText(event.data?.toolName || event.data?.tool);
      legacyModelWait = null;
    }
    if (event.kind === "provider.waiting") legacyModelWait = { state: "waiting", startedAt: event.at };
    if (["provider.finished", "run.failed", "resume.requested", "stop.confirmed", "run.completed"].includes(event.kind)) {
      legacyModelWait = null;
    }
    if (notify && ["run.completed", "run.failed", "stop.confirmed"].includes(event.kind)) toast(event);
  }
}

async function refresh() {
  const snapshot = await request(`/v1/ims/runs/${encodeURIComponent(runId)}`);
  if (snapshot.projectId !== projectId) throw new Error("Körningen hör till ett annat projekt");
  render(snapshot);
  await loadDecisionRepository(snapshot);
  await loadSources(snapshot);
  if (!initialEventsLoaded) {
    const baseline = snapshot.eventSeq;
    await loadEvents(baseline, baseline);
    initialEventsLoaded = true;
    render(snapshot);
    return;
  }
  if (cursor > snapshot.eventSeq) {
    $("events").replaceChildren();
    $("completion").hidden = true;
    $("completion-findings").replaceChildren();
    $("chat-log").replaceChildren();
    cursor = 0;
    stateEvents = [];
    initialEventsLoaded = false;
    startInitialized = false;
    pendingMessage = null;
    $("chat-log").replaceChildren();
    throw new Error("Händelsesekvensen ändrades; läs om körningen");
  }
  await loadEvents(snapshot.eventSeq, -1);
  render(snapshot);
}

async function loadEvents(targetSeq, baseline) {
  do {
    const before = cursor;
    const page = await request(`/v1/ims/runs/${encodeURIComponent(runId)}/events?after=${before}&limit=100`);
    if (page.gap || !Array.isArray(page.events)) throw new Error("Händelserna är inte sammanhängande; läs om körningen");
    for (const event of page.events) appendEvents([event], event.seq > baseline);
    if (cursor <= before && cursor < targetSeq) throw new Error("Saknade händelser i körningens historik");
  } while (cursor < targetSeq);
}
async function command(name, extra = {}) {
  if (!run) return;
  const expectedRevision = run.revision;
  for (const id of ["stop", "resume", "fork", "approve", "request-changes"]) $(id).disabled = true;
  try {
    const outcome = await request(`/v1/ims/runs/${encodeURIComponent(runId)}/commands`, {
      method: "POST",
      body: JSON.stringify({ command: name, idempotencyKey: crypto.randomUUID(), expectedRevision, ...extra }),
    });
    if (!outcome.run || (name === "forkFromCheckpoint" && !outcome.forkedRun)) {
      throw new Error("Ogiltigt kommandosvar från servern");
    }
    const next = outcome.forkedRun || outcome.run;
    if (next.runId !== runId) {
      runId = next.runId;
      params.set("runId", runId);
      history.replaceState(null, "", `${location.pathname}?${params}#${encodeURIComponent(token)}`);
      $("events").replaceChildren();
      $("completion").hidden = true;
      $("completion-findings").replaceChildren();
      cursor = 0;
      stateEvents = [];
      initialEventsLoaded = false;
      startInitialized = false;
      lastTool = null;
      legacyModelWait = null;
      $("artifact-detail").replaceChildren();
    }
    render(next);
    await refresh();
  } catch (error) {
    if (error.status === 409 && error.body?.run) {
      render(error.body.run);
      JAIneFeedback.notify("Körningen hade ändrats. Granska den nya revisionen innan du försöker igen.", { error: true });
    } else {
      showError(error);
    }
  }
}

$("message-form").onsubmit = async event => {
  event.preventDefault();
  if (!run || sendingMessage || run.state === "completed") return;
  if (!pendingMessage) {
    const text = $("message-text").value.trim();
    const length = new TextEncoder().encode(text).length;
    if (!length || length > 8000) {
      $("message-status").textContent = "Meddelandet måste innehålla 1–8000 byte.";
      return;
    }
    pendingMessage = { idempotencyKey: crypto.randomUUID(), text };
  }
  sendingMessage = true;
  $("message-send").disabled = true;
  $("message-text").disabled = true;
  try {
    const response = await request(`/v1/ims/runs/${encodeURIComponent(runId)}/messages`, {
      method: "POST", body: JSON.stringify(pendingMessage),
    });
    if (!Number.isSafeInteger(response.eventSeq)) throw new Error("Ogiltigt meddelandesvar från servern");
    pendingMessage = null;
    $("message-text").value = "";
    $("message-status").textContent = `Meddelandet sparades (händelse ${response.eventSeq}). Det är inget godkännande.${["stopped", "waitingForDecision"].includes(run.state) ? " Det läses när arbetet fortsätter." : ""}`;
  } catch (error) {
    if (error.status && error.status < 500) pendingMessage = null;
    $("message-status").textContent = `Meddelandet kunde inte bekräftas: ${error.message}${pendingMessage ? ". Försök igen med samma meddelande." : ""}`;
  } finally {
    sendingMessage = false;
    $("message-send").disabled = run?.state === "completed";
    $("message-text").disabled = run?.state === "completed" || pendingMessage !== null;
  }
};

$("stop").onclick = () => {
  if (confirm("Avbryt stoppar nya skrivningar, men påbörjade kan ha utförts. Fortsätt?")) {
    command("stop");
  }
};
$("resume").onclick = () => command("resume");
$("fork").onclick = () => {
  const checkpoint = run?.lastCheckpoint;
  if (!checkpoint) return;
  if (confirm("Skapa en ny körning från kontrollpunkten? Tidigare historik och externa ändringar bevaras. Senare skrivningar kan kräva ett nytt isolerat målrepo.")) {
    command("forkFromCheckpoint", { checkpointId: checkpoint.checkpointId || checkpoint.id });
  }
};
$("approve").onclick = async () => {
  if ($("approve").disabled || !run?.pendingDecision) return;
  const snapshot = run;
  await loadDecisionRepository(snapshot, true);
  if (run?.revision !== snapshot.revision || $("approve").disabled) return;
  if (snapshot.pendingDecision.classes?.some(value => ["create", "modify", "lock"].includes(value)) && targetRepository?.models > 0
    && !confirm(`Målrepot "${targetRepository.name}" innehåller redan modeller. Godkänn skrivning till detta repo?`)) return;
  await command("approve", { decisionId: snapshot.pendingDecision.decisionId, repositoryId: snapshot.pendingDecision.repositoryId });
};
$("request-changes").onclick = () => {
  const note = $("decision-note").value.trim();
  if (!note) { JAIneFeedback.notify("Beskriv vilken ändring som behövs.", { error: true }); return; }
  command("requestChanges", { decisionId: run?.pendingDecision?.decisionId || run?.pendingDecision?.id, note });
};
$("pick").onclick = async () => {
  try {
    const picked = await request("/v1/system/pick-folder", { method: "POST" });
    if (picked.path && picked.selectionToken) {
      $("folder").value = picked.path;
      selectionToken = picked.selectionToken;
      $("start-explanation").hidden = false;
    }
  } catch (error) { showError(error); }
};
// The levels the chosen model lists; none is sent unless one is picked.
let models = [];
function levelName(level) {
  if (level === "off") return "av";
  return level === "on" ? "på" : level;
}
// The kinds of work a level can be chosen for, with what JAIne suggests for each.
const PHASES = [["design", "high"], ["pilot", "medium"], ["build", "low"], ["wrapup", "medium"]];
function levelsOf(metadata) {
  return (Array.isArray(metadata?.supportedReasoningEfforts) ? metadata.supportedReasoningEfforts : [])
    .filter(level => typeof level === "string" && /^[a-z]{1,16}$/.test(level));
}
function fillLevels(select, levels, first, chosen) {
  select.replaceChildren(...[["", first], ...levels.map(level => [level, levelName(level)])].map(([value, text]) => {
    const option = document.createElement("option");
    option.value = value;
    option.textContent = text;
    return option;
  }));
  select.value = levels.includes(chosen) ? chosen : "";
}
// What the phases send: only levels that were picked.
function phaseLevels(prefix) {
  const picked = {};
  for (const [phase] of PHASES) {
    const value = $(`${prefix}-${phase}`).value;
    if (value) picked[phase] = value;
  }
  return picked;
}
function showReasoning() {
  const metadata = models.find(model => model.id === $("model").value)?.metadata;
  const levels = (Array.isArray(metadata?.supportedReasoningEfforts) ? metadata.supportedReasoningEfforts : [])
    .filter(level => typeof level === "string" && /^[a-z]{1,16}$/.test(level));
  const standard = typeof metadata?.defaultReasoningEffort === "string"
    ? `Standard (${levelName(metadata.defaultReasoningEffort)})` : "Standard";
  $("reasoning").replaceChildren(...[["", standard], ...levels.map(level => [level, levelName(level)])].map(([value, text]) => {
    const option = document.createElement("option");
    option.value = value;
    option.textContent = text;
    return option;
  }));
  $("reasoning").value = "";
  $("reasoning-container").hidden = !levels.length;
  for (const [phase, suggested] of PHASES) {
    fillLevels($(`reasoning-${phase}`), levels, "Som ovan", suggested);
  }
  $("phase-reasoning").hidden = !levels.length;
}
$("model").onchange = showReasoning;
// The models of the run's provider, read once; their reasoning levels come with them.
let runModels = { provider: "", list: [] };
function runFieldFocused() {
  const id = String(document.activeElement?.id || "");
  return id === "run-model" || id.startsWith("run-reasoning-");
}
// The levels of the picked model, for the table under it.
function fillRunLevels(chosen) {
  const agent = run.agent;
  const picked = $("run-model").value || agent.model;
  const levels = levelsOf(runModels.list.find(entry => entry.id === picked)?.metadata);
  for (const [phase] of PHASES) {
    fillLevels($(`run-reasoning-${phase}`), levels, `Som allmänt (${levelName(agent.reasoningEffort || "standard")})`, chosen[phase]);
  }
  $("run-reasoning-levels").hidden = !levels.length;
}
async function showRunReasoning() {
  if (!run?.agent) return;
  const agent = run.agent;
  const phases = agent.reasoningByPhase || {};
  const now = PHASES.map(([phase]) => `${{ design: "analys", pilot: "pilot", build: "bygge", wrapup: "avslut" }[phase]}: ${levelName(phases[phase] || agent.reasoningEffort || "standard")}`).join(" · ");
  $("run-reasoning-now").textContent = `Gäller nu: ${agent.model} · ${now}`;
  if (runModels.provider !== agent.provider) {
    runModels = { provider: agent.provider, list: [] };
    try {
      const data = await request(`/v1/providers/${encodeURIComponent(agent.provider)}/models`);
      if (runModels.provider === agent.provider) runModels.list = Array.isArray(data.models) ? data.models : [];
    } catch { /* the lists stay empty and what depends on them stays hidden */ }
  }
  // Only a local model can be exchanged; the provider never can.
  const switchable = agent.provider === "ollama" && runModels.list.length > 0;
  const hasLevels = levelsOf(runModels.list.find(entry => entry.id === agent.model)?.metadata).length > 0;
  $("run-reasoning").hidden = run.state === "completed" || !(switchable || hasLevels);
  $("run-model-row").hidden = !switchable;
  if (runFieldFocused()) return;
  if (switchable) {
    const ids = runModels.list.map(entry => entry.id);
    if (!ids.includes(agent.model)) ids.unshift(agent.model);
    $("run-model").replaceChildren(...ids.map(id => {
      const option = document.createElement("option");
      option.value = id;
      option.textContent = id;
      return option;
    }));
    $("run-model").value = agent.model;
  }
  fillRunLevels(phases);
}
$("run-model").onchange = () => fillRunLevels(phaseLevels("run-reasoning"));
$("reasoning-save").onclick = async () => {
  $("reasoning-save").disabled = true;
  try {
    const body = { reasoningByPhase: phaseLevels("run-reasoning") };
    if (run.agent.reasoningEffort) body.reasoningEffort = run.agent.reasoningEffort;
    if (!$("run-model-row").hidden && $("run-model").value && $("run-model").value !== run.agent.model) body.model = $("run-model").value;
    render(await request(`/v1/ims/runs/${encodeURIComponent(runId)}/reasoning`, { method: "POST", body: JSON.stringify(body) }));
    $("reasoning-status").textContent = "Sparat..";
  } catch (error) { showError(error); }
  $("reasoning-save").disabled = false;
};
async function loadModels() {
  const generation = ++modelLoad;
  const provider = $("provider").value;
  $("model").replaceChildren();
  $("model").disabled = true;
  models = [];
  showReasoning();
  $("model-status").textContent = "Hämtar modeller …";
  try {
    const data = await request(`/v1/providers/${encodeURIComponent(provider)}/models`);
    if (generation !== modelLoad) return;
    if (!Array.isArray(data.models) || !data.models.length) throw new Error("Inga modeller hittades.");
    for (const model of data.models) {
      const option = document.createElement("option");
      option.value = model.id;
      option.textContent = model.name;
      $("model").append(option);
    }
    $("model").disabled = false;
    models = data.models;
    showReasoning();
    $("model-status").textContent = `${data.models.length} modeller tillgängliga.${provider === "codex" ? " Codex är inte stabil för IMS: dess egna verktyg kan inte stängas av helt." : ""}`;
  } catch (error) {
    if (generation !== modelLoad) return;
    $("model-status").textContent = `${error.message} Logga in via projektvyn om providern kräver det.`;
  }
}
$("provider").onchange = loadModels;
async function loadProviders() {
  const data = await request("/v1/providers");
  if (!Array.isArray(data.providers)) throw new Error("Ogiltigt providersvar");
  const available = data.providers.filter(provider =>
    provider.enabled && ["ollama", "copilot-2c8-grounded", "codex"].includes(provider.id));
  if (!available.length) throw new Error("Ingen provider för IMS-körningar är tillgänglig");
  for (const provider of available) {
    const option = document.createElement("option");
    option.value = provider.id;
    option.textContent = provider.name || provider.id;
    $("provider").append(option);
  }
  await loadModels();
}
$("create").onclick = async () => {
  if (!pendingCreate && (!selectionToken || $("model").disabled || !$("model").value)) {
    JAIneFeedback.notify("Välj källmapp och en tillgänglig modell.", { error: true }); return;
  }
  $("create").disabled = true;
  try {
    if (!pendingCreate) {
      const manifest = await request("/v1/ims/source-manifests", {
        method: "POST", body: JSON.stringify({ projectId, selectionToken }),
      });
      pendingCreate = { projectId, sourceManifestId: manifest.manifestId,
        provider: $("provider").value, model: $("model").value, idempotencyKey: crypto.randomUUID() };
      if ($("reasoning").value) pendingCreate.reasoningEffort = $("reasoning").value;
      const phases = phaseLevels("reasoning");
      if (Object.keys(phases).length) pendingCreate.reasoningByPhase = phases;
    }
    const created = await request("/v1/ims/runs", {
      method: "POST", body: JSON.stringify(pendingCreate),
    });
    pendingCreate = null;
    runId = created.runId;
    params.set("runId", runId);
    history.replaceState(null, "", `${location.pathname}?${params}#${encodeURIComponent(token)}`);
    cursor = 0;
    initialEventsLoaded = false;
    render(created);
    await poll();
  } catch (error) {
    if (error.status && error.status < 500) pendingCreate = null;
    showError(error);
  }
  finally { $("create").disabled = false; }
};

async function poll() {
  try { await refresh(); }
  catch (error) { showError(error); }
  setTimeout(poll, 3000);
}

if (!projectId || !token) {
  showError(new Error("Projekt-ID eller behörighet saknas i länken"));
} else if (runId) {
  poll();
} else {
  $("start").hidden = false;
  $("state").textContent = "Nytt uppdrag";
  $("connection").textContent = "Välj källmapp för en ny körning.";
  loadProviders().catch(showError);
  request(`/v1/ims/runs?projectId=${encodeURIComponent(projectId)}`).then(data => {
    if (!Array.isArray(data.runs)) throw new Error("Ogiltig körningslista");
    if (!data.runs.length) return;
    const heading = document.createElement("h3");
    heading.textContent = "Tidigare körningar";
    $("previous-runs").append(heading);
    for (const previous of data.runs) {
      const link = document.createElement("a");
      link.href = `/simple/ims-run?projectId=${encodeURIComponent(projectId)}&runId=${encodeURIComponent(previous.runId)}${params.get("ims") === "run" ? "&ims=run" : ""}#${encodeURIComponent(token)}`;
      link.textContent = `${previous.step || "Körning"} · ${previous.state || "okänd status"}`;
      const line = document.createElement("p");
      line.append(link);
      $("previous-runs").append(line);
    }
  }).catch(showError);
}
