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

// Identifiers mean nothing to the person reading: UUIDs go, with the brackets and the label around them.
// In JSON an identifier is a value, and without it the JSON no longer parses ("sourceIds": [,]),
// so JSON that holds one is kept as it is (as in chat.rs, without_ids).
const UUID = "[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}";
function noIds(text) {
  const found = new RegExp(`(?<![0-9a-z-])${UUID}(?![0-9a-z-])`, "i");
  if (!found.test(text)) return text;
  return outsideJson(text, idsOutOfText, json => found.test(json));
}

// Changes the text around the JSON in it; JSON for which `keep` says yes stays as it is.
function outsideJson(text, change, keep = () => true) {
  let out = "";
  let last = 0;
  for (const [from, to] of jsonSpans(text)) {
    if (!keep(text.slice(from, to))) continue;
    out += change(text.slice(last, from)) + text.slice(from, to);
    last = to;
  }
  return out + change(text.slice(last));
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

// The JSON objects and arrays in the text, also after text on a line or over several lines.
function jsonSpans(text) {
  const spans = [];
  for (let at = 0; at < text.length; at++) {
    if (text[at] !== "{" && text[at] !== "[") continue;
    const end = jsonEnd(text, at);
    if (end < 0) continue;
    try {
      JSON.parse(text.slice(at, end));
    } catch {
      continue;
    }
    spans.push([at, end]);
    at = end - 1;
  }
  return spans;
}

function idsOutOfText(text) {
  return text
    .replace(new RegExp(`\\s*[(\\[]\\s*(?:(?:uuid|id)\\s*[:=]?\\s*)?${UUID}\\s*[)\\]]`, "gi"), "")
    .replace(new RegExp(`(?:[A-Za-zÅÄÖåäö]*[iI]d|uuid)\\s*[:=]\\s*["'\`]?${UUID}["'\`]?`, "gi"), "")
    .replace(new RegExp(`["'\`]?(?<![0-9a-z-])${UUID}(?![0-9a-z-])["'\`]?`, "gi"), "")
    .replace(/[ \t]{2,}/g, " ")
    .replace(/ +([,.;:])/g, "$1")
    .replace(/\(\s*\)/g, "");
}

// JSON that starts a line and ends one, as lines[at..=last]: it is shown as written, in a block.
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

function codeBlock(source) {
  const block = document.createElement("pre");
  const code = document.createElement("code");
  code.textContent = source;
  block.append(code);
  return block;
}

function renderText(body, text) {
  text = noIds(String(text));
  // Some models write the two characters \n instead of a line break. Real breaks can stand in the
  // same text, since JAIne appends its own notes, so they do not tell whether this happened.
  // Inside JSON \n is part of a string and stays.
  text = outsideJson(text, part => part.replaceAll("\\n", "\n"));
  const lines = text.split("\n");
  if (!lines.some(line => LIST_ITEM.test(line) || HEADING.test(line) || new RegExp(INLINE.source).test(line))) {
    body.textContent = text;
    return;
  }
  body.className = "rich";
  const blocks = [];
  let paragraph = null;
  let list = null;
  for (let at = 0; at < lines.length; at++) {
    const line = lines[at];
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
// The heading is the model's own words and it may forget to report. After a few tool calls
// without a new report, what it is doing is shown under the heading too.
const STALE_AFTER_TOOLS = 3;
let toolsSinceReport = 0;
let working = null;
let legacyModelWait = null;
let modelLoad = 0;
let pendingCreate = null;
let loadedManifestId = null;
let manifestSources = [];
let selectionToken = null;
let pendingMessage = null;
let sendingMessage = false;
let targetDecisionId = null;
let renderedOptionsKey = null;
let targetRepository = null;
let targetRepositoryError = "";
let stateEvents = [];
let pendingFresh = null;
let freshBusy = false;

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
  JAIneFeedback.notify(`Körningen kunde inte hämtas: ${error.message}`, { error: true, key: "connection" });
  $("connection").textContent = "Inte hämtat än.";
  $("connection").className = "";
  $("fresh-target").hidden = true;
  $("state").textContent = run ? `${run.state} (inaktuell)` : "Ej ansluten";
  for (const id of ["stop", "resume", "fork", "approve", "request-changes"]) $(id).disabled = true;
}

function fieldText(value) {
  if (typeof value === "string") return noIds(value);
  if (value == null) return "";
  return noIds(JSON.stringify(value));
}

function elapsed(at) {
  const seconds = Math.max(0, Math.floor((Date.now() - at) / 1000));
  const minutes = Math.floor(seconds / 60);
  if (minutes >= 60) return `${Math.floor(minutes / 60)} tim ${minutes % 60} min`;
  if (minutes > 0) return `${minutes} min ${seconds % 60} sek`;
  return `${seconds} s`;
}

// The run's four phases, in the order the server reports them.
const PHASES_INFO = {
  preparation: ["Förbered och välj pilot", "Förbered och välj pilot: underlaget läses", "Läser underlaget, gör processregister och föreslår pilot."],
  pilot_review: ["Bygg och granska pilot", "Bygg och granska pilot", "Piloten byggs och du granskar den. Resten byggs likadant."],
  build: ["Bygg resterande processer", "Bygg resterande processer: processerna byggs en i taget", "Varje process byggs och granskas enligt piloten."],
  delivery: ["Godkänn leverans", "Godkänn leverans: slutkontroll", "Språk, dokumentlänkar, navigation och täckning kontrolleras."],
};
// What a yes answers, by what the run asks for.
const APPROVE_TEXT = {
  preparation_review: ["Ja, förberedelsen stämmer", "Ja: underlaget och processregistret stämmer."],
  pilot_write: ["Ja, bygg pilotprocessen", "Ja: piloten byggs."],
  pilot_review: ["Ja, bygg resten som piloten", "Ja: resten byggs som piloten."],
  build_write: ["Ja, tillåt ändringen i 2c8", "Ja: ändringen görs."],
  delivery_review: ["Ja, godkänn leveransen", "Ja: körningen avslutas."],
};
function clock(at) {
  return Number.isSafeInteger(at) ? new Date(at).toLocaleTimeString("sv-SE", { hour: "2-digit", minute: "2-digit" }) : "";
}

const TOOL_WORK = {
  ims_source_list: "Går igenom källorna",
  ims_source_search: "Söker i källorna",
  ims_source_read: "Läser en källa",
  ims_flow_inventory: "Noterar flödena i ett dokument",
  ims_save_artifact: "Sparar ett underlag",
  ims_read_artifact: "Läser ett underlag",
  ims_record_plan_item: "Registrerar ett underlag",
  ims_record_model: "Noterar en modell",
  ims_work_item: "Uppdaterar arbetslistan",
  ims_request_decision: "Förbereder ett beslut",
  get_methodology: "Läser metoden",
  check_titles: "Kontrollerar namn",
  propose_model_from_text: "Tar fram ett modellförslag",
  apply_model_proposal: "Skapar modellen i 2c8",
  create_process_model: "Skapar en modell i 2c8",
  create_process_map: "Skapar en processkarta i 2c8",
  review_process_model: "Granskar en modell",
  update_titles: "Uppdaterar titlar i 2c8",
  link_document: "Länkar ett dokument",
};

function showWork() {
  const stale = working && toolsSinceReport >= STALE_AFTER_TOOLS
    && ["running", "reconciling", "stopping"].includes(run.state);
  $("step-now").hidden = !stale;
  $("step-now").textContent = stale
    ? TOOL_WORK[working] || working
    : "";
}
let shownPhases = null;
let openedPhase = null;
const WORKING = ["queued", "running", "stopping", "reconciling"];
function phasePath(phase) {
  return `/v1/ims/runs/${encodeURIComponent(runId)}/phases/${phase}`;
}
function closePhase() {
  openedPhase = null;
  $("phase-record").hidden = true;
}
// What a step was approved on, shown when its circle is clicked.
async function openPhase(phase) {
  openedPhase = phase;
  const number = Object.keys(PHASES_INFO).indexOf(phase) + 1;
  $("phase-record").hidden = false;
  $("phase-record-title").textContent = `Steg ${number}: ${PHASES_INFO[phase][0]}`;
  $("phase-record-decisions").replaceChildren();
  $("redo-confirm").hidden = true;
  $("redo-yes").hidden = true;
  $("redo").hidden = false;
  $("redo").disabled = true;
  $("redo-problem").textContent = "";
  try {
    const record = await request(phasePath(phase));
    if (openedPhase !== phase) return;
    const shown = record.decisions.map(decision => {
      const entry = document.createElement("article");
      const title = document.createElement("strong");
      title.textContent = decision.title || "Beslut";
      const when = document.createElement("p");
      when.className = "ims-muted";
      // A choice between buttons of its own is told by the label chosen, not as yes or no.
      const chosen = decision.options?.length >= 2;
      const answer = decision.status === "approved" ? (chosen ? `Valt: ${decision.options[0]}` : "Godkänt")
        : chosen ? "" : "Nej";
      // The approval's note repeats the label that is already shown.
      const note = chosen && decision.status === "approved" ? "" : decision.note;
      when.textContent = [answer, clock(decision.at), note].filter(Boolean).join(" · ");
      const summary = document.createElement("div");
      renderText(summary, decision.summary || "");
      entry.append(title, when, summary);
      return entry;
    });
    if (!shown.length) {
      const none = document.createElement("p");
      none.textContent = "Inget har beslutats i det här steget än.";
      shown.push(none);
    }
    $("phase-record-decisions").replaceChildren(...shown);
    // A working run can still be run again: it is stopped first.
    const stoppable = WORKING.includes(run.state) || run.state === "waitingForDecision";
    const blocked = WORKING.includes(run.state) ? null : record.blocked;
    $("redo-problem").textContent = blocked || "";
    $("redo").disabled = Boolean(blocked);
    $("redo").onclick = () => confirmRedo(phase, record, stoppable && WORKING.includes(run.state));
  } catch (error) {
    $("redo-problem").textContent = error.message;
  }
}
function confirmRedo(phase, record, mustStop) {
  $("redo").hidden = true;
  $("redo-confirm").hidden = false;
  $("redo-yes").hidden = false;
  $("redo-yes").disabled = false;
  $("redo-new-run").hidden = !record.newRun && !record.mayRename;
  $("redo-keep-row").hidden = !record.newRun;
  $("redo-name").value = record.name || "";
  $("redo-keep-read").checked = false;
  const effect = record.newRun
    ? "En ny körning startar från början. Det gamla repot rörs inte."
    : record.models.length
      ? `Besluten från det här steget upphör att gälla, och ${record.models.length} modeller tas bort ur repot:`
      : "Besluten från det här steget upphör att gälla. Inga modeller tas bort.";
  // Running the pilot again asks for a repository name and says nothing about what was made.
  $("redo-effect").textContent = record.mayRename
    ? ""
    : mustStop ? `Körningen avbryts först. ${effect}` : effect;
  $("redo-models").replaceChildren(...(record.mayRename ? [] : record.models).map(([, title]) => {
    const item = document.createElement("li");
    item.textContent = title;
    return item;
  }));
  $("redo-name-label").textContent = record.mayRename ? "Reponamn" : "Namn på nytt tomt repo";
  $("redo-yes").onclick = () => runAgain(phase, record);
}
async function runAgain(phase, record) {
  $("redo-yes").disabled = true;
  $("redo-problem").textContent = "";
  if (record.mayRename && !$("redo-name").value.trim()) {
    $("redo-problem").textContent = "Ange ett reponamn.";
    $("redo-yes").disabled = false;
    return;
  }
  try {
    if (WORKING.includes(run.state)) {
      await command("stop");
      for (let i = 0; i < 120 && WORKING.includes(run.state); i += 1) {
        await new Promise(resolve => setTimeout(resolve, 1000));
      }
      // Stopping may have changed what there is to remove: it is shown again before the yes.
      if (!record.mayRename) {
        await openPhase(phase);
        return;
      }
    }
    const done = await request(phasePath(phase), {
      method: "POST",
      body: JSON.stringify({ confirm: true, keepRead: $("redo-keep-read").checked,
        name: record.newRun || record.mayRename ? $("redo-name").value : null }),
    });
    // The same run goes on: the address stays, so nothing reloads the panel away.
    closePhase();
    params.set("runId", done.runId);
    location.replace(`${location.pathname}?${params}#${encodeURIComponent(token)}`);
  } catch (error) {
    $("redo-problem").textContent = error.message;
    $("redo-yes").disabled = false;
  }
}
$("phase-record-close").onclick = closePhase;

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
      : phase.status === "current" ? (waitingForUser ? "väntar på ditt beslut" : time ? `pågår sedan ${time}` : "pågår")
      : "väntar";
    item.append(label, note);
    // A step that has not started has nothing to show or to run again.
    if (phase.status !== "waiting") {
      item.tabIndex = 0;
      item.setAttribute?.("role", "button");
      item.setAttribute?.("title", "Visa vad som godkändes, eller kör om steget");
      item.onclick = () => openPhase(phase.id);
      item.onkeydown = event => {
        if (event.key !== "Enter" && event.key !== " ") return;
        event.preventDefault();
        openPhase(phase.id);
      };
    }
    if (phase.status === "current") item.setAttribute?.("aria-current", "step");
    return item;
  });
  // The same steps are not replaced at every poll, so that the one in focus stays.
  const key = JSON.stringify([run.runId, waitingForUser, phases]);
  if (shownPhases !== key) {
    shownPhases = key;
    $("phase-list").replaceChildren(...items);
  }
  const index = phases.findIndex(phase => phase.status === "current");
  const shown = index < 0 ? phases.length - 1 : index;
  const [, title, text] = PHASES_INFO[phases[shown].id];
  $("phase-title").textContent = title;
  $("phase-text").textContent = run.state === "completed" ? "Leveransen är godkänd."
    : waitingForUser ? "Väntar på ditt beslut." : text;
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
    item.textContent = `${mark}${entry.kind === "L0" ? `Översikt: ${entry.name}` : entry.name}`;
    if (entry.status === "active") item.className = "ims-active";
    return item;
  }));
}

