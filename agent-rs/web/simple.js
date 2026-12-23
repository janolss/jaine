"use strict";

const $ = id => document.getElementById(id);
const token = decodeURIComponent(location.hash.slice(1));
const openSettingsOnLoad = new URLSearchParams(location.search).get("settings") === "1";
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

let projects = [];
let activeProject = null;
let activeView = "library";
let availableRepositories = [];
let repositoriesLoaded = false;
let pendingProjectCreate = null;
function showView(view) {
  const previousView = showView.last;
  showView.last = view;
  activeView = view;
  $("project-library").hidden = view !== "library";
  $("chat-view").hidden = view !== "chat";
  $("chat-form").hidden = view !== "chat";
  $("workspace-back").hidden = view === "library";
  $("page-title").textContent = view === "library" ? "IMS-projekt" : "Chatt";
  document.title = `${view === "library" ? "Alla projekt" : "Chatt"} – JAIne`;
  if (previousView && previousView !== view) {
    (view === "library" ? $("library-title") : $("main"))?.focus?.();
  }
}

function randomId() {
  if (!globalThis.crypto?.randomUUID) throw new Error("Webbläsaren kan inte skapa projekt-ID.");
  return globalThis.crypto.randomUUID();
}

async function loadProjectPages() {
  const result = [];
  let after = "";
  for (let page = 0; page < 100; page++) {
    const suffix = after ? `&after=${encodeURIComponent(after)}` : "";
    const data = await request(`/v1/project-pages?limit=100${suffix}`);
    if (!Array.isArray(data.projects)) throw new Error("Ogiltigt svar från JAIne.");
    result.push(...data.projects);
    if (!data.nextCursor) return result;
    if (data.nextCursor === after) throw new Error("Projektlistan kunde inte läsas.");
    after = data.nextCursor;
  }
  throw new Error("Projektlistan är för lång.");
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
    description.textContent = project.definition.description || "Ingen beskrivning.";
    const nextAction = document.createElement("p");
    nextAction.className = "project-card-next";
    const meta = document.createElement("div");
    meta.className = "project-card-meta";
    const chip = document.createElement("span");
    chip.className = "status-chip";
    chip.textContent = "IMS-projekt";
    meta.append(chip);
    nextAction.textContent = "";
    const open = projectButton(project, "quiet");
    open.textContent = "Öppna projekt";
    const remove = document.createElement("button");
    remove.type = "button";
    remove.className = "quiet danger";
    remove.textContent = "Radera";
    armedDelete(remove, "Klicka igen för att radera", () => deleteProject(project));
    card.append(heading, description, nextAction, meta, open, remove);
    $("project-cards").append(card);
  }
  $("project-empty").hidden = projects.length > 0;
  $("project-cards").hidden = projects.length === 0;
  $("project-list-status").textContent = projects.length
    ? `${projects.length} projekt`
    : "";
}

async function refreshProjects() {
  $("project-list-status").textContent = "Hämtar projekt …";
  try {
    projects = await loadProjectPages();
    projects.sort((left, right) => left.definition.name.localeCompare(right.definition.name));
    renderProjectLibrary();
  } catch (error) {
    $("project-list-status").textContent = error.message;
  }
}

async function openProject(project) {
  location.href = `/simple/ims-run?projectId=${encodeURIComponent(project.id)}#${encodeURIComponent(token)}`;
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
    $("project-create-status").textContent = `Projektet kunde inte skapas: ${error.message}`;
  } finally {
    $("project-create-submit").disabled = false;
  }
});

$("project-create").addEventListener("cancel", () => { pendingProjectCreate = null; });

function openProjectLibrary() {
  activeProject = null;
  showView("library");
  refreshProjects();
}

$("workspace-back").addEventListener("click", openProjectLibrary);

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
  closeMetrics();
  updateContext();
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
  // Steerable models start on "low": long tasks take far too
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
  select.replaceChildren(new Option("Hämtar AI-modeller …", ""));
  $("retry-models").hidden = true;
  $("models-status").textContent = "Hämtar AI-modeller …";
  const provider = $("provider").value;
  const generation = providerGeneration;
  updateStart();
  try {
    const [data, saved] = await Promise.all([
      request(`/v1/providers/${encodeURIComponent(provider)}/models`), savedModel(provider)]);
    if (generation !== providerGeneration) return;
    if (!Array.isArray(data.models) || !data.models.length) {
      throw new Error("Inga AI-modeller.");
    }
    models = data.models;
    select.replaceChildren();
    for (const model of data.models) select.add(new Option(model.name, model.id));
    select.value = data.models.some(model => model.id === saved) ? saved : data.models[0].id;
    select.disabled = false;
    showModelDetails();
    $("models-status").textContent = `${data.models.length} ${data.models.length === 1 ? "AI-modell" : "AI-modeller"}.`;
  } catch (error) {
    if (generation !== providerGeneration) return;
    select.replaceChildren(new Option("Inga AI-modeller", ""));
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
  $("model").replaceChildren(new Option("Välj leverantör eller logga in", ""));
  $("retry-models").hidden = true;
  $("models-status").textContent = "";
  const provider = providers.find(item => item.id === $("provider").value);
  const generation = providerGeneration;
  $("login").disabled = !provider || !provider.enabled || !provider.requiresLogin;
  $("login-status").textContent = provider?.requiresLogin ? "Logga in för att hämta AI-modeller." : "";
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
    if (!providers.length) throw new Error("Ingen aktiv leverantör.");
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

// Answers are shown as text. A small fixed part of markdown is read: "- " and "1. " lists, **bold**,
// `code`, "#" headings (as bold lines), ``` blocks, ```mermaid diagrams and tables, where a [link](https://…) can be opened. Nothing
// the model writes becomes markup of its own, and text without any of this is shown exactly as written.
const LIST_ITEM = /^\s*(?:[-*•]|\d+[.)])\s+(.*)$/;
const HEADING = /^\s{0,3}#{1,6}\s+(.*?)\s*#*\s*$/;
const INLINE = /\*\*([^*\n]+)\*\*|`([^`\n]+)`/g;
const TABLE_ROW = /^\s*\|.*\|\s*$/;
const TABLE_RULE = /^\s*\|(\s*:?-{3,}:?\s*\|)+\s*$/;
const CELL_LINK = /^\[([^\]]+)\]\((https?:\/\/[^\s()]+)\)$/;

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

function tableCells(line) {
  return line.trim().slice(1, -1).split(/(?<!\\)\|/).map(cell => cell.trim().replace(/\\\|/g, "|"));
}

function addCell(row, kind, text) {
  const cell = document.createElement(kind);
  const link = CELL_LINK.exec(text);
  if (link) {
    const anchor = document.createElement("a");
    anchor.textContent = link[1];
    anchor.href = link[2];
    anchor.target = "_blank";
    anchor.rel = "noopener noreferrer";
    // Where it leads is shown before it is opened.
    anchor.title = link[2];
    cell.append(anchor);
  } else addInline(cell, text);
  row.append(cell);
}

// A table scrolls sideways by itself, so a wide one does not widen the conversation.
function table(header, rows) {
  const wrap = document.createElement("div");
  wrap.className = "table-wrap";
  wrap.tabIndex = 0;
  const element = document.createElement("table");
  const head = document.createElement("thead");
  const headRow = document.createElement("tr");
  for (const text of header) addCell(headRow, "th", text);
  head.append(headRow);
  const content = document.createElement("tbody");
  for (const cells of rows) {
    const row = document.createElement("tr");
    for (const text of cells) addCell(row, "td", text);
    content.append(row);
  }
  element.append(head, content);
  wrap.append(element);
  return wrap;
}

const FENCE = /^\s{0,3}```\s*([\w-]*)\s*$/;