// Totals for a finished run: what the model did and where the time went.
let statisticsFor = null;
const swedish = new Intl.NumberFormat("sv-SE");
function duration(ms) {
  if (!Number.isFinite(ms)) return "–";
  const minutes = Math.round(ms / 60000);
  if (minutes < 1) return `${Math.round(ms / 1000)} s`;
  return minutes < 60 ? `${minutes} min` : `${Math.floor(minutes / 60)} h ${String(minutes % 60).padStart(2, "0")} min`;
}
const STATISTICS_COLUMNS = [["totals", "Totalt"], ["prepare", "Förberedelse"], ["pilot", "Pilot"], ["build", "Bygge"]];
const STATISTICS_ROWS = [
  ["Modellanrop", s => `${swedish.format(s.modelCalls)}${s.failedCalls ? ` (${s.failedCalls} misslyckade)` : ""}`],
  ["Tokens in", s => swedish.format(s.tokensIn)],
  ["  varav från cache", s => swedish.format(s.tokensCached)],
  ["Tokens ut", s => swedish.format(s.tokensOut)],
  ["Snittid per anrop", s => (s.averageCallSeconds === null ? "–" : `${String(s.averageCallSeconds).replace(".", ",")} s`)],
  ["Tokens/sek, läsa in", s => (s.prefillTokensPerSecond === null ? "–" : swedish.format(s.prefillTokensPerSecond))],
  ["Tokens/sek, generera", s => (s.generationTokensPerSecond === null ? "–" : swedish.format(s.generationTokensPerSecond))],
  ["Verktygsanrop", s => swedish.format(s.toolCalls)],
  ["AI-credits (Copilot)", s => (s.aiCredits === null || s.aiCredits === undefined ? "–" : swedish.format(s.aiCredits))],
  ["Modellfaktor (Copilot)", s => (s.modelFactor === null || s.modelFactor === undefined ? "–" : swedish.format(s.modelFactor))],
  ["Aktiv tid: modellen", s => duration(s.modelMs)],
  ["Aktiv tid: verktyg", s => duration(s.toolMs)],
  ["Väntat på ditt beslut", s => duration(s.userWaitMs)],
  ["Stopp eller fel", s => duration(s.stoppedMs)],
  ["Summa tid", s => duration(s.elapsedMs)],
];
function showStatistics(stats) {
  const cell = (tag, text) => {
    const item = document.createElement(tag);
    item.textContent = text;
    return item;
  };
  const row = (label, values) => {
    const tr = document.createElement("tr");
    tr.append(cell("th", label), ...values.map(value => cell("td", value)));
    return tr;
  };
  const rows = [row("", STATISTICS_COLUMNS.map(([, name]) => name))];
  for (const [label, format] of STATISTICS_ROWS) {
    rows.push(row(label, STATISTICS_COLUMNS.map(([key]) => {
      const sums = key === "totals" ? stats.totals : stats.phases?.[key];
      return sums ? format(sums) : "–";
    })));
  }
  rows.push(row("Total tid", [duration(stats.totals.clockMs), "", "", ""]));
  rows.push(row("Övrig tid", [duration(stats.totals.otherMs), "", "", ""]));
  $("statistics-table").replaceChildren(...rows);
  $("statistics-note").textContent = "Aktiv tid: AI-modellen och verktygen arbetar. Väntan: från fråga till svar.";
  if (stats.sourceCoverage?.summary) $("statistics-note").textContent += " " + stats.sourceCoverage.summary;
  $("statistics").hidden = false;
}
async function loadStatistics() {
  if (!run || run.state !== "completed" || statisticsFor === run.runId) return;
  const wanted = run.runId;
  statisticsFor = wanted;
  try {
    const stats = await request(`/v1/ims/runs/${encodeURIComponent(wanted)}/statistics`);
    if (run?.runId === wanted) showStatistics(stats);
  } catch {
    // The numbers are an extra; the finished run does not depend on them.
    if (statisticsFor === wanted) statisticsFor = null;
  }
}
function render(snapshot) {
  if (!snapshot || !Number.isSafeInteger(snapshot.revision) || !Number.isSafeInteger(snapshot.eventSeq)) {
    throw new Error("Ogiltigt svar från JAIne.");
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
  if (run.state !== "completed") $("statistics").hidden = true;
  loadStatistics();
  $("step").textContent = fieldText(run.step) || "Förbereder nästa steg";
  showWork();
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
      headersReceived: "hämtar resultatet",
      receiving: "tar emot svar",
    }[attempt.state];
    if (status) progress.push(status);
    if (Number.isSafeInteger(attempt.startedAt)) progress.push(` tid: ${elapsed(attempt.startedAt)}`);
    if (Number.isSafeInteger(attempt.observedAt)) progress.push(`senaste aktivitet: för ${elapsed(attempt.observedAt)} sedan`);
  }
  if (lastTool) progress.push(`senaste verktyg: ${lastTool}`);
  $("progress-detail").textContent = run.state === "stopping"
    ? "Stopp begärt."
    : progress.join(" · ");
  $("stop").disabled = !["queued", "running", "waitingForDecision", "reconciling"].includes(run.state);
  $("resume").disabled = !["stopped", "blocked"].includes(run.state);
  $("fork").disabled = !run.lastCheckpoint || !["stopped", "blocked", "completed"].includes(run.state);
  $("message-text").disabled = run.state === "completed" || pendingMessage !== null;
  $("message-send").disabled = run.state === "completed" || sendingMessage;
  $("stop-detail").textContent = run.stopInfo
    ? "Stoppad. Gjorda ändringar ligger kvar."
    : "";
  const unresolved = run.unresolvedOperations || [];
  // While the run works, a write that is under way is not something to check: only one whose
  // outcome is unknown is, or any that is left when the run has stopped.
  const toCheck = ["stopped", "blocked"].includes(run.state)
    ? unresolved
    : unresolved.filter(operation => operation.state === "unknown");
  // Another target is only an option while the pilot is not approved: after that the target is
  // settled, and a finished run has nothing left to move.
  const phase = Array.isArray(run.phases) ? run.phases.find(item => item.status === "current")?.id : undefined;
  $("fresh-target").hidden = !["stopped", "blocked"].includes(run.state)
    || !["preparation", "pilot_review"].includes(phase)
    || unresolved.length > 0 || !run.sourceManifestId || !run.agent;
  $("block-detail").hidden = run.state !== "blocked" && !toCheck.length;
  const latestStateEvent = stateEvents.findLast(event => event.seq <= run.eventSeq);
  $("block-reason").textContent = run.state === "blocked"
    ? cursor < run.eventSeq ? "Hämtar orsaken …"
      : latestStateEvent?.kind === "run.failed"
      ? `Blockerad: ${fieldText(latestStateEvent.message)}`
      : "Blockerad."
    : "";
  $("unresolved-operations").replaceChildren();
  for (const operation of toCheck) {
    const item = document.createElement("li");
    item.textContent = `${operation.summary || operation.tool || operation.opId} · ${operation.state === "unknown" ? "oklart utfall" : operation.state}`;
    $("unresolved-operations").append(item);
  }
  $("resume-guidance").textContent = toCheck.length
    ? ["stopped", "blocked"].includes(run.state)
      ? "Välj Fortsätt för att kontrollera ändringarna."
      : "Ändringarna måste kontrolleras innan arbetet fortsätter."
    : run.state === "blocked" ? "Åtgärda orsaken och välj Fortsätt." : "";
  const decision = run.pendingDecision;
  if (targetDecisionId !== decision?.decisionId) {
    targetDecisionId = decision?.decisionId || null;
    renderedOptionsKey = null;
    $("decision-note").value = "";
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
    revision.textContent = `Version ${decision.evidenceRevision ?? "okänd"}.`;
    $("decision-detail").append(heading, summary, revision);
    for (const reference of decision.evidence || []) {
      const artifact = run.artifacts?.find(item => reference === item.artifactId || reference === `artifact:${item.name}`);
      const item = document.createElement(artifact ? "button" : "span");
      item.textContent = artifact ? `${artifact.name} · version ${artifact.version}` : noIds(String(reference));
      if (artifact) {
        item.type = "button";
        item.className = "quiet";
        item.onclick = () => openArtifact(artifact.artifactId);
      }
      $("decision-detail").append(item);
    }
    const writes = decision.classes?.some(value => ["create", "modify", "lock"].includes(value));
    // The target repository is shown only while it is being decided: once confirmed it is the
    // same in every decision and only noise.
    const repositoryChange = Boolean(decision.previousRepositoryId);
    const aboutRepository = repositoryChange || Boolean(decision.repositoryId && decision.repositoryId !== run.repositoryId)
      || (writes && !decision.repositoryId);
    const target = [decision.repositoryName || (decision.repositoryId ? "repot" : ""),
      decision.primaryLocale ? `språk: ${[decision.primaryLocale, decision.secondaryLocale].filter(Boolean).join(", ")}` : "",
      targetRepositoryError].filter(Boolean).join(" · ") || "inget repo valt";
    const rights = decision.classes?.map(value => ({
      create: "skapa modeller", modify: "ändra modeller", lock: "låsa repot",
    })[value] || value).join(", ");
    const policy = [
      aboutRepository ? `Repo: ${target}` : "",
      decision.pilotTitle ? `pilotmodell: ${decision.pilotTitle}` : "",
      writes ? `omfattning: ${decision.area || "hela uppdraget"}` : "",
      rights || "",
    ].filter(Boolean).join(" · ");
    const change = repositoryChange ? `Byts från ${decision.previousRepositoryName || "tidigare repo"}. ` : "";
    $("decision-policy").textContent = policy ? `${change}${policy}.` : change;
    $("decision-policy").className = targetRepositoryError ? "ims-error" : "";
    const created = decision.newRepository;
    if (created) {
      const locales = [created.primaryLocale, created.secondaryLocale].filter(Boolean).join(", ");
      // A preparation that names the pilot lets it be built as well.
      $("decision-policy").textContent = decision.pilotTitle
        ? `Repot ${created.name} (${locales}) skapas och piloten ${decision.pilotTitle} byggs.`
        : `Repot ${created.name} (${locales}) skapas. Skrivning godkänns separat.`;
      $("decision-policy").className = "";
    }
    if (decision.kindChange) {
      $("decision-policy").textContent = "Typen byts. Inget annat ändras.";
      $("decision-policy").className = "";
    }
    if (decision.languages?.length && !decision.primaryLocale && (aboutRepository || decision.purpose === "preparation_review")) {
      $("decision-policy").textContent += ` Språk: ${decision.languages.join(", ")}.`;
    }
    const [approveLabel, approveMeaning] = created && decision.pilotTitle
      ? ["Ja, skapa repot och bygg piloten", "Ja: repot skapas och piloten byggs."]
      : created
        ? ["Ja, skapa repot", "Ja: repot skapas."]
        : decision.purpose === "preparation_review" && decision.pilotTitle
          ? ["Ja, bygg piloten", "Ja: piloten byggs."]
          : APPROVE_TEXT[decision.purpose] || ["Ja, godkänn", ""];
    const options = Array.isArray(decision.options) && decision.options.length >= 2 ? decision.options : [];
    $("yes-no").hidden = options.length > 0;
    $("decision-note-label").textContent = options.length ? "Eller skriv ett eget svar:" : "Om svaret är nej: vad ska göras annorlunda?";
    $("request-changes").textContent = options.length ? "Skicka eget svar" : "Nej, gör så här i stället";
    // Keep keyboard focus across polls while the same choices are displayed.
    const container = $("decision-options");
    const optionsKey = JSON.stringify(options);
    if (renderedOptionsKey !== optionsKey) {
      container.replaceChildren();
      options.forEach((option, index) => {
        const box = document.createElement("div");
        const button = document.createElement("button");
        button.type = "button";
        button.className = index === 0 ? "primary" : "quiet";
        button.textContent = option.label;
        button.onclick = () => chooseOption(index);
        box.append(button);
        if (option.consequence) {
          const note = document.createElement("p");
          note.className = "ims-muted";
          note.textContent = option.consequence;
          box.append(note);
        }
        container.append(box);
      });
      renderedOptionsKey = optionsKey;
    }
    options.forEach((_, index) => {
      const button = container.children[index].children[0];
      button.disabled = run.state !== "waitingForDecision" || (index === 0 && writes && !decision.repositoryId);
    });
    $("approve").textContent = approveLabel;
    $("approve-meaning").textContent = [approveMeaning, "Nej: JAIne följer det du skriver."].filter(Boolean).join(" ");
    $("approve").disabled = run.state !== "waitingForDecision" || (writes && !decision.repositoryId);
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
    li.textContent = "Inga resultat än";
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
    targetRepositoryError = "inget repo valt";
    render(snapshot);
    return;
  }
  targetRepositoryError = "";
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
      throw new Error("Fel källförteckning");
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
  detail.textContent = "Hämtar underlaget …";
  $("debug-card").open = true;
  try {
    const data = await request(`/v1/ims/runs/${encodeURIComponent(requestedRun)}/artifacts/${encodeURIComponent(artifactId)}`);
    if (runId !== requestedRun || data.artifact?.artifactId !== artifactId) return;
    detail.replaceChildren();
    const title = document.createElement("h3");
    title.textContent = `${data.artifact.name} · version ${data.artifact.version}`;
    const sources = document.createElement("p");
    sources.textContent = `Källor: ${data.sourceRefs?.map(sourceName).join(", ") || "inga"}`;
    const content = document.createElement("pre");
    content.textContent = (data.currentSourceCoverage ? "Läget\n" + data.currentSourceCoverage + "\n\n" : "") + fieldText(data.content);
    detail.append(title, sources, content);
  } catch (error) {
    detail.textContent = `Underlaget kunde inte läsas: ${error.message}`;
  }
}

function toast(event) {
  const kind = event.kind === "run.failed" ? "error" : event.kind === "stop.confirmed" ? "info" : "success";
  JAIneFeedback.notify(event.kind === "stop.confirmed"
    ? `Stoppad.${event.data?.unknownWrites ? " Ändringar kontrolleras vid Fortsätt." : ""}`
    : fieldText(event.message).split(/\nKvarstående (?:gransknings)?fynd:\n/)[0] || (kind === "error" ? "Körningen misslyckades" : "Körningen är klar"),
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
      const [summary, ...findingParts] = fieldText(event.message).split(/\nKvarstående (?:gransknings)?fynd:\n/);
      $("completion").hidden = false;
      $("completion-summary").textContent = summary;
      $("completion-findings").replaceChildren();
      if (findingParts.length) {
        const heading = document.createElement("h3");
        heading.textContent = "Kvarstående fynd";
        const list = document.createElement("ul");
        for (const finding of findingParts.join("\n").split(/\n- /)) {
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
    if (event.kind === "step.changed") {
      toolsSinceReport = 0;
    }
    if (event.kind === "tool.started") {
      const tool = fieldText(event.data?.toolName);
      // Reporting a step and loading tools are no work of their own.
      if (tool && tool !== "ims_report_step" && tool !== "ims_activate_tools") {
        working = tool;
        toolsSinceReport += 1;
      }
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
    throw new Error("Körningen har ändrats. Ladda om.");
  }
  await loadEvents(snapshot.eventSeq, -1);
  render(snapshot);
}

async function loadEvents(targetSeq, baseline) {
  do {
    const before = cursor;
    const page = await request(`/v1/ims/runs/${encodeURIComponent(runId)}/events?after=${before}&limit=100`);
    if (page.gap || !Array.isArray(page.events)) throw new Error("Historiken är ofullständig. Ladda om.");
    for (const event of page.events) appendEvents([event], event.seq > baseline);
    if (cursor <= before && cursor < targetSeq) throw new Error("Historiken är ofullständig. Ladda om.");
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
      throw new Error("Ogiltigt svar från JAIne. Ladda om.");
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
      toolsSinceReport = 0;
      working = null;
      legacyModelWait = null;
      $("artifact-detail").replaceChildren();
    }
    if (name === "requestChanges" || name === "approve") $("decision-note").value = "";
    render(next);
    await refresh();
  } catch (error) {
    if (error.status === 409 && error.body?.run) {
      render(error.body.run);
      JAIneFeedback.notify("Körningen har ändrats. Försök igen.", { error: true });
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
    if (!Number.isSafeInteger(response.eventSeq)) throw new Error("Ogiltigt svar från JAIne.");
    pendingMessage = null;
    $("message-text").value = "";
    $("message-status").textContent = `Sparat. Inget godkännande.${["stopped", "waitingForDecision"].includes(run.state) ? " Läses när arbetet fortsätter." : ""}`;
  } catch (error) {
    if (error.status && error.status < 500) pendingMessage = null;
    $("message-status").textContent = `Kom kanske inte fram: ${error.message}${pendingMessage ? ". Skicka igen." : ""}`;
  } finally {
    sendingMessage = false;
    $("message-send").disabled = run?.state === "completed";
    $("message-text").disabled = run?.state === "completed" || pendingMessage !== null;
  }
};

$("stop").onclick = () => command("stop");
$("resume").onclick = () => command("resume");
$("fresh-start").onclick = async () => {
  if (freshBusy || $("fresh-target").hidden) return;
  const name = $("fresh-name").value.trim();
  if (!name) return JAIneFeedback.notify("Ange namnet på det nya repot.", { error: true });
  if (!pendingFresh || pendingFresh.newRepositoryName !== name || pendingFresh.sourceManifestId !== run.sourceManifestId) {
    const { provider, model, reasoningEffort, reasoningByPhase } = run.agent;
    pendingFresh = { projectId, sourceManifestId: run.sourceManifestId, provider, model, reasoningEffort,
      reasoningByPhase, newRepositoryName: name, idempotencyKey: crypto.randomUUID() };
  }
  freshBusy = true;
  $("fresh-start").disabled = $("fresh-name").disabled = true;
  try {
    const created = await request("/v1/ims/runs", { method: "POST", body: JSON.stringify(pendingFresh) });
    if (!created.runId || created.newRepositoryName !== name) throw new Error("Repot kunde inte sparas");
    params.set("runId", created.runId);
    location.href = location.pathname + "?" + params + "#" + encodeURIComponent(token);
  } catch (error) {
    if (error.status && error.status < 500) pendingFresh = null;
    freshBusy = false;
    $("fresh-start").disabled = $("fresh-name").disabled = false;
    JAIneFeedback.notify(error.message, { error: true });
  }
};
$("fork").onclick = () => {
  const checkpoint = run?.lastCheckpoint;
  if (!checkpoint) return;
  command("forkFromCheckpoint", { checkpointId: checkpoint.checkpointId || checkpoint.id });
};
// The first option is the one the permissions asked for belong to; any other is answered as
// "do this instead".
async function chooseOption(index) {
  const snapshot = run;
  const option = snapshot?.pendingDecision?.options?.[index];
  if (!option) return;
  if (index === 0) {
    await loadDecisionRepository(snapshot, true);
    if (run?.revision !== snapshot.revision) return;
    await command("approve", { decisionId: snapshot.pendingDecision.decisionId, repositoryId: snapshot.pendingDecision.repositoryId });
    return;
  }
  await command("requestChanges", { decisionId: snapshot.pendingDecision.decisionId, note: `Jag väljer: ${option.label}.${option.consequence ? ` ${option.consequence}` : ""}` });
}
$("approve").onclick = async () => {
  if ($("approve").disabled || !run?.pendingDecision) return;
  const snapshot = run;
  await loadDecisionRepository(snapshot, true);
  if (run?.revision !== snapshot.revision || $("approve").disabled) return;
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
    fillLevels($(`run-reasoning-${phase}`), levels, `Som i övrigt (${levelName(agent.reasoningEffort || "standard")})`, chosen[phase]);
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
    if (!Array.isArray(data.models) || !data.models.length) throw new Error("Inga AI-modeller hittades.");
    for (const model of data.models) {
      const option = document.createElement("option");
      option.value = model.id;
      option.textContent = model.name;
      $("model").append(option);
    }
    $("model").disabled = false;
    models = data.models;
    showReasoning();
    $("model-status").textContent = `${data.models.length} ${data.models.length === 1 ? "AI-modell" : "AI-modeller"}.${provider === "codex" ? " Codex kan vara osäkert med IMS." : ""}`;
  } catch (error) {
    if (generation !== modelLoad) return;
    $("model-status").textContent = `${error.message} Logga in vid behov.`;
  }
}
$("provider").onchange = loadModels;
async function loadProviders() {
  const data = await request("/v1/providers");
  if (!Array.isArray(data.providers)) throw new Error("Ogiltigt svar från JAIne.");
  const available = data.providers.filter(provider =>
    provider.enabled && ["ollama", "copilot-2c8-grounded", "codex"].includes(provider.id));
  if (!available.length) throw new Error("Ingen aktiv leverantör");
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
    JAIneFeedback.notify("Välj källmapp och AI-modell.", { error: true }); return;
  }
  $("create").disabled = true;
  try {
    if (!pendingCreate) {
      const manifest = await request("/v1/ims/source-manifests", {
        method: "POST", body: JSON.stringify({ projectId, selectionToken }),
      });
      pendingCreate = { projectId, sourceManifestId: manifest.manifestId,
        provider: $("provider").value, model: $("model").value, idempotencyKey: crypto.randomUUID() };
      const name = $("new-repository-name").value.trim();
      if (name) pendingCreate.newRepositoryName = name;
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
  showError(new Error("Ofullständig länk"));
} else if (runId) {
  poll();
} else {
  $("start").hidden = false;
  $("state").textContent = "Nytt uppdrag";
  $("connection").textContent = "Välj källmapp för en ny körning.";
  loadProviders().catch(showError);
  async function loadRuns(before = "") {
    const suffix = before ? "&before=" + encodeURIComponent(before) : "";
    const data = await request("/v1/ims/runs?projectId=" + encodeURIComponent(projectId) + "&limit=25" + suffix);
    if (!Array.isArray(data.runs)) throw new Error("Ogiltig körningslista");
    if (!data.runs.length) return;
    if (!before) {
      const heading = document.createElement("h3");
      heading.textContent = "Tidigare körningar";
      $("previous-runs").append(heading);
    }
    for (const previous of data.runs) {
      const link = document.createElement("a");
      link.href = `/simple/ims-run?projectId=${encodeURIComponent(projectId)}&runId=${encodeURIComponent(previous.runId)}${params.get("ims") === "run" ? "&ims=run" : ""}#${encodeURIComponent(token)}`;
      link.textContent = `${previous.step || "Körning"} · ${previous.state || "okänd status"}`;
      const line = document.createElement("p");
      line.append(link);
      $("previous-runs").append(line);
    }
    if (data.next) {
      const more = document.createElement("button");
      more.textContent = "Visa fler körningar";
      more.onclick = async () => {
        more.disabled = true;
        try { await loadRuns(data.next); more.remove(); }
        catch (error) { more.disabled = false; showError(error); }
      };
      $("previous-runs").append(more);
    }
  }
  loadRuns().catch(showError);
}