// Diagrams are drawn in a sandboxed frame (diagram.js), which hands back a picture.
let diagramFrame = null;
let diagramReady = null;
let diagramCount = 0;
const drawings = new Map();

function openDiagramFrame() {
  diagramReady ??= new Promise(resolve => {
    diagramFrame = document.createElement("iframe");
    diagramFrame.className = "diagram-frame";
    diagramFrame.setAttribute("sandbox", "allow-scripts");
    diagramFrame.setAttribute("aria-hidden", "true");
    diagramFrame.tabIndex = -1;
    addEventListener("message", event => {
      if (event.source !== diagramFrame.contentWindow) return;
      if (event.data.ready) return resolve();
      drawings.get(event.data.id)?.(event.data);
    });
    diagramFrame.src = "/simple/diagram.html";
    document.body.append(diagramFrame);
  });
  return diagramReady;
}

function drawDiagram(source) {
  if (!document.body) return Promise.reject(new Error("sidan kan inte visa diagram"));
  return new Promise((resolve, reject) => {
    const id = ++diagramCount;
    const done = result => {
      clearTimeout(timer);
      drawings.delete(id);
      if (result.error) reject(new Error(result.error));
      else resolve(result);
    };
    const timer = setTimeout(() => done({ error: "det tog för lång tid" }), 30000);
    openDiagramFrame().then(() => {
      drawings.set(id, done);
      const theme = matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
      diagramFrame.contentWindow.postMessage({ id, source, theme }, "*");
    });
  });
}

function codeBlock(source) {
  const block = document.createElement("pre");
  const code = document.createElement("code");
  code.textContent = source;
  block.append(code);
  return block;
}

function button(text) {
  const element = document.createElement("button");
  element.type = "button";
  element.className = "quiet";
  element.textContent = text;
  return element;
}

// The same flowchart drawn from left to right, if it says to draw downwards: its siblings are then
// stacked, which suits a chat better when there are many of them.
function sideways(source) {
  const header = /^([ \t]*(?:flowchart|graph))(?:[ \t]+(?:TD|TB))?[ \t]*(;|$)/m;
  return header.test(source) ? source.replace(header, "$1 LR$2") : null;
}

// The source is shown until the picture is there, and stays one click away.
function diagram(source) {
  const block = document.createElement("div");
  block.className = "diagram";
  const note = document.createElement("p");
  note.className = "hint";
  note.textContent = "Ritar diagrammet …";
  const tools = document.createElement("div");
  tools.className = "diagram-tools";
  tools.hidden = true;
  const sourceButton = button("Visa källan");
  const sizeButton = button("Anpassa till bredden");
  const turnButton = button("");
  turnButton.hidden = true;
  tools.append(sourceButton, sizeButton, turnButton);
  const view = document.createElement("div");
  view.className = "diagram-view";
  view.tabIndex = 0;
  const image = document.createElement("img");
  image.alt = "Diagram";
  const code = codeBlock(source);
  block.append(note, tools, view, code);
  drawDiagram(source).then(drawn => {
    let shown = null;
    let turned = null;
    let fitted = false;
    // What is left for the picture inside the view's padding and border.
    const room = () => block.clientWidth - 18;
    // A diagram that would become unreadably small keeps its size and scrolls.
    const readable = drawing => drawing.width * 0.6 <= room();
    const size = () => {
      view.className = fitted ? "diagram-view fitted" : "diagram-view";
      sizeButton.textContent = fitted ? "Full storlek" : "Anpassa till bredden";
      sizeButton.hidden = shown.width <= room();
      // A large diagram opens where it begins, for a tree at its root.
      view.scrollLeft = image.offsetWidth * shown.start.x - view.clientWidth / 2;
      view.scrollTop = image.offsetHeight * shown.start.y - view.clientHeight / 2;
    };
    const show = drawing => {
      shown = drawing;
      image.width = Math.ceil(drawing.width);
      image.height = Math.ceil(drawing.height);
      image.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(drawing.svg)}`;
      view.append(image);
      note.hidden = true;
      code.hidden = sourceButton.textContent === "Visa källan";
      tools.hidden = false;
      turnButton.textContent = drawing === drawn ? "Rita från vänster till höger" : "Rita uppifrån och ned";
      fitted = readable(drawing);
      size();
    };
    // The room is only known while the chat is on screen, so the choice of direction waits for that.
    let chosen = false;
    new ResizeObserver(async () => {
      if (!block.clientWidth) return;
      if (chosen) {
        if (shown) sizeButton.hidden = shown.width <= room();
        return;
      }
      chosen = true;
      const other = readable(drawn) ? null : sideways(source);
      // A drawing that fails or is no narrower leaves the diagram as it was written.
      const drawing = other && await drawDiagram(other).catch(() => null);
      if (drawing && drawing.width < drawn.width) {
        turned = drawing;
        turnButton.hidden = false;
      }
      show(turned || drawn);
    }).observe(block);
    turnButton.addEventListener("click", () => show(shown === drawn ? turned : drawn));
    sizeButton.addEventListener("click", () => { fitted = !fitted; size(); });
    sourceButton.addEventListener("click", () => {
      code.hidden = !code.hidden;
      sourceButton.textContent = code.hidden ? "Visa källan" : "Dölj källan";
    });
  }, error => {
    note.textContent = `Diagrammet kunde inte ritas: ${error.message}`;
  });
  return block;
}

// The end of the JSON object or array that starts at `start`, or -1 when there is none.
function jsonEnd(text, start) {
  const closers = [];
  let inString = false;
  for (let at = start; at < text.length; at++) {
    const char = text[at];
    if (inString) {
      if (char === "\\") at++;
      else if (char === "\"") inString = false;
    } else if (char === "\"") {
      inString = true;
    } else if (char === "{" || char === "[") {
      closers.push(char === "{" ? "}" : "]");
    } else if (char === "}" || char === "]") {
      if (closers.pop() !== char) return -1;
      if (!closers.length) return at + 1;
    }
  }
  return -1;
}

// JSON that starts a line and ends one, as lines[at..=last], is shown as written, in a block: as
// text lines its indentation would be lost and `code` or **bold** in a string would be read.
function jsonBlock(lines, at) {
  if (!/^\s*[{[]/.test(lines[at])) return null;
  const rest = lines.slice(at).join("\n");
  const start = rest.search(/[{[]/);
  const end = jsonEnd(rest, start);
  if (end < 0 || !/^[ \t]*(?:\n|$)/.test(rest.slice(end))) return null;
  try {
    JSON.parse(rest.slice(start, end));
  } catch {
    return null;
  }
  return { text: rest.slice(start, end), last: at + (rest.slice(0, end).match(/\n/g) || []).length };
}

function renderText(body, text, markdown = true) {
  const lines = String(text).split("\n");
  if (!markdown || !lines.some((line, at) => FENCE.test(line) || LIST_ITEM.test(line) || HEADING.test(line) ||
      TABLE_RULE.test(lines[at + 1] || "") && TABLE_ROW.test(line) || new RegExp(INLINE.source).test(line))) {
    body.textContent = text;
    return;
  }
  body.className = "rich";
  const blocks = [];
  let paragraph = null;
  let list = null;
  for (let at = 0; at < lines.length; at++) {
    const line = lines[at];
    const fence = FENCE.exec(line);
    if (fence) {
      let end = at + 1;
      while (end < lines.length && !/^\s{0,3}```\s*$/.test(lines[end])) end++;
      const source = lines.slice(at + 1, end).join("\n");
      // A block that was never closed is not drawn: it may be half a diagram.
      blocks.push(fence[1].toLowerCase() === "mermaid" && end < lines.length ? diagram(source) : codeBlock(source));
      paragraph = null;
      list = null;
      at = end;
      continue;
    }
    if (TABLE_ROW.test(line) && TABLE_RULE.test(lines[at + 1] || "")) {
      const rows = [];
      let end = at + 2;
      while (end < lines.length && TABLE_ROW.test(lines[end])) rows.push(tableCells(lines[end++]));
      blocks.push(table(tableCells(line), rows));
      paragraph = null;
      list = null;
      at = end - 1;
      continue;
    }
    const json = jsonBlock(lines, at);
    if (json) {
      blocks.push(codeBlock(json.text));
      paragraph = null;
      list = null;
      at = json.last;
      continue;
    }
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

// The meter is a snapshot of the last request, independent of the totals in the answer.
const number = new Intl.NumberFormat("sv-SE", { maximumFractionDigits: 2 });
const shortTime = new Intl.DateTimeFormat("sv-SE", { hour: "2-digit", minute: "2-digit", hourCycle: "h23" });
const fullTime = new Intl.DateTimeFormat("sv-SE", { dateStyle: "short", timeStyle: "medium", hourCycle: "h23" });
const available = value => Number.isFinite(value) && value >= 0;
let contextLines = [];
let popupOwner = null;
let closeTimer;

function closeMetrics() {
  clearTimeout(closeTimer);
  popupOwner?.setAttribute("aria-expanded", "false");
  popupOwner?.removeAttribute("aria-describedby");
  popupOwner = null;
  $("chat-metrics").hidden = true;
}

function positionMetrics() {
  if (!popupOwner) return;
  const popup = $("chat-metrics");
  const rect = popupOwner.getBoundingClientRect();
  const left = rect.left + (rect.width - popup.offsetWidth) / 2;
  const above = rect.top - 14;
  const below = window.innerHeight - rect.bottom - 14;
  popup.style.maxHeight = Math.max(100, above, below) + "px";
  const top = above >= popup.offsetHeight || above >= below
    ? rect.top - popup.offsetHeight - 6 : rect.bottom + 6;
  popup.style.left = Math.max(8, Math.min(left, window.innerWidth - popup.offsetWidth - 8)) + "px";
  popup.style.top = Math.max(8, Math.min(top, window.innerHeight - popup.offsetHeight - 8)) + "px";
}

function showMetrics(button, title, rows) {
  closeMetrics();
  const popup = $("chat-metrics");
  const heading = document.createElement("strong");
  heading.textContent = title;
  popup.replaceChildren(heading);
  for (const [label, value, style] of rows) {
    const row = document.createElement("div");
    row.className = style || "metric-row";
    const name = document.createElement("span");
    name.textContent = label;
    row.append(name);
    if (value !== undefined) {
      const reading = document.createElement("b");
      reading.textContent = value;
      row.append(reading);
    }
    popup.append(row);
  }
  popupOwner = button;
  button.setAttribute("aria-expanded", "true");
  button.setAttribute("aria-describedby", "chat-metrics");
  popup.hidden = false;
  popup.scrollTop = 0;
  positionMetrics();
}

function deferClose() {
  clearTimeout(closeTimer);
  closeTimer = setTimeout(closeMetrics, 180);
}

function bindMetrics(button, open) {
  button.setAttribute("aria-controls", "chat-metrics");
  button.setAttribute("aria-expanded", "false");
  button.addEventListener("pointerenter", event => { if (event.pointerType === "mouse") open(); });
  button.addEventListener("pointerleave", event => {
    if (event.pointerType === "mouse" && popupOwner === button && !button.matches(":focus-visible")) deferClose();
  });
  button.addEventListener("focus", () => { if (button.matches(":focus-visible")) open(); });
  button.addEventListener("blur", () => { if (popupOwner === button) deferClose(); });
  button.addEventListener("click", event => {
    if (event.pointerType === "touch" && popupOwner === button) closeMetrics();
    else open();
  });
}
$("chat-metrics").addEventListener("pointerenter", () => clearTimeout(closeTimer));
$("chat-metrics").addEventListener("pointerleave", deferClose);
window.addEventListener("keydown", event => {
  if (!popupOwner) return;
  if (event.key === "Escape") closeMetrics();
  else if (event.target === popupOwner && ["ArrowUp", "ArrowDown"].includes(event.key)) {
    event.preventDefault();
    $("chat-metrics").scrollTop += event.key === "ArrowDown" ? 48 : -48;
  }
});
window.addEventListener("pointerdown", event => {
  if (popupOwner && !popupOwner.contains(event.target) && !$("chat-metrics").contains(event.target)) closeMetrics();
});
window.addEventListener("resize", positionMetrics);
window.addEventListener("scroll", event => {
  if (!popupOwner || event.target === $("chat-metrics")) return;
  if (popupOwner.matches(":hover, :focus-visible")) positionMetrics();
  else closeMetrics();
}, true);

function updateContext(stats) {
  const meter = $("context-meter");
  const limits = models.find(item => item.id === stats?.model)?.metadata?.capabilities?.limits;
  const limit = stats?.windowTokens ?? limits?.max_context_window_tokens ?? limits?.maxContextWindowTokens;
  const used = stats?.usedTokens;
  const known = available(used) && available(limit) && limit > 0;
  const percent = known ? Math.min(100, 100 * used / limit) : 0;
  const prefix = stats?.estimated ? "≈ " : "";
  $("context-fill").setAttribute("stroke-dasharray", String(percent) + " 100");
  meter.dataset.level = !known ? "unknown" : percent >= 90 ? "high" : percent >= 70 ? "medium" : "normal";
  contextLines = [];
  if (known) {
    const rounded = Math.round(percent);
    contextLines.push([prefix + rounded + " % använt (" + (100 - rounded) + " % kvar)"],
      [number.format(used) + " / " + number.format(limit) + " tokens"]);
  } else {
    if (available(used)) contextLines.push([prefix + number.format(used) + " tokens använda"]);
    else if (stats?.modelCalls === 1 && available(stats.usage?.inputTokens)) contextLines.push(["Senaste indata", number.format(stats.usage.inputTokens)]);
    else contextLines.push(["Användning saknas"]);
    contextLines.push([limit > 0 ? number.format(limit) + " tokens totalt" : "Maxstorlek saknas"]);
  }
  if (stats?.estimated && available(used)) contextLines.push(["Uppskattat från senaste anropet", undefined, "metric-hint"]);
  meter.setAttribute("aria-label", "Kontextfönster. " + contextLines.map(row => row.slice(0, 2).filter(Boolean).join(" ")).join(". "));
  if (popupOwner === meter) openContext();
}
function openContext() { showMetrics($("context-meter"), "Kontextfönster", contextLines); }
bindMetrics($("context-meter"), openContext);
updateContext();

function answerMetrics(stats) {
  if (!stats) return [["Ingen statistik tillgänglig"]];
  const u = stats.usage || {};
  const rows = [[providerName(stats.provider), stats.model, "metric-model"]];
  const add = (label, value, unit = "") => {
    if (available(value)) rows.push([label, number.format(value) + unit]);
  };
  const time = (label, ms) => {
    if (available(ms)) add(label, ms < 1000 ? ms : ms / 1000, ms < 1000 ? " ms" : " s");
  };
  const speed = (label, tokens, ns) => {
    if (available(tokens) && ns > 0) add(label, tokens * 1e9 / ns, " tok/s");
  };
  add("Tokens in", u.inputTokens);
  add("Lästa från cache", u.cachedInputTokens);
  add("Skrivna till cache", u.cacheWriteTokens);
  add("Tokens ut", u.outputTokens);
  add("Resonemangstokens", u.reasoningTokens);
  time("Modelltid (JAIne)", stats.modelTimeMs);
  time("Tid till svar", u.firstTokenMs);
  if (available(u.totalNs)) time("Total tid (provider)", u.totalNs / 1e6);
  if (available(u.loadNs)) time("Modelladdning", u.loadNs / 1e6);
  if (available(u.prefillNs)) time("Prefill", u.prefillNs / 1e6);
  if (available(u.decodeNs)) time("Generering", u.decodeNs / 1e6);
  speed("Prefillhastighet", u.inputTokens, u.prefillNs);
  speed("Genereringshastighet", u.outputTokens, u.decodeNs);
  if (available(u.nanoAiu)) rows.push(["AI-credits (Copilot)", (u.nanoAiu / 1e9).toLocaleString("sv-SE", { maximumSignificantDigits: 6 })]);
  if (available(u.cost)) rows.push(["Modellfaktor (Copilot)", u.cost.toLocaleString("sv-SE", { maximumSignificantDigits: 8 })]);
  add("Frågans storlek", u.requestBodyBytes, " byte");
  add("Modellanrop", stats.modelCalls);
  add("Verktygsanrop", stats.toolCalls);
  if (u.finishReason === "length") rows.push(["Svaret kortades.", undefined, "metric-warning"]);
  else if (u.finishReason) rows.push(["Avslut", u.finishReason === "stop" ? "Normalt" : u.finishReason]);
  return rows;
}

function actionIcon(name) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS(svg.namespaceURI, "path");
  path.setAttribute("d", {
    copy: "M9 8h10a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H9a2 2 0 0 1-2-2V10a2 2 0 0 1 2-2ZM16 5V4a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v10a2 2 0 0 0 1 2",
    info: "M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0ZM12 11v6M12 7v.2",
    done: "M4 12l5 5L20 6",
  }[name]);
  svg.append(path);
  return svg;
}

function messageFooter(element, role, text, meta) {
  const footer = document.createElement("div");
  footer.className = "message-footer";
  if (role === "JAIne") {
    const action = (name, label) => {
      const button = document.createElement("button");
      button.type = "button";
      button.setAttribute("aria-label", label);
      button.append(actionIcon(name));
      footer.append(button);
      return button;
    };
    const copy = action("copy", "Kopiera svar");
    copy.title = "Kopiera svar";
    let reset;
    copy.addEventListener("click", async () => {
      try {
        await navigator.clipboard.writeText(text);
        clearTimeout(reset);
        copy.replaceChildren(actionIcon("done"));
        copy.setAttribute("aria-label", "Kopierat");
        reset = setTimeout(() => {
          copy.replaceChildren(actionIcon("copy"));
          copy.setAttribute("aria-label", "Kopiera svar");
        }, 2000);
      } catch {
        JAIneFeedback.notify("Kunde inte kopiera.", { error: true });
      }
    });
    const info = action("info", "Svarsstatistik");
    bindMetrics(info, () => showMetrics(info, "Svarsstatistik", answerMetrics(meta.stats)));
  }
  const time = document.createElement("time");
  const at = meta.createdAt;
  if (Number.isSafeInteger(at) && Number.isFinite(new Date(at).getTime())) {
    time.dateTime = new Date(at).toISOString();
    time.textContent = shortTime.format(at);
    time.title = fullTime.format(at);
    footer.append(time);
  }
  if (footer.children.length) element.append(footer);
}

// Returns whether it left the view at the start of a long answer. With `scroll` false the view
// stays where it is, so that what follows such an answer does not move past its start.
function showMessage(role, text, scroll = true, meta = {}) {
  const element = document.createElement("div");
  element.className = `message ${role === "Du" ? "user" : ""}`;
  const title = document.createElement("strong");
  title.textContent = role;
  const body = document.createElement("div");
  renderText(body, text, role !== "Du");
  element.append(title, body);
  if (role === "JAIne" || role === "Du") messageFooter(element, role, text, meta);
  const conversation = $("conversation");
  // Notices and approval cards can stand between a question and its answer.
  const question = Array.from(conversation.children).reverse()
    .find(earlier => String(earlier.className).split(" ").includes("user"));
  conversation.append(element);
  const chat = element.closest ? element.closest(".chat") : null;
  // An answer longer than the view is read from its start, with the question above it.
  if (role === "JAIne" && chat && question && element.offsetHeight > chat.clientHeight - 80) {
    question.scrollIntoView({ block: "start" });
    return true;
  }
  if (scroll) element.scrollIntoView({ block: "nearest" });
  return false;
}

function decisionSummary(approvals) {
  const outcomes = { approved: "godkänt", denied: "nekat", timedOut: "inget svar i tid",
    unavailable: "kunde inte visas",
    notRecorded: "godkänt men inte utfört" };
  return approvals.map(item => `${item.tool}: ${
    item.bySession === true && item.decision === "approved"
      ? "godkänt automatiskt" : outcomes[item.decision] || "okänt"}`).join("\n");
}

function changeWarning(approved) {
  return `Svaret misslyckades. Godkända ändringar kan vara gjorda: ${approved.join(", ")}.`;
}

function progressText(progress) {
  if (!progress.running) return "";
  const steps = progress.steps || [];
  const count = progress.count || 0;
  const model = progress.draft ? "skriver svaret"
    : progress.thinking ? "AI-modellen tänker" : "väntar på AI-modellen";
  const doing = { model, tool: `kör ${progress.tool}` }[progress.phase];
  const capital = text => text.charAt(0).toUpperCase() + text.slice(1);
  const calls = steps.map(step => step.failed ? `${step.tool} (misslyckades)` : step.tool);
  // Only the latest calls are listed.
  if (count > calls.length) calls.unshift("…");
  // Before the first request the agent checks the model and the write lock.
  if (!progress.phase && !count) return "Förbereder svaret …";
  return [
    doing ? `${capital(doing)} (${progress.seconds} s).` : "",
    calls.length ? `Anrop: ${calls.join(", ")}.` : ""
  ].filter(Boolean).join(" ");
}

// The status line under the conversation appears and grows while an answer is on its way, which
// makes the conversation's box lower. A reader who was at the newest message stays there. That is
// judged by the height the box had: the question is brought into view and the status line appears
// at the same time, so no scroll position is seen in between.
function followChat(chat) {
  let height = chat.clientHeight;
  new ResizeObserver(() => {
    if (chat.scrollHeight - height - chat.scrollTop <= 24) chat.scrollTop = chat.scrollHeight;
    height = chat.clientHeight;
  }).observe(chat);
}
const chatBox = $("conversation").closest?.(".chat");
if (chatBox && typeof ResizeObserver === "function") followChat(chatBox);

// The answer being written. It is replaced by the finished one. The conversation scrolls with it, so
// the newest words are in view, unless the reader has scrolled up.
function showDraft(text) {
  const draft = $("chat-draft");
  if (draft.textContent === text && draft.hidden === (text === "")) return;
  const chat = draft.closest ? draft.closest(".chat") : null;
  const appears = draft.hidden && text !== "";
  const following = !chat || chat.scrollHeight - chat.clientHeight - chat.scrollTop <= 24;
  draft.textContent = text;
  draft.hidden = text === "";
  if (chat && (appears || following)) chat.scrollTop = chat.scrollHeight;
  else if (appears) draft.scrollIntoView({ block: "nearest" });
}

// Shows how far the running answer has come. Returns a function that ends it.
function watchProgress(sessionId, generation) {
  let busy = false;
  let ended = false;
  let shown = "";
  // The status line has the spinner; it says where the answer has come, unless it asks something.
  const showProgress = text => {
    const line = $("chat-status");
    if (!text || (line.textContent !== "JAIne arbetar …" && line.textContent !== shown)) return;
    shown = text;
    line.textContent = text;
    if (line.dataset) line.dataset.busy = text;
  };
  const timer = setInterval(async () => {
    // A chat that has been left is not asked about.
    if (busy || generation !== sessionGeneration) return;
    busy = true;
    try {
      const progress = await request(`/v1/chat/progress?sessionId=${encodeURIComponent(sessionId)}`);
      if (!ended && generation === sessionGeneration) {
        // The answer appears in its card as it is written; how far it has come is on the status line.
        showDraft(progress.running && typeof progress.draft === "string" ? progress.draft : "");
        showProgress(progress.running ? progressText(progress) : "");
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
    showDraft("");
    const line = $("chat-status");
    if (line.dataset) delete line.dataset.busy;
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
  create_symbol: "Skapa symbol",
  apply_model_proposal: "Genomföra förslag",
  update_swimlane_settings: "Ändra inställningar för simbanor",
  confirm_translations: "Bekräfta översättningar",
  delete_model: "Ta bort modellen",
  lock_write_repository: "Låsa upp repot för skrivning",
  unlock_write_repository: "Låsa repot för skrivning igen",
  merge_duplicate_objects: "Slå ihop objekt med samma namn",
  merge_duplicate_documents: "Slå ihop dokumentlänkar med samma namn",
  delete_symbol: "Ta bort symboler",
  delete_canvas_vertex: "Ta bort objekt från modellen",
  delete_canvas_edge: "Ta bort kopplingar",
  delete_breakdown: "Ta bort nedbrytning",
  delete_mt_document: "Ta bort dokument",
  delete_layer: "Ta bort lager",
  delete_repository: "Ta bort repot",
  delete_relation: "Ta bort relation",
  delete_matrix: "Ta bort matris",
  delete_description_type: "Ta bort beskrivningstyp",
  delete_document_type: "Ta bort dokumenttyp",
  delete_document_root: "Ta bort dokumentrot",
  delete_model_context: "Ta bort modellkontext",
  unlink_document: "Ta bort dokumentlänk från symbol",
  link_documents_to_exclusive_model_symbol: "Länka dokument till modellens egna symboler",
  create_repository: "Skapa repo",
  create_model_version: "Skapa modellversion",
  create_model_context: "Skapa modellkontext",
  create_relation: "Skapa relation",
  create_description_type: "Skapa beskrivningstyp",
  create_document_type: "Skapa dokumenttyp",
  create_document_root: "Skapa dokumentrot",
  update_repository: "Ändra repot",
  update_model_version: "Ändra modellversion",
  update_model_context: "Ändra modellkontext",
  update_relation: "Ändra relation",
  update_description_type: "Ändra beskrivningstyp",
  update_document_type: "Ändra dokumenttyp",
  update_document_root: "Ändra dokumentrot",
  run_ims_document_smoke: "Testa dokumentlänkar med en provsymbol",
  check_relation_script: "Kontrollera ett relationsskript",
};

// A name entry is a text, or for a symbol an object with its title, type and titles per language.
const nameOf = entry => (typeof entry === "string" ? entry : entry?.title);

const UUID_TEXT = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

// The names of everything the call's arguments point at, in the order they appear.
function namedTargets(approval) {
  const names = approval.names || {};
  const found = [];
  const walk = value => {
    if (typeof value === "string") {
      const name = nameOf(names[value.toLowerCase()]);
      if (name && !found.includes(name)) found.push(name);
    } else if (Array.isArray(value)) value.forEach(walk);
    else if (value && typeof value === "object") Object.values(value).forEach(walk);
  };
  walk(approval.arguments);
  return found;
}

// The arguments with each id replaced by its name; an id that has no name is not shown.
function readableArguments(approval) {
  const names = approval.names || {};
  const replace = value => {
    if (typeof value === "string" && UUID_TEXT.test(value)) return nameOf(names[value.toLowerCase()]) || "(okänt objekt)";
    if (Array.isArray(value)) return value.map(replace);
    if (value && typeof value === "object") {
      return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, replace(item)]));
    }
    return value;
  };
  return replace(approval.arguments);
}

// Says in plain words what is changed, so that the user knows what is approved.
function describeCall(approval) {
  const verb = CALL_VERBS[approval.tool] || `Använda ${approval.tool}`;
  const args = approval.arguments || {};
  let what = verb;
  if (approval.tool === "move_canvas_vertices" && Array.isArray(args.vertices)) {
    what = args.vertices.length === 1 ? "Flytta 1 symbol" : `Flytta ${args.vertices.length} symboler`;
  }
  const targets = namedTargets(approval).filter(name => name !== approval.modelTitle);
  const listed = targets.length
    ? `: ${targets.slice(0, 3).map(name => `"${name}"`).join(", ")}${targets.length > 3 ? ` och ${targets.length - 3} till` : ""}`
    : "";
  if (approval.modelTitle) return `${what}${listed} i modellen "${approval.modelTitle}"`;
  const known = availableRepositories.find(item => item.id === args.repositoryId);
  const chosen = args.repositoryId === repository ? $("repository").selectedOptions?.[0]?.textContent : "";
  const repo = known?.name || chosen || "";
  if (args.modelId) return `${what}${listed} i en modell${repo ? ` i repot "${repo}"` : ""}`;
  if (approval.tool === "lock_write_repository" && repo) return `Låsa upp repot "${repo}" för skrivning`;
  return repo ? `${what}${listed} i repot "${repo}"` : `${what}${listed}`;
}

const TYPE_NAMES = { role: "roll", application: "applikation", core_document: "dokument",
  business_object: "affärsobjekt", activity: "aktivitet", process: "process", position: "befattning",
  organization: "organisation", decision: "vägval" };
const SYMBOL_ROLES = { keepsymbolid: "Behåll", duplicatesymbolids: "Ersätt", newsymbolid: "Nytt objekt" };

// One line for each symbol the call points at: what it does with it, the type and the title in each language.
function symbolLines(approval) {
  const names = approval.names || {};
  const lines = [];
  const seen = new Set();
  const add = (label, id) => {
    const entry = typeof id === "string" ? names[id.toLowerCase()] : null;
    if (!entry || typeof entry !== "object" || seen.has(id.toLowerCase())) return;
    seen.add(id.toLowerCase());
    const type = TYPE_NAMES[String(entry.type || "").toLowerCase()] || entry.type;
    const titles = Object.entries(entry.titles || {}).map(([language, title]) => `${language}: ${title}`).join(", ");
    const models = typeof entry.models === "number"
      ? ` — används i ${entry.models}${entry.modelsComplete === false ? "+" : ""} ${entry.models === 1 ? "modell" : "modeller"}` : "";
    lines.push(`${label}: ${entry.title}${type ? ` (${type})` : ""}${titles ? ` — ${titles}` : ""}${models}`);
  };
  const walk = (value, key) => {
    if (Array.isArray(value)) value.forEach(item => walk(item, key));
    else if (value && typeof value === "object") Object.entries(value).forEach(([k, v]) => walk(v, k));
    else if (/symbol/i.test(key)) add(SYMBOL_ROLES[key.toLowerCase()] || "Gäller", value);
  };
  walk(approval.arguments, "");
  return lines;
}

// What is shown of a call's arguments: ids mean nothing to the user, so a call with nothing else shows none.
// Symbols that have a line of their own need not be repeated in the arguments.
const shownAsLine = (key, value, names) => /symbol/i.test(key)
  && (Array.isArray(value) ? value : [value]).every(item => typeof item === "string"
    && typeof names[item.toLowerCase()] === "object");

function visibleArguments(approval) {
  const args = readableArguments(approval) || {};
  const names = approval.names || {};
  const raw = approval.arguments || {};
  // An id the user cannot read is left out, unless its name is known.
  const unreadable = value => (Array.isArray(value) ? value.every(unreadable) : typeof value === "string"
    && UUID_TEXT.test(value) && !nameOf(names[value.toLowerCase()]));
  const shown = Object.fromEntries(Object.entries(args)
    .filter(([key]) => key !== "repositoryId" && !unreadable(raw[key]) && !shownAsLine(key, raw[key], names)));
  return Object.keys(shown).length ? shown : null;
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
      (approval.destructive ? " Kan inte ångras." : "") +
      ` Nekas efter ${Math.round(approval.expiresInSeconds / 60)} min.` +
      (approval.sessionApprovable === true
        ? " JAIne frågar inte igen."
        : "");
    const shown = visibleArguments(approval);
    const details = document.createElement("pre");
    if (shown) details.textContent = JSON.stringify(shown, null, 2);
    const approve = document.createElement("button");
    const deny = document.createElement("button");
    const approveAll = document.createElement("button");
    approve.type = deny.type = approveAll.type = "button";
    approveAll.textContent = "Godkänn alla";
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
      answered(text || (approved === "session" ? "Alla godkända."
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
    const lines = symbolLines(approval).map(text => {
      const line = document.createElement("div");
      line.className = "approval-line";
      line.textContent = text;
      return line;
    });
    card.append(title, summary, ...lines, ...(shown ? [details] : []), ...choices);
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
  $("login-status").textContent = "Slutför inloggningen i webbläsaren.";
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
    throw new Error("Inga repon. Kontrollera adress och nyckel.");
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
    `${data.repositories.length} repon. Ändring och radering ${access}. ` +
    "Gäller efter omstart.";
  updateStart();
}

async function waitForModelm8() {
  for (let attempt = 0; attempt < 60; attempt++) {
    const health = await request("/health");
    if (health.modelm8ProcessConnected) return;
    if (health.modelm8Process?.state === "failed") {
      throw new Error(
        "modelM8 kunde inte starta med inställningarna. Ändra och starta om.");
    }
    await new Promise(resolve => setTimeout(resolve, 1000));
  }
  throw new Error("Anslutningen tog för lång tid. Starta om.");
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
    $("connect-status").textContent = "Sparat. Gäller efter omstart.";
  } catch (error) {
    $("connect-status").textContent = error.message;
  }
});

confirmed($("forget-settings"), "Bekräfta: glöm inställningarna", async () => {
  try {
    await request("/v1/settings", { method: "DELETE" });
    $("api-key").value = "";
    $("connect-status").textContent =
      "Inställningarna borttagna.";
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
        $("connect-status").textContent = "Ansluter …";
        await waitForModelm8();
        await loadRepositories();
      } else if (health.modelm8Process?.state === "awaiting_key") {
        openSettings();
      } else if (health.modelm8Process?.state === "failed") {
        // The saved settings were not accepted. Say so where it is seen.
        lockConnection();
        $("connect-status").textContent =
          "Anslutningen misslyckades. Ändra och starta om, eller glöm inställningarna.";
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
      ? "Chatten sparas inte längre."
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
      ? "" : "Nya chattar sparas inte.";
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

confirmed($("delete-chats"), "Bekräfta: ta bort alla",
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
    if (result.model !== model) throw new Error("Ogiltigt svar från JAIne.");
    saveModel(sessionProvider, model);
    showReasoning(models.find(item => item.id === model));
    showSummary(model);
    updateContext();
    warmUp();
    showNote(`AI-modell: ${models.find(item => item.id === model)?.name || model}`);
  } catch (error) {
    if (generation !== sessionGeneration) return;
    $("model").value = previous;
    $("chat-status").textContent = `Kunde inte byta AI-modell: ${error.message}`;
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
  showView("chat");
  if ($("provider").value !== chat.provider || !loggedIn || !$("model").value) {
    $("saved-status").textContent =
      `Välj Ny chatt, ${providerName(chat.provider)} och en AI-modell.`;
    return;
  }
  // Opening it again would lose the answer on its way.
  if (chatPending && chat.id === activeChat) {
    $("saved-status").textContent =
      "Vänta på svaret eller avbryt det först.";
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
      throw new Error("Repo eller leverantör har ändrats. Öppna igen.");
    }
    if (typeof result.sessionId !== "string" || !result.sessionId ||
        result.provider !== chat.provider || result.model !== selectedModel ||
        result.repositoryId !== selectedRepository || !Array.isArray(result.turns)) {
      throw new Error("Ogiltigt svar från JAIne.");
    }
    enterSession(result.sessionId, selectedRepository, result.provider, result.model,
      "JAIne ser de 16 senaste meddelandena." +
      (result.saving ? "" : " Fortsättningen sparas inte.") +
      (result.modelWritesBlocked ? " Ändringar är spärrade: repot är okänt. Öppna en ny chatt." : ""));
    activeChat = result.chatId;
    for (const turn of result.turns) {
      showMessage(turn.role === "User" ? "Du" : "JAIne", turn.content, true, turn);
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
    const generation = providerGeneration;
    const previousSessionGeneration = sessionGeneration;
    const result = await request("/v1/sessions", { method: "POST", body: JSON.stringify({
      repositoryId: selectedRepository, model: selectedModel,
      authMode: "server", provider: selectedProvider
    }) });
    if (generation !== providerGeneration || previousSessionGeneration !== sessionGeneration
        || selectedRepository !== $("repository").value
        || (activeProject?.id || null) !== selectedProjectId) {
      throw new Error("Projekt, repo eller leverantör har ändrats. Starta en ny chatt.");
    }
    if (typeof result.sessionId !== "string" || !result.sessionId ||
        result.provider !== selectedProvider || result.model !== selectedModel) {
      throw new Error("Ogiltigt sessionssvar från agenten.");
    }
    if (selectedProjectId) {
      if (selectedProvider === "copilot-chat-only") {
        throw new Error("Fungerar inte med IMS. Välj Copilot 2c8 eller Ollama.");
      }
      await request("/v1/session/project", {
        method: "POST",
        body: JSON.stringify({
          sessionId: result.sessionId,
          projectId: selectedProjectId
        })
      });
    }
    // Saved before the first question can be sent.
    const chatId = $("save-chats").checked ? await saveChat(result.sessionId) : null;
    if (generation !== providerGeneration || previousSessionGeneration !== sessionGeneration
        || selectedRepository !== $("repository").value
        || (activeProject?.id || null) !== selectedProjectId) {
      throw new Error("Projekt, körning, repo eller leverantör har ändrats. Starta en ny chatt.");
    }
    enterSession(result.sessionId, selectedRepository, result.provider, selectedModel,
      "Startad.");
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
  $("message").value = "";
  showMessage("Du", message, true, { createdAt: Date.now() });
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
    const atStart = showMessage("JAIne", result.reply, true, {
      createdAt: result.createdAt ?? Date.now(), stats: result.stats,
    });
    updateContext(result.stats);
    if (result.approvals?.length) {
      showMessage("Bekräftelser", decisionSummary(result.approvals), !atStart);
    }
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
      ? "Automatiskt godkända ändringar kan också vara gjorda." : "";
    const warning = [ran.length ? changeWarning(ran) : "", unseen].filter(Boolean);
    if (warning.length) showMessage("Kontrollera i 2c8", [...warning, "Kontrollera i 2c8."].join(" "));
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

$("settings-open").addEventListener("click", () => {
  openSettings();
  // Read again: a setting may have been changed in the tray app since the page was opened.
  loadSettings();
});
if (openSettingsOnLoad) openSettings();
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
    $("copy-status").textContent = "Kunde inte kopiera.";
  }
}

$("copy-address").addEventListener("click", () => copyText(location.origin, "Adressen"));
$("copy-token").addEventListener("click", () => copyText(token, "Token"));

// Shows the address that is saved, so it need not be found again.
async function loadSettings() {
  try {
    const { twoC8, keepAwake, codex, savedChats, desktop } = await request("/v1/settings");
    if (typeof twoC8?.allowWrites === "boolean") $("writes").checked = twoC8.allowWrites;
    $("codex-section").hidden = !codex;
    $("codex-enabled").checked = codex?.enabled === true;
    if (savedChats) {
      $("save-chats").checked = savedChats.enabled === true;
      $("save-chats").disabled = false;
    }
    $("desktop-section").hidden = !desktop;
    for (const [id, key] of DESKTOP) $(id).checked = desktop?.values[key] === true;
    if (twoC8?.baseUrl && !$("base-url").value) $("base-url").value = twoC8.baseUrl;
    $("keep-awake-section").hidden = !keepAwake?.supported;
    $("keep-awake").checked = keepAwake?.enabled === true;
  } catch {
    // The settings only help; connecting works without them.
  }
}

$("keep-awake").addEventListener("change", async () => {
  const enabled = $("keep-awake").checked;
  try {
    await request("/v1/settings/keep-awake", { method: "PUT", body: JSON.stringify({ enabled }) });
    $("keep-awake-status").textContent = "";
  } catch (error) {
    $("keep-awake").checked = !enabled;
    $("keep-awake-status").textContent = `Inställningen kunde inte sparas: ${error.message}`;
  }
});

$("codex-enabled").addEventListener("change", async () => {
  const enabled = $("codex-enabled").checked;
  try {
    await request("/v1/settings/codex", { method: "PUT", body: JSON.stringify({ enabled }) });
    $("codex-settings-status").textContent = "Sparat. Ladda om sidan för att uppdatera modellvalet.";
  } catch (error) {
    $("codex-enabled").checked = !enabled;
    $("codex-settings-status").textContent = `Inställningen kunde inte sparas: ${error.message}`;
  }
});

// The tray app's own settings, and their names in the agent's answer.
const DESKTOP = [["autostart", "autostart"], ["notify", "notify"], ["check-updates", "checkUpdates"], ["debug-log", "debugLog"]];
for (const [changed] of DESKTOP) {
  $(changed).addEventListener("change", async () => {
    const values = Object.fromEntries(DESKTOP.map(([id, key]) => [key, $(id).checked]));
    try {
      await request("/v1/settings/desktop", { method: "PUT", body: JSON.stringify(values) });
      $("desktop-status").textContent = "Sparat.";
    } catch (error) {
      $(changed).checked = !$(changed).checked;
      $("desktop-status").textContent = `Inställningen kunde inte sparas: ${error.message}`;
    }
  });
}

// Notices and inline progress are shared with the run page: see feedback.js.
JAIneFeedback.watch({
  quiet: ["project-list-status", "saved-status", "project-status", "session-status"],
  stays: ["models-status", "login-status"],
});

async function loadDebugLog() {
  const state = $("debug-log-state");
  try {
    const log = await request("/v1/debug-log?bytes=200000");
    state.textContent = log.enabled
      ? `Debugloggning på: ${log.path || "okänd"}`
      : "Debugloggning är av. Slå på den i tray-appen.";
    $("debug-log-text").hidden = false;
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
    $("debug-log-state").textContent = `Loggen kunde inte tömmas: ${error.message}`;
  }
});

showView("library");
if (!token) {
  $("login").disabled = true;
  $("connect").disabled = true;
  $("login-status").textContent = "Öppna JAIne från menyn.";
  $("project-list-status").textContent = "Öppna JAIne från menyn.";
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
