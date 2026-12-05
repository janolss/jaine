const test = require("node:test");
const assert = require("node:assert/strict");
const vm = require("node:vm");
const fs = require("node:fs");
const path = require("node:path");

function g1Design(projectId, runId, pilotArea, plannedAreas, narrative = "Granskad design med processkort, källor och dokument.") {
  return `<!-- IMS-G1-SCOPE\n${JSON.stringify({
    version: 1, projectId, runId, pilotArea, pilotProcess: "Hantera ärende", plannedAreas
  })}\n-->\n${narrative}`;
}

class Element {
  constructor() {
    this.handlers = {};
    this.value = "";
    this.textContent = "";
    this.disabled = false;
    this.hidden = false;
    this.checked = false;
    this.files = [];
    this.dataset = {};
    this.children = [];
    this.selectedOptions = [{ textContent: "Testrepo" }];
    this.className = "";
    this.classList = {
      add: value => { this.className = `${this.className} ${value}`.trim(); },
      remove: value => { this.className = this.className.split(/\s+/).filter(item => item !== value).join(" "); },
      toggle: value => {
        const values = this.className.split(/\s+/).filter(Boolean);
        this.className = values.includes(value)
          ? values.filter(item => item !== value).join(" ")
          : [...values, value].join(" ");
      }
    };
  }
  addEventListener(event, handler) { this.handlers[event] = handler; }
  setAttribute(name, value) { (this.attributes ??= {})[name] = value; }
  getAttribute(name) { return this.attributes?.[name] ?? null; }
  click() { return this.emit("click"); }
  emit(event) {
    const eventObject = { preventDefault() {}, target: this };
    let result;
    for (let element = this; element; element = element.parentElement) {
      const current = element.handlers[event]?.(eventObject);
      if (element === this) result = current;
    }
    return result;
  }
  append(...items) {
    for (const item of items) item.parentElement = this;
    this.children.push(...items);
  }
  replaceChildren(...items) {
    this.children = items;
    for (const item of items) item.parentElement = this;
  }
  add(item) { this.append(item); }
  scrollIntoView() {}
  focus() {}
  showModal() { this.open = true; }
  close() { this.open = false; }
}

function harness(modelReplies, extraReplies = {}) {
  const ids = ["provider", "login", "login-status", "base-url", "api-key", "writes", "connect",
    "connect-status", "repository", "model", "start", "session-status", "message",
    "send", "chat-form", "chat-status", "conversation", "models-status", "retry-models",
    "model-details", "model-details-container", "stop",
    "session-approval", "revoke-approval", "reasoning", "reasoning-container", "provider-choices",
    "chat-progress", "chat-draft", "save-chats", "saved-status", "saved-chats", "delete-chats", "setup", "setup-notes",
    "session-summary", "connect-hint", "settings", "settings-open", "settings-close",
    "sidebar", "sidebar-toggle", "new-chat", "copy-address", "copy-token", "copy-status",
    "save-settings", "forget-settings", "project-new", "project-nav", "project-library",
    "library-title", "library-new", "project-list-status", "project-cards", "project-empty",
    "empty-new", "project-workspace", "workspace-back", "page-title", "project-status",
    "project-title", "project-description", "run-status", "rerun-open", "workflow-stepper",
    "step-kicker", "step-title", "step-purpose", "step-owner", "step-write-policy",
    "step-instructions", "plan-import-form", "folder-path", "folder-browse", "plan-file", "plan-support-files",
    "plan-import-status", "plan-import-submit", "g0-form", "g0-plan-reviewed", "g0-state",
    "g0-target-repository", "g0-target-repository-reviewed", "g0-submit",
    "g1-form", "g1-design", "g1-pilot-area", "g1-pilot-process", "g1-planned-areas", "g1-process-register", "g1-auto-start", "g1-auto-stop", "g1-auto-status", "g1-auto-setup", "g1-specialist-reviewed", "g1-submit",
    "q4-process-register", "q4-process-register-retry",
    "handoff-form", "handoff-contract", "handoff-contract-problems", "handoff-summary", "handoff-contract-reviewed",
    "handoff-target-repository", "handoff-repository-status", "handoff-autofill-status", "handoff-confirmations", "handoff-create-box", "handoff-new-repository-name", "handoff-primary-locale", "handoff-secondary-locale", "handoff-root-details", "handoff-suggestion-note", "handoff-languages-summary", "handoff-retry-repositories",
    "handoff-repository-confirmed", "handoff-empty-confirmed", "handoff-language-ids",
    "handoff-root-key", "handoff-root-value", "handoff-submit",
    "g2-form", "g2-target-summary", "g2-language-ids", "g2-root-key", "g2-root-value",
    "g2-repository-confirmed", "g2-empty-confirmed", "g2-scope-locked", "g2-smoke-symbol",
    "g2-smoke-link-verified", "g2-smoke-create", "g2-smoke-cleanup", "g2-smoke-status", "g2-languages-verified", "g2-fixture-removed", "g2-status",
    "g2-save", "g2-approve", "project-delete", "g2-check-status", "g2-check-run", "g2-check-boxes",
    "handoff-auto-status", "handoff-prepared", "handoff-adjust", "handoff-summary-heading", "g2-auto-start", "g2-auto-status", "g2-setup-summary", "g2-manual",
    "pilot-workflow", "pilot-work-section", "pilot-target-summary", "pilot-saved-area",
    "pilot-design-status", "pilot-design", "pilot-design-retry", "pilot-handoff-status", "pilot-handoff",
    "pilot-handoff-retry", "pilot-area",
    "pilot-detail-ids", "pilot-overview-id", "pilot-model-reviews", "pilot-checks", "pilot-models-reviewed", "pilot-findings-resolved",
    "pilot-breakdowns-linked", "pilot-translations-verified", "pilot-documents-verified",
    "pilot-handoffs-verified", "pilot-save", "pilot-submit-review", "pilot-review-section",
    "pilot-review-summary", "pilot-review-evidence", "pilot-client-reviewed",
    "pilot-source-fidelity-reviewed", "pilot-review-notes", "pilot-reject", "pilot-accept",
    "pilot-correction-section", "pilot-correction-notes", "pilot-corrections-confirmed",
    "pilot-resume", "pilot-status",
    "q4q5-run", "q4q5-auto-status", "q4q5-auto-partial", "q4q5-auto-result", "q4q5-auto-checks", "q4q5-auto-sources",
    "q4q5-auto-steps", "q4q5-auto-problems", "q4q5-auto-approve",
    "delivery-auto", "delivery-auto-status", "consolidation-run", "consolidation-auto-status", "consolidation-auto-partial", "consolidation-auto-result",
    "consolidation-auto-checks", "consolidation-auto-steps", "consolidation-auto-notes", "consolidation-auto-problems",
    "consolidation-auto-approve",
    "l0-run", "l0-auto-status", "l0-auto-partial", "l0-auto-result", "l0-auto-bands", "l0-auto-checks",
    "l0-auto-steps", "l0-auto-problems", "l0-auto-approve",
    "expansion-run", "expansion-auto-status", "expansion-auto-partial", "expansion-auto-result", "expansion-auto-areas",
    "expansion-auto-steps", "expansion-auto-notes", "expansion-auto-problems", "expansion-auto-approve", "expansion-target-summary",
    "expansion-workflow", "expansion-planned-areas", "expansion-save-plan", "expansion-design-retry",
    "expansion-activate-area", "expansion-active-area",
    "expansion-saved-summary", "expansion-area-select", "expansion-disposition",
    "expansion-completed-fields", "expansion-detail-ids", "expansion-overview-id",
    "expansion-checks", "expansion-model-reviews", "expansion-out-of-scope-fields", "expansion-out-of-scope-reason",
    "expansion-save-area", "expansion-status", "expansion-review-summary",
    "expansion-reviewed", "expansion-approve",
    "l0-workflow", "l0-target-summary", "l0-model-id", "l0-checks", "l0-reviewed", "l0-navigation-warnings",
    "l0-save", "l0-approve", "l0-status",
    "consolidation-workflow", "consolidation-target-summary", "consolidation-process-models", "consolidation-checks",
    "consolidation-reviewed", "consolidation-save", "consolidation-approve", "consolidation-status",
    "q4q5-workflow", "q4-section", "q4-checks", "q4-reviewed", "q4-save",
    "q4-approve", "q4-status", "q5-section", "q5-source-ids", "q5-source-links", "q5-source-map",
    "q5-model-evidence-status", "q5-model-evidence-retry", "q5-model-evidence",
    "q5-reviewed", "q5-save", "q5-approve", "q5-status", "q4q5-review-summary", "q4q5-continue",
    "acceptance-workflow", "delivery-correction-section", "delivery-correction-notes",
    "delivery-corrections-confirmed",
    "delivery-work-section", "delivery-target-summary", "delivery-support", "delivery-support-retry",
    "delivery-support-status", "delivery-summary",
    "delivery-human-tasks", "delivery-submit", "delivery-status",
    "delivery-review-section", "delivery-review-evidence", "delivery-business-reviewed",
    "delivery-review-notes", "delivery-reject", "delivery-accept",
    "completed-step", "completed-summary", "completed-evidence", "later-step",
    "later-step-title", "later-step-content", "step-chat", "step-back", "run-baseline",
    "workflow-tool-events", "workflow-tool-events-status", "workflow-tool-event-list",
    "recovery-source", "recovery-load", "recovery-source-events", "recovery-inspection",
    "recovery-notes", "recovery-confirm", "recovery-save", "recovery-status",
    "run-sources", "run-target", "run-count", "run-history", "add-sources-form",
    "additional-kind", "additional-files", "additional-status", "chat-view",
    "project-chat-banner", "chat-project-name", "chat-step-name", "chat-back",
    "project-source-pick", "project-source", "project-create", "project-create-form",
    "project-create-title", "project-name", "project-scope", "project-create-status",
    "project-create-cancel", "project-create-submit", "rerun-dialog", "rerun-form",
    "rerun-source-run", "rerun-plan-source", "rerun-source-list", "rerun-diff",
    "rerun-start-phase", "rerun-source-changes", "rerun-expected", "rerun-current-state",
    "rerun-status", "rerun-cancel", "rerun-submit",
    "debug-log-state", "debug-log-open", "debug-log-clear", "debug-log-text",
    "pilot-auto", "pilot-auto-intro", "pilot-run", "pilot-auto-result", "pilot-auto-steps",
    "pilot-auto-checks", "pilot-auto-problems", "pilot-approve", "pilot-reject-notes",
    "pilot-reject-auto", "pilot-manual"];
  const elements = Object.fromEntries(ids.map(id => [id, new Element()]));
  const dynamicElements = {};
  const calls = [];
  const timers = new Map();
  let timerIds = 0;
  const windowHandlers = {};
  // Progress polls that a test can run by hand.
  const intervals = new Map();
  const replies = {
    "/v1/providers": [{ providers: [{id: "copilot-2c8-grounded", enabled: true, requiresLogin: true}] }],
    "/v1/providers/copilot-2c8-grounded/login": [{ status: "not_started" }, { status: "pending" }, { status: "ready" }],
    "/v1/providers/copilot-2c8-grounded/models": modelReplies,
    "/simple/connect": [{ status: "starting" }],
    "/v1/settings": [{ twoC8: {} }],
    "/v1/project-pages?limit=100": [{ projects: [], nextCursor: null }],
    // Page load, then the connect click, then the wait for modelM8.
    "/health": [
      { modelm8ProcessConnected: false, modelm8Process: { state: "awaiting_key" } },
      { modelm8ProcessConnected: false, modelm8Process: { state: "awaiting_key" } },
      { modelm8ProcessConnected: true },
    ],
    "/simple/repositories": [{ repositories: [{ id: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", name: "Testrepo" }] }],
    "/v1/sessions": [{ sessionId: "session", provider: "copilot-2c8-grounded", model: "fixture-model-id" }],
    "/v1/chat": [{ reply: "Klart", error: null }],
    ...extraReplies,
  };
  let uuid = 0;
  const context = {
    document: {
      getElementById: id => elements[id] || dynamicElements[id],
      querySelectorAll: () => Object.entries(elements).map(([id, element]) => {
        if (!element.id) element.id = id;
        return element;
      }),
      createElement: () => {
        const element = new Element();
        Object.defineProperty(element, "id", {
          get() { return this._id || ""; },
          set(value) {
            this._id = value;
            dynamicElements[value] = this;
          }
        });
        return element;
      }
    },
    location: { hash: "#agent-token", pathname: "/simple/" },
    history: { replaceState() {} },
    crypto: { randomUUID: () =>
      `00000000-0000-4000-8000-${String(++uuid).padStart(12, "0")}` },
    TextEncoder,
    TextDecoder,
    Intl,
    URLSearchParams,
    Option: class { constructor(text, value) { this.textContent = text; this.value = value; } },
    // Waits resolve at once; the confirmation expiry only fires when a test calls it.
    setTimeout: (callback, delay) => {
      if (delay >= 60000) { timers.set(++timerIds, callback); return timerIds; }
      return callback();
    },
    clearTimeout: id => timers.delete(id),
    setInterval: callback => { intervals.set(++timerIds, callback); return timerIds; },
    clearInterval: id => intervals.delete(id),
    window: { addEventListener: (event, handler) => { windowHandlers[event] = handler; } },
    fetch: async (url, options) => {
      calls.push({ url, options });
      let reply = await extraReplies.__fetch?.(url, options, calls);
      if (reply === undefined && /\/tool-events$/.test(url)) reply = { events: [] };
      if (reply === undefined) {
        const queue = replies[url];
        if (!queue?.length) throw new Error(`Unexpected request: ${url}`);
        reply = await queue.shift();
      }
      const ok = !reply.error && !(typeof reply.status === "number" && reply.status >= 400);
      return { ok, status: reply.status || (ok ? 200 : 500), json: async () => reply };
    },
  };
  vm.runInNewContext(fs.readFileSync(path.join(__dirname, "simple.js"), "utf8"), context);
  return { elements, calls, context, timers, windowHandlers, intervals,
    dynamicElements,
    ready: new Promise(resolve => setImmediate(resolve)) };
}

test("write and delete access is off until the user selects it", () => {
  const html = fs.readFileSync(path.join(__dirname, "simple.html"), "utf8");
  const [writes] = html.match(/<input[^>]*id="writes"[^>]*>/);
  assert.doesNotMatch(writes, /\schecked\b/);
});

test("run-bound modelM8 results render as text in the guided stage", async () => {
  const { elements, context, ready } = harness([]);
  await ready;
  vm.runInNewContext(`
    workflowToolEventsRunId = "run";
    workflowToolEvents = [{
      phase: "pilot",
      tool: "apply_model_proposal",
      outcome: "succeeded",
      recordedAtMs: 1,
      storageOrigin: "legacy",
      requestedModelId: "11111111-1111-4111-8111-111111111111",
      result: "<b>model-id</b>",
      resultOmitted: null
    }];
    renderWorkflowToolEventsPanel(5, { id: "run" });
  `, context);
  assert.equal(elements["workflow-tool-events"].hidden, false);
  assert.match(elements["workflow-tool-events-status"].textContent, /1 resultat för Pilot/);
  const [details] = elements["workflow-tool-event-list"].children;
  assert.match(details.children[0].textContent, /begärt modell-ID: 11111111/);
  assert.match(details.children[0].textContent, /äldre logg, ursprung ej verifierat/);
  assert.equal(details.children[1].textContent, "<b>model-id</b>");
});

test("tool events cannot leak between projects with the same run ID", async () => {
  let resolveFirst;
  const delayed = new Promise(resolve => { resolveFirst = resolve; });
  const { elements, context, ready } = harness([], {
    __fetch: async url => {
      if (url === "/v1/projects/first/ims/runs/run/tool-events") return delayed;
      if (url === "/v1/projects/second/ims/runs/run/tool-events") return {
        events: [{ phase: "pilot", tool: "second_tool", outcome: "succeeded", result: "second", recordedAtMs: 1 }]
      };
      return undefined;
    }
  });
  await ready;
  vm.runInNewContext(`
    activeRun = { id: "run", projectId: "first", phase: "pilot", status: "in_progress" };
    void loadWorkflowToolEvents(activeRun);
    activeRun = { id: "run", projectId: "second", phase: "pilot", status: "in_progress" };
    void loadWorkflowToolEvents(activeRun);
  `, context);
  await settled();
  resolveFirst({ events: [{ phase: "pilot", tool: "first_tool", outcome: "succeeded", result: "first", recordedAtMs: 1 }] });
  await settled();
  assert.match(elements["workflow-tool-event-list"].children[0].children[0].textContent, /second_tool/);
});

test("returning to a run reloads tool events discarded while away", async () => {
  let resolveFirst;
  const delayed = new Promise(resolve => { resolveFirst = resolve; });
  let calls = 0;
  const { context, ready } = harness([], {
    __fetch: async url => {
      if (url === "/v1/projects/project/ims/runs/run/tool-events") {
        calls += 1;
        return calls === 1 ? delayed : { events: [{ tool: "fresh", phase: "pilot" }] };
      }
      return undefined;
    }
  });
  await ready;
  vm.runInNewContext(`
    activeRun = { id: "run", projectId: "project", phase: "pilot", status: "in_progress" };
    void loadWorkflowToolEvents(activeRun);
    activeRun = null;
  `, context);
  resolveFirst({ events: [{ tool: "stale", phase: "pilot" }] });
  await settled();
  vm.runInNewContext(`
    activeRun = { id: "run", projectId: "project", phase: "pilot", status: "in_progress" };
    void loadWorkflowToolEvents(activeRun);
  `, context);
  await settled();
  assert.equal(calls, 2);
  assert.equal(vm.runInNewContext("workflowToolEvents[0].tool", context), "fresh");
});

test("recovery requires reviewed source and explicit decision linked to inspection", async () => {
  let stale = true;
  const { elements, context, calls, ready } = harness([], {
    __fetch: async (url, options) => {
      if (url === "/v1/projects/project/ims/runs/old") {
        return { id: "old", revision: 3, targetRepositoryId: "repo" };
      }
      if (url === "/v1/projects/project/ims/runs/old/tool-events") {
        return { unresolvedWrites: true, writeSnapshot: "digest", events: [{ tool: "update_titles" }] };
      }
      if (url === "/v1/projects/project/ims/runs/current/recovery-decisions" && options.method === "POST") {
        if (stale) return { status: 409, error: "stale" };
        return { eventId: "decision" };
      }
      return undefined;
    }
  });
  await ready;
  vm.runInNewContext(`
    activeRun = { id: "current", projectId: "project", revision: 7, phase: "g2",
      status: "in_progress", targetRepositoryId: "repo" };
    projectRuns = [
      { id: "current", targetRepositoryId: "repo" },
      { id: "old", targetRepositoryId: "repo", createdAtMs: 1 }
    ];
    workflowToolEventsRunId = "current";
    workflowToolEventsProjectId = "project";
    workflowToolEvents = [{ eventId: "inspection", tool: "get_repository", phase: "g2",
      outcome: "succeeded", result: "repository", storageOrigin: "server", recordedAtMs: 1 }];
    renderWorkflowToolEventsPanel(currentStageIndex(), activeRun);
  `, context);
  elements["recovery-source"].value = "old";
  await elements["recovery-load"].emit("click");
  assert.match(elements["recovery-source-events"].textContent, /update_titles/);
  elements["recovery-inspection"].value = "inspection";
  elements["recovery-notes"].value = "Jag har granskat ändringen.";
  await elements["recovery-save"].emit("click");
  assert.equal(calls.some(call => call.url.endsWith("/recovery-decisions")), false);
  elements["recovery-confirm"].checked = true;
  await elements["recovery-save"].emit("click");
  assert.match(elements["recovery-status"].textContent, /kunde inte sparas/);
  assert.equal(elements["recovery-confirm"].checked, false);
  stale = false;
  await elements["recovery-save"].emit("click");
  assert.equal(calls.filter(item => item.url.endsWith("/recovery-decisions")).length, 1);
  await elements["recovery-load"].emit("click");
  elements["recovery-confirm"].checked = true;
  await elements["recovery-save"].emit("click");
  const call = calls.filter(item => item.url.endsWith("/recovery-decisions")).at(-1);
  const body = JSON.parse(call.options.body);
  assert.equal(body.expectedRevision, 7);
  assert.equal(body.sourceRevision, 3);
  assert.equal(body.sourceWriteSnapshot, "digest");
  assert.equal(body.inspectionEventId, "inspection");
  assert.equal(body.confirmed, true);
  assert.match(elements["recovery-status"].textContent, /beslutet är sparat/);
});

test("recovery clears stale data on run changes and ignores delayed source responses", async () => {
  let resolveSource;
  const delayed = new Promise(resolve => { resolveSource = resolve; });
  const { elements, context, ready } = harness([], {
    __fetch: async url => {
      if (url.endsWith("/runs/old")) return delayed;
      if (url.endsWith("/runs/old/tool-events")) {
        return { unresolvedWrites: true, writeSnapshot: "digest", events: [{ tool: "update_titles" }] };
      }
      return undefined;
    }
  });
  await ready;
  vm.runInNewContext(`
    activeRun = { id: "current", projectId: "project", revision: 1, phase: "g2",
      status: "in_progress", targetRepositoryId: "repo" };
    projectRuns = [{ id: "old", targetRepositoryId: "repo" }];
    workflowToolEventsRunId = "current";
    workflowToolEventsProjectId = "project";
    renderWorkflowToolEventsPanel(currentStageIndex(), activeRun);
  `, context);
  elements["recovery-source"].value = "old";
  elements["recovery-notes"].value = "Tidigare anteckning";
  elements["recovery-confirm"].checked = true;
  const loading = elements["recovery-load"].emit("click");
  vm.runInNewContext(`
    activeRun = { id: "other", projectId: "project", revision: 1, phase: "g2",
      status: "in_progress", targetRepositoryId: "repo" };
    renderWorkflowToolEventsPanel(currentStageIndex(), activeRun);
  `, context);
  resolveSource({ id: "old", revision: 3, targetRepositoryId: "repo" });
  await loading;
  assert.equal(elements["recovery-source-events"].textContent, "");
  assert.equal(elements["recovery-notes"].value, "");
  assert.equal(elements["recovery-confirm"].checked, false);
  assert.equal(elements["recovery-status"].textContent, "");
});

test("unfinished writes warn until a matching successful result is recorded", async () => {
  const { elements, context, ready } = harness([]);
  await ready;
  vm.runInNewContext(`
    workflowToolEventsRunId = "run";
    workflowToolEvents = [{
      phase: "g2", tool: "link_document", outcome: "unknown", recordedAtMs: 1,
      storageOrigin: "server", operationId: "operation", approvalId: "approval",
      eventKind: "started", result: "pending"
    }];
    renderWorkflowToolEventsPanel(5, { id: "run" });
  `, context);
  assert.match(elements["workflow-tool-events-status"].textContent, /okänt utfall/);
  vm.runInNewContext(`
    workflowToolEvents.push({
      phase: "g2", tool: "link_document", outcome: "succeeded", recordedAtMs: 2,
      storageOrigin: "legacy", operationId: "operation", approvalId: "approval",
      eventKind: "finished", result: "done"
    });
    renderWorkflowToolEventsPanel(5, { id: "run" });
  `, context);
  assert.match(elements["workflow-tool-events-status"].textContent, /okänt utfall/);
  vm.runInNewContext(`
    workflowToolEvents[1].storageOrigin = "server";
    renderWorkflowToolEventsPanel(5, { id: "run" });
  `, context);
  assert.doesNotMatch(elements["workflow-tool-events-status"].textContent, /okänt utfall/);
});

test("pilot shows created models separately from verified readbacks", async () => {
  const { elements, context, ready } = harness([]);
  await ready;
  vm.runInNewContext(`
    workflowToolEventsRunId = "run";
    workflowToolEvents = [];
    workflowWritesUnresolved = true;
    workflowCreatedModels = [{
      phase: "pilot", modelId: "11111111-1111-4111-8111-111111111111", verified: false
    }];
    renderWorkflowToolEventsPanel(5, { id: "run" });
  `, context);
  assert.match(elements["workflow-tool-events-status"].textContent, /skapad men ännu inte verifierad/);
  assert.match(elements["workflow-tool-events-status"].textContent, /get_process_overview/);
  vm.runInNewContext(`
    workflowCreatedModels[0].verified = true;
    workflowWritesUnresolved = false;
    renderWorkflowToolEventsPanel(5, { id: "run" });
  `, context);
  assert.match(elements["workflow-tool-events-status"].textContent, /skapad och läst tillbaka/);
  assert.doesNotMatch(elements["workflow-tool-events-status"].textContent, /ännu inte verifierad/);
});

test("pilot design uses the run's revision and reports read errors with retry", async () => {
  const designUrl = "/v1/projects/project/artifacts/G1-DESIGN.md/revisions/approved-revision";
  const { elements, context, calls, ready } = harness([], {
    [designUrl]: [
      { status: 404, error: "Revision saknas" },
      { text: g1Design("project", "run", "Order", ["Order"], "<b>Processkort för piloten med granskade källor</b>") }
    ]
  });
  await ready;
  vm.runInNewContext(`
    activeRun = {
      id: "run", projectId: "project", phase: "pilot",
      targetRepositoryId: "repo", pilotEvidence: { pilotArea: "Order" },
      decisions: [{ gate: "g1", actor: "business_specialist", outcome: "accepted", artifactRevision: "approved-revision" }],
      gateEvidence: [{ gate: "g1", artifactName: "G1-DESIGN.md", artifactRevision: "approved-revision" }]
    };
    void loadPilotDesign(activeRun);
  `, context);
  await settled();
  assert.match(elements["pilot-design-status"].textContent, /Revision saknas/);
  assert.equal(elements["pilot-design-retry"].hidden, false);
  elements["pilot-design-retry"].emit("click");
  await settled();
  assert.equal(elements["pilot-design"].textContent, "<b>Processkort för piloten med granskade källor</b>");
  assert.equal(elements["pilot-area"].value, "Order");
  assert.match(elements["pilot-design-status"].textContent, /Godkänd G1-designrevision: approved-revision/);
  assert.equal(elements["pilot-design-retry"].hidden, true);
  assert.equal(calls.filter(call => call.url === designUrl).length, 2);
});

test("a delayed pilot design response cannot overwrite another run", async () => {
  let resolveFirst;
  const first = new Promise(resolve => { resolveFirst = resolve; });
  const { elements, context, ready } = harness([], {
    __fetch: async url => {
      if (url.endsWith("/revisions/first")) return first;
      if (url.endsWith("/revisions/second")) return { text: g1Design("project", "second-run", "Order", ["Order"], "Andra körningens design med granskade källor och processkort") };
      return undefined;
    }
  });
  await ready;
  vm.runInNewContext(`
    const makePilot = (id, revision) => ({
      id, projectId: "project", phase: "pilot",
      decisions: [{ gate: "g1", actor: "business_specialist", outcome: "accepted", artifactRevision: revision }],
      gateEvidence: [{ gate: "g1", artifactName: "G1-DESIGN.md", artifactRevision: revision }]
    });
    activeRun = makePilot("first-run", "first");
    void loadPilotDesign(activeRun);
    pilotDesignLoadGeneration += 1;
    activeRun = makePilot("second-run", "second");
    void loadPilotDesign(activeRun);
  `, context);
  await settled();
  resolveFirst({ text: g1Design("project", "first-run", "Order", ["Order"]) });
  await settled();
  assert.equal(elements["pilot-design"].textContent, "Andra körningens design med granskade källor och processkort");
  assert.match(elements["pilot-design-status"].textContent, /second/);
});

test("pilot reads only the pinned handoff and retries a mismatched revision", async () => {
  let mismatch = true;
  const { elements, context, ready } = harness([], {
    __fetch: async url => {
      if (url.endsWith("/artifacts/HANDOFF-source.json/revisions/handoff-rev")) {
        return { text: JSON.stringify({
          version: 2, projectId: "project", runId: "source", targetRepositoryId: "repo",
          g1DesignRevision: mismatch ? "wrong" : "design-rev",
          handoffContract: "Objektet skickas från producent till konsument.", reviewed: true
        }) };
      }
      return undefined;
    }
  });
  await ready;
  vm.runInNewContext(`
    activeRun = { id: "fork", projectId: "project", phase: "pilot", status: "in_progress",
      targetRepositoryId: "repo", inheritedRunIds: ["source"], gateEvidence: [
        { gate: "g1", artifactName: "G1-DESIGN.md", artifactRevision: "design-rev" },
        { gate: "handoff", artifactName: "HANDOFF-source.json", artifactRevision: "handoff-rev" }
      ] };
    void loadPilotHandoff(activeRun);
  `, context);
  await settled();
  assert.match(elements["pilot-handoff-status"].textContent, /matchar inte/);
  assert.equal(elements["pilot-handoff-retry"].hidden, false);
  mismatch = false;
  await elements["pilot-handoff-retry"].emit("click");
  await settled();
  assert.match(elements["pilot-handoff"].textContent, /producent till konsument/);
  assert.match(elements["pilot-handoff-status"].textContent, /handoff-rev/);
});

test("pilot prompt marks a long handoff as truncated and does not claim other sources were read", async () => {
  const { context, ready } = harness([]);
  await ready;
  const prompt = vm.runInNewContext(`
    activeProject = { id: "project", definition: { name: "Projekt" } };
    activeRun = { id: "run", projectId: "project", plan: { sourceId: "plan" },
      sourceBaseline: [{ sourceId: "source" }], targetRepositoryId: "repo", gateEvidence: [
        { gate: "handoff", artifactRevision: "rev" }
      ] };
    pilotHandoff = { handoffContract: "ö".repeat(2000) };
    pilotHandoffKey = "project/run/rev";
    stepPrompt(workflowStages.find(stage => stage.id === "pilot"));
  `, context);
  assert.match(prompt, /Avkortat/);
  assert.match(prompt, /Anta inte att du har läst övriga källor/);
  assert.ok(prompt.length < 8000);
});

test("expansion retries an unavailable approved design without using another run's scope", async () => {
  let resolveFirst;
  const first = new Promise(resolve => { resolveFirst = resolve; });
  let secondFails = true;
  const { elements, context, ready } = harness([], {
    __fetch: async url => {
      if (url.endsWith("/revisions/first")) return first;
      if (url.endsWith("/revisions/second")) {
        return secondFails ? { status: 503, error: "Design unavailable" }
          : { text: g1Design("project", "second-run", "Support", ["Support", "Quality"]) };
      }
      return undefined;
    }
  });
  await ready;
  vm.runInNewContext(`
    const makeExpansion = (id, revision) => ({
      id, projectId: "project", phase: "expansion", status: "in_progress", generatedModels: [],
      decisions: [{ gate: "g1", actor: "business_specialist", outcome: "accepted", artifactRevision: revision }],
      gateEvidence: [{ gate: "g1", artifactName: "G1-DESIGN.md", artifactRevision: revision }]
    });
    activeRun = makeExpansion("first-run", "first");
    void loadExpansionDesign(activeRun);
    activeRun = makeExpansion("second-run", "second");
    void loadExpansionDesign(activeRun);
  `, context);
  await settled();
  resolveFirst({ text: g1Design("project", "first-run", "Order", ["Order"]) });
  await settled();
  assert.equal(elements["expansion-planned-areas"].value, "");
  assert.match(elements["expansion-status"].textContent, /Design unavailable/);
  assert.equal(elements["expansion-design-retry"].hidden, false);
  secondFails = false;
  await elements["expansion-design-retry"].emit("click");
  await settled();
  assert.equal(elements["expansion-planned-areas"].value, "Support\nQuality");
});

test("a project chat binds its run and phase and is reset at a new step", async () => {
  const { elements, context, calls, ready } = harness([], {
    "/v1/session/project": [{ sessionId: "session", projectId: "project" }]
  });
  await ready;
  elements.repository.value = "repo";
  elements.provider.value = "copilot-2c8-grounded";
  elements.model.value = "fixture-model-id";
  vm.runInNewContext(`
    activeProject = { id: "project", definition: { name: "Projekt" } };
    activeRun = { id: "run", phase: "g1", status: "in_progress", plan: { sourceId: "locked-plan" } };
    sourceEntries = [
      { sourceId: "new-plan", name: "new.md", kind: "plan" },
      { sourceId: "locked-plan", name: "locked.md", kind: "plan" }
    ];
    projectRuns = [{ id: "run" }];
  `, context);
  assert.equal(await vm.runInNewContext("startChat()", context), true);
  const binding = calls.find(call => call.url === "/v1/session/project");
  assert.deepEqual(JSON.parse(binding.options.body), {
    sessionId: "session", projectId: "project", runId: "run", phase: "g1"
  });
  vm.runInNewContext('activeRun.phase = "handoff"; focusedStage = 3;', context);
  await elements["step-chat"].emit("click");
  assert.equal(vm.runInNewContext("session", context), null);
  assert.equal(elements["project-source"].value, "locked-plan");
  assert.equal(elements["project-source"].children.some(option => option.value === "new-plan"), false);
});

test("the IMS journey records G0/G1 decisions and recovers from a stale revision", async () => {
  const projectId = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
  const artifactRevision = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
  const sourceRows = new Map();
  let project = null;
  let run = null;
  let sourceIndex = null;
  let stateArtifact = null;
  let designArtifact = null;
  let handoffArtifact = null;
  let g2Artifact = null;
  let g2RevisionCount = 0;
  let pilotArtifact = null;
  let pilotRevisionCount = 0;
  let rejectNextPatch = true;
  const missing = () => ({ status: 404, error: "Artifact not found" });
  const { elements, dynamicElements, calls, ready } = harness([], {
    "/simple/repositories": [
      { repositories: [{ id: "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee", name: "Kundservice IMS" }] },
      { repositories: [{ id: "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee", name: "Kundservice IMS" }] }
    ],
    __fetch: async (url, options) => {
      const method = options.method || "GET";
      if (run && url === `/v1/projects/${projectId}/ims/runs/${run.id}/tool-events`) {
        const reviews = ["33333333-3333-4333-8333-333333333333", "44444444-4444-4444-8444-444444444444",
          "55555555-5555-4555-8555-555555555555"].map((id, index) => ({
          eventId: `aaaaaaaa-0000-4000-8000-${String(index + 1).padStart(12, "0")}`,
          phase: "pilot", tool: "review_process_model", requestedModelId: id,
          storageOrigin: "server", outcome: "succeeded", result: "Reviewed"
        }));
        const breakdowns = reviews.slice(0, 2).map((review, index) => ({
          ...review, eventId: `bbbbbbbb-0000-4000-8000-${String(index + 1).padStart(12, "0")}`,
          tool: "get_breakdowns", outcome: index === 1 ? "failed" : "succeeded"
        }));
        const checks = ["verify_handoffs", "verify_document_links", "list_untranslated_symbols"].map((tool, index) => ({
          eventId: `cccccccc-0000-4000-8000-${String(index + 1).padStart(12, "0")}`,
          phase: "pilot", tool, requestedLanguageId: tool === "list_untranslated_symbols"
            ? "11111111-1111-4111-8111-111111111111" : null,
          checkScopeComplete: true, storageOrigin: "server", outcome: "succeeded", result: "Reviewed"
        }));
        return { events: [...reviews, ...breakdowns, ...checks], createdModels: [] };
      }
      if (url === "/v1/projects" && method === "POST") {
        project = { version: 1, id: projectId, definition: JSON.parse(options.body) };
        return project;
      }
      if (url === "/v1/project-pages?limit=100") {
        return { projects: project ? [project] : [], nextCursor: null };
      }
      const sourceMatch = url.match(new RegExp(`/v1/projects/${projectId}/sources/([^/?]+)$`));
      if (sourceMatch && method === "PUT") {
        const sourceId = decodeURIComponent(sourceMatch[1]);
        const row = {
          version: 1, project_id: projectId, source_id: sourceId,
          sha256: "c".repeat(64), text: options.body
        };
        sourceRows.set(sourceId, row);
        return row;
      }
      if (url === `/v1/projects/${projectId}/sources?limit=100`) {
        return { sources: [...sourceRows.keys()], next_cursor: null };
      }
      if (url === `/v1/projects/${projectId}/artifacts/IMS-SOURCE-INDEX.json`) {
        if (method === "GET") return sourceIndex || missing();
        const update = JSON.parse(options.body);
        sourceIndex = {
          version: 2, project_id: projectId, name: "IMS-SOURCE-INDEX.json",
          revision: artifactRevision, text: update.text
        };
        return sourceIndex;
      }
      if (url === `/v1/projects/${projectId}/ims/runs?limit=100`) {
        return { runs: run ? [{
          id: run.id, projectId, revision: run.revision, createdAtMs: run.createdAtMs,
          phase: run.phase, status: run.status, baselineSha256: run.baselineSha256
        }] : [], nextCursor: null };
      }
      if (url === `/v1/projects/${projectId}/ims/runs` && method === "POST") {
        const body = JSON.parse(options.body);
        run = {
          version: 1, revision: 1, id: body.runId, projectId, createdAtMs: 1,
          plan: { sourceId: body.planSourceId, sha256: sourceRows.get(body.planSourceId).sha256 },
          sourceBaseline: body.sourceIds.map(sourceId => ({
            sourceId, sha256: sourceRows.get(sourceId).sha256
          })),
          baselineSha256: "d".repeat(64), targetRepositoryId: null,
          phase: "g0", status: "in_progress", gateEvidence: [], decisions: [],
          generatedModels: []
        };
        return run;
      }
      if (url === `/v1/projects/${projectId}/artifacts/STATE.md`) {
        if (method === "GET") return stateArtifact || missing();
        const update = JSON.parse(options.body);
        stateArtifact = {
          version: 2, project_id: projectId, name: "STATE.md",
          revision: artifactRevision, text: update.text
        };
        return stateArtifact;
      }
      if (url === `/v1/projects/${projectId}/ims/runs/${run?.id}`) {
        if (method === "GET") return run;
        if (method === "PATCH") {
          if (rejectNextPatch) {
            rejectNextPatch = false;
            return { status: 409, error: "Revision conflict" };
          }
          const update = JSON.parse(options.body);
          run = { ...run, ...update, revision: run.revision + 1 };
          return run;
        }
      }
      if (url === `/v1/projects/${projectId}/artifacts/G1-DESIGN.md`) {
        if (method === "GET") return designArtifact || missing();
        const update = JSON.parse(options.body);
        designArtifact = {
          version: 2, project_id: projectId, name: "G1-DESIGN.md",
          revision: artifactRevision, text: update.text
        };
        return designArtifact;
      }
      if (url === `/v1/projects/${projectId}/artifacts/G1-DESIGN.md/revisions/${artifactRevision}`) {
        return designArtifact || missing();
      }
      if (url === `/v1/projects/${projectId}/artifacts/HANDOFF-${run?.id}.json`) {
        if (method === "GET") return handoffArtifact || missing();
        const update = JSON.parse(options.body);
        handoffArtifact = {
          version: 2, project_id: projectId, name: `HANDOFF-${run.id}.json`,
          revision: artifactRevision, text: update.text
        };
        return handoffArtifact;
      }
      if (url === `/v1/projects/${projectId}/artifacts/HANDOFF-${run?.id}.json/revisions/${artifactRevision}`) {
        return handoffArtifact || missing();
      }
      if (url === `/v1/projects/${projectId}/artifacts/G2-REPOSITORY.json`) {
        if (method === "GET") return g2Artifact || missing();
        const update = JSON.parse(options.body);
        g2RevisionCount += 1;
        g2Artifact = {
          version: 2, project_id: projectId, name: "G2-REPOSITORY.json",
          revision: g2RevisionCount === 1
            ? "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee"
            : "ffffffff-ffff-4fff-8fff-ffffffffffff",
          text: update.text
        };
        return g2Artifact;
      }
      if (url === `/v1/projects/${projectId}/artifacts/PILOT-DELIVERY.json`) {
        if (method === "GET") return pilotArtifact || missing();
        const update = JSON.parse(options.body);
        pilotRevisionCount += 1;
        pilotArtifact = {
          version: 2, project_id: projectId, name: "PILOT-DELIVERY.json",
          revision: `11111111-1111-4111-8111-${String(pilotRevisionCount).padStart(12, "0")}`,
          text: update.text
        };
        return pilotArtifact;
      }
      const g2RevisionMatch = url.match(
        new RegExp(`/v1/projects/${projectId}/artifacts/G2-REPOSITORY.json/revisions/([^/?]+)$`)
      );
      if (g2RevisionMatch) {
        return g2Artifact?.revision === decodeURIComponent(g2RevisionMatch[1]) ? g2Artifact : missing();
      }
      const pilotRevisionMatch = url.match(
        new RegExp(`/v1/projects/${projectId}/artifacts/PILOT-DELIVERY.json/revisions/([^/?]+)$`)
      );
      if (pilotRevisionMatch) {
        return pilotArtifact?.revision === decodeURIComponent(pilotRevisionMatch[1])
          ? pilotArtifact : missing();
      }
      return undefined;
    }
  });
  await ready;
  assert.equal(elements["project-library"].hidden, false);
  assert.equal(elements["chat-view"].hidden, true);

  elements["project-name"].value = "Kundservice";
  elements["project-scope"].value = "Order till leverans";
  await elements["project-create-form"].emit("submit");
  assert.equal(project.definition.name, "Kundservice");
  assert.equal(calls.some(call => call.url === "/v1/sessions"), false);
  const createRequest = calls.find(call => call.url === "/v1/projects");
  assert.match(createRequest.options.headers["Idempotency-Key"], /^[0-9a-f-]{36}$/);
  assert.equal(elements["project-workspace"].hidden, false);
  assert.equal(elements["plan-import-form"].hidden, false);

  const unresolvedPlan = "# IMS-plan\nOrganisation: {{ORG_NAME}}";
  elements["plan-file"].files = [{
    name: "plan-incomplete.md",
    size: new TextEncoder().encode(unresolvedPlan).length,
    arrayBuffer: async () => new TextEncoder().encode(unresolvedPlan).buffer
  }];
  await elements["plan-import-form"].emit("submit");
  assert.match(elements["plan-import-status"].textContent, /\{\{ORG_NAME\}\}/);
  assert.equal(calls.some(call => call.url.includes("/sources/")), false);

  const planText = "# IMS-plan\nMål: skapa en verifierbar processmodell.";
  elements["plan-file"].files = [{
    name: "plan.md",
    size: new TextEncoder().encode(planText).length,
    arrayBuffer: async () => new TextEncoder().encode(planText).buffer
  }];
  await elements["plan-import-form"].emit("submit");
  assert.equal(elements["g0-form"].hidden, false);
  assert.equal(elements["run-status"].textContent, "Pågår");
  const sourceUpload = calls.find(call => call.url.includes("/sources/"));
  assert.equal(sourceUpload.options.headers["Content-Type"], "text/plain; charset=utf-8");
  assert.equal(sourceUpload.options.body, planText);
  const runCreate = calls.find(call =>
    call.url.endsWith("/ims/runs") && call.options.method === "POST");
  assert.equal(JSON.parse(runCreate.options.body).planSourceId, run.plan.sourceId);
  assert.equal(elements["run-baseline"].textContent.includes("plan.md"), true);

  await elements["step-chat"].emit("click");
  assert.match(elements.message.value, /Bekräfta mål, omfattning, språk/);
  assert.equal(elements["project-source"].value, run.plan.sourceId);
  elements["workspace-back"].emit("click");

  elements["g0-plan-reviewed"].checked = true;
  elements["g0-state"].value = "Omfattning och mål är bekräftade av konsulten.";
  elements["g0-target-repository"].value = " Kundservice   IMS ";
  await elements["g0-form"].emit("submit");
  assert.match(elements["project-status"].textContent, /målrepositorynamnet är avstämt/);
  assert.equal(calls.some(call =>
    call.url.endsWith("/artifacts/STATE.md") && call.options.method === "PUT"), false);
  elements["g0-target-repository-reviewed"].checked = true;
  await elements["g0-form"].emit("submit");
  assert.match(stateArtifact.text, /Avstämt namn: Kundservice IMS/);
  assert.match(stateArtifact.text, /Åtkomst verifieras i G2/);
  assert.equal(run.phase, "g0");
  assert.match(elements["project-status"].textContent, /grinden är inte markerad som godkänd/);
  await elements["workspace-back"].emit("click");
  await elements["project-cards"].children[0].children[4].emit("click");
  assert.equal(elements["g0-state"].value, "Omfattning och mål är bekräftade av konsulten.");
  assert.equal(elements["g0-target-repository"].value, "Kundservice IMS");
  assert.equal(elements["g0-target-repository-reviewed"].checked, true);
  assert.equal(elements["g0-plan-reviewed"].checked, false);
  elements["g0-plan-reviewed"].checked = true;
  await elements["g0-form"].emit("submit");
  const patch = calls.find(call =>
    call.url.endsWith(`/ims/runs/${run.id}`) && call.options.method === "PATCH");
  const checkpoint = JSON.parse(patch.options.body);
  assert.equal(checkpoint.phase, "g1");
  assert.deepEqual(checkpoint.gateEvidence, [{
    gate: "g0", artifactName: "STATE.md", artifactRevision
  }]);
  assert.equal(checkpoint.decisions[0].actor, "consultant");
  assert.equal(elements["g1-form"].hidden, false);

  elements["g1-design"].value = "Processkort, katalog, källkarta, dokumentrötter och öppna frågor.";
  await elements["g1-form"].emit("submit");
  assert.match(elements["project-status"].textContent, /uttryckliga granskning/);
  assert.equal(calls.some(call =>
    call.url.endsWith("/artifacts/G1-DESIGN.md") && call.options.method === "PUT"), false);
  elements["g1-specialist-reviewed"].checked = true;
  await elements["g1-form"].emit("submit");
  assert.match(elements["project-status"].textContent, /områdesnamn/);
  elements["g1-pilot-area"].value = "Kundorder";
  elements["g1-pilot-process"].value = "Hantera order";
  elements["g1-planned-areas"].value = "Kundorder\nSupport";
  await elements["g1-form"].emit("submit");
  assert.match(elements["project-status"].textContent, /ofullständigt/);
  elements["g1-process-register"].value = "Hantera order | unknown";
  await elements["g1-form"].emit("submit");
  assert.match(elements["project-status"].textContent, /ofullständigt/);
  elements["g1-process-register"].value = `Hantera order | ${run.plan.sourceId}\nHANTERA ORDER | ${run.plan.sourceId}`;
  await elements["g1-form"].emit("submit");
  assert.match(elements["project-status"].textContent, /ofullständigt/);
  elements["g1-process-register"].value = `Hantera order | ${run.plan.sourceId}`;
  await elements["g1-form"].emit("submit");
  const patches = calls.filter(call =>
    call.url.endsWith(`/ims/runs/${run.id}`) && call.options.method === "PATCH");
  const handoff = JSON.parse(patches.at(-1).options.body);
  assert.equal(handoff.phase, "handoff");
  assert.equal(handoff.decisions.at(-1).artifactRevision, designArtifact.revision);
  assert.match(designArtifact.text, /"pilotProcess":"Hantera order"/);
  assert.match(designArtifact.text, /"processRegister":/);
  assert.equal(handoff.gateEvidence[1].artifactName, "G1-DESIGN.md");
  assert.equal(handoff.decisions[1].actor, "business_specialist");
  assert.equal(elements["handoff-form"].hidden, false);

  await settled();
  elements["handoff-contract"].value =
    "Process: Hantera order -> Planera leverans\nLeverabler: Kundorder";
  elements["handoff-contract-reviewed"].checked = true;
  elements["handoff-target-repository"].value = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
  elements["handoff-repository-confirmed"].checked = true;
  elements["handoff-empty-confirmed"].checked = true;
  elements["handoff-root-key"].value = "ims-docs";
  elements["handoff-root-value"].value = "https://example.test/ims/";
  elements["handoff-language-ids"].value =
    "11111111-1111-4111-8111-111111111111\n11111111-1111-4111-8111-111111111111";
  await elements["handoff-form"].emit("submit");
  assert.equal(handoffArtifact, null);
  assert.match(elements["project-status"].textContent, /Välj språken modellerna/);
  elements["handoff-language-ids"].value = "11111111-1111-4111-8111-111111111111";
  await elements["handoff-form"].emit("submit");
  assert.ok(handoffArtifact, elements["project-status"].textContent);
  assert.equal(JSON.parse(handoffArtifact.text).handoffContract,
    elements["handoff-contract"].value);
  assert.equal(JSON.parse(handoffArtifact.text).g1DesignRevision, designArtifact.revision);
  assert.deepEqual(JSON.parse(handoffArtifact.text).contractRows, [{ businessObject: "Kundorder",
    producerProcess: "Hantera order", consumerProcess: "Planera leverans" }]);
  assert.equal(JSON.parse(handoffArtifact.text).version, 3);
  assert.equal(run.gateEvidence.at(-1).gate, "handoff");
  assert.equal(run.phase, "g2");
  assert.equal(run.targetRepositoryId, "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee");
  assert.equal(run.g2Setup.writeScopeRepositoryId, run.targetRepositoryId);
  assert.equal(run.g2Setup.writeScopeLocked, false);
  assert.equal(elements["g2-form"].hidden, false);
  await elements["step-chat"].emit("click");
  assert.equal(elements.repository.value, run.targetRepositoryId);
  assert.equal(elements.repository.disabled, true);
  assert.match(elements.message.value, new RegExp(run.targetRepositoryId));
  await elements["chat-back"].emit("click");
  assert.equal(elements.repository.disabled, false);

  elements["g2-language-ids"].value = "11111111-1111-4111-8111-111111111111";
  elements["g2-root-key"].value = "ims-docs";
  elements["g2-root-value"].value = "https://example.test/ims/";
  elements["g2-repository-confirmed"].checked = true;
  elements["g2-empty-confirmed"].checked = true;
  await elements["g2-form"].emit("submit");
  assert.equal(run.phase, "g2");
  assert.equal(run.g2Setup.documentRootKey, "ims-docs");
  assert.equal(run.gateEvidence.at(-1).gate, "g2");
  assert.equal(run.decisions.length, 2);
  assert.equal(JSON.parse(g2Artifact.text).setup.writeScopeLocked, false);

  elements["g2-scope-locked"].checked = true;
  elements["g2-smoke-symbol"].value = "22222222-2222-4222-8222-222222222222";
  elements["g2-smoke-link-verified"].checked = true;
  elements["g2-languages-verified"].checked = true;
  elements["g2-fixture-removed"].checked = true;
  elements["g2-form"].emit("input");
  assert.equal(elements["g2-approve"].disabled, false);
  await elements["g2-approve"].emit("click");
  assert.equal(run.phase, "pilot");
  assert.equal(run.g2Setup.smokeSymbolId, "22222222-2222-4222-8222-222222222222");
  assert.equal(run.decisions.at(-1).gate, "g2");
  assert.equal(run.decisions.at(-1).actor, "consultant");
  assert.equal(run.gateEvidence.at(-1).artifactRevision, g2Artifact.revision);
  assert.equal(elements["pilot-workflow"].hidden, false);
  assert.equal(elements["pilot-work-section"].hidden, false);
  await settled();
  assert.equal(elements["pilot-design"].textContent, "Processkort, katalog, källkarta, dokumentrötter och öppna frågor.");
  assert.match(elements["pilot-target-summary"].textContent, /Kundservice IMS/);
  assert.doesNotMatch(elements["pilot-target-summary"].textContent, new RegExp(run.targetRepositoryId));
  assert.match(elements["pilot-saved-area"].textContent, /Pilotprocess: Hantera order/);
  assert.equal(elements["later-step"].hidden, true);
  await elements["step-chat"].emit("click");
  assert.match(elements.message.value, new RegExp(run.targetRepositoryId));
  assert.match(elements.message.value, /mänskliga intyg/);
  assert.match(elements.message.value, /stoppa och rapportera felet/);
  await elements["chat-back"].emit("click");

  elements["workspace-back"].emit("click");
  await settled();
  await settled();
  const projectCard = elements["project-cards"].children[0];
  const cardStatus = projectCard.children[3].children[0].textContent;
  assert.equal(cardStatus, "Pilot · Pågår");
  assert.match(projectCard.children[2].textContent, /Granska pilotresultatet/);
  assert.equal(elements["run-target"].textContent,
    "Målrepository: Kundservice IMS");
  await projectCard.children[4].emit("click");
  await settled();

  elements["pilot-area"].value = "Kundorder";
  elements["pilot-detail-ids"].value =
    "33333333-3333-4333-8333-333333333333\n44444444-4444-4444-8444-444444444444";
  elements["pilot-area"].value = "Kund\u0085order";
  elements["pilot-workflow"].emit("input");
  assert.equal(elements["pilot-save"].disabled, true);
  assert.match(elements["pilot-status"].textContent, /kontrolltecken/);
  elements["pilot-area"].value = "Kundorder";
  elements["pilot-workflow"].emit("input");
  assert.equal(elements["pilot-submit-review"].disabled, true);
  elements["pilot-overview-id"].value = "55555555-5555-4555-8555-555555555555";
  for (const id of ["pilot-models-reviewed", "pilot-findings-resolved",
    "pilot-breakdowns-linked", "pilot-translations-verified", "pilot-documents-verified",
    "pilot-handoffs-verified"]) {
    elements[id].checked = true;
  }
  elements["pilot-workflow"].emit("input");
  assert.equal(elements["pilot-submit-review"].disabled, true);
  for (const id of ["33333333-3333-4333-8333-333333333333", "44444444-4444-4444-8444-444444444444",
    "55555555-5555-4555-8555-555555555555"]) {
    dynamicElements[`pilot-review-${id}-passed`].checked = true;
    dynamicElements[`pilot-review-${id}-result`].value = `Reviewed ${id}`;
  }
  for (const id of ["33333333-3333-4333-8333-333333333333", "44444444-4444-4444-8444-444444444444"]) {
    dynamicElements[`pilot-breakdown-${id}-passed`].checked = id.startsWith("3333");
    dynamicElements[`pilot-breakdown-${id}-result`].value = `Breakdown ${id}`;
    if (id.startsWith("4444")) dynamicElements[`pilot-breakdown-${id}-exception`].value = "Manuell uppföljning krävs.";
  }
  for (const field of ["pilot-verify_handoffs", "pilot-verify_document_links",
    "pilot-list_untranslated_symbols-11111111-1111-4111-8111-111111111111"]) {
    dynamicElements[`${field}-passed`].checked = true;
    dynamicElements[`${field}-result`].value = `Reviewed ${field}`;
  }
  elements["pilot-workflow"].emit("input");
  assert.equal(elements["pilot-submit-review"].disabled, false, elements["pilot-status"].textContent);
  elements["pilot-overview-id"].value = "33333333-3333-4333-8333-333333333333";
  elements["pilot-workflow"].emit("input");
  assert.equal(elements["pilot-submit-review"].disabled, true);
  elements["pilot-overview-id"].value = "55555555-5555-4555-8555-555555555555";
  elements["pilot-workflow"].emit("input");
  assert.equal(elements["pilot-submit-review"].disabled, false);
  await elements["pilot-save"].emit("click");
  assert.match(elements["pilot-saved-area"].textContent, /Kundorder/);
  assert.equal(run.status, "in_progress");
  assert.equal(run.pilotEvidence.detailModelIds.length, 2);
  assert.equal(run.gateEvidence.at(-1).artifactName, "PILOT-DELIVERY.json");
  assert.equal(JSON.parse(pilotArtifact.text).evidence.overviewModelId,
    "55555555-5555-4555-8555-555555555555");

  await elements["pilot-submit-review"].emit("click");
  assert.equal(run.status, "waiting_for_user");
  assert.equal(run.decisions.at(-1).actor, "consultant");
  assert.equal(run.decisions.at(-1).artifactRevision, run.gateEvidence.at(-1).artifactRevision);
  assert.equal(run.pilotEvidence.modelBreakdowns[1].check.exception, "Manuell uppföljning krävs.");
  assert.match(elements["pilot-review-evidence"].textContent, /Manuell uppföljning krävs/);
  assert.equal(elements["pilot-review-section"].hidden, false);
  assert.equal(elements["pilot-work-section"].hidden, true);
  assert.equal(elements["step-chat"].hidden, true);
  assert.equal(elements["pilot-reject"].disabled, true);
  elements["pilot-client-reviewed"].checked = true;
  elements["pilot-workflow"].emit("input");
  assert.equal(elements["pilot-reject"].disabled, true);
  elements["pilot-review-notes"].value = "Uppdatera handoff till kundservice.";
  elements["pilot-workflow"].emit("input");
  assert.equal(elements["pilot-reject"].disabled, false);
  await elements["pilot-reject"].emit("click");
  assert.equal(run.status, "needs_correction");
  assert.equal(run.decisions.at(-1).outcome, "rejected");
  assert.equal(elements["pilot-correction-section"].hidden, false);
  assert.equal(elements["pilot-work-section"].hidden, false);
  assert.equal(elements["step-chat"].hidden, true);
  assert.match(elements["pilot-correction-notes"].textContent, /Uppdatera handoff/);
  assert.equal(elements["pilot-resume"].disabled, true);
  elements["pilot-corrections-confirmed"].checked = true;
  elements["pilot-workflow"].emit("change");
  assert.equal(elements["pilot-resume"].disabled, false);
  await elements["pilot-resume"].emit("click");
  assert.equal(run.status, "in_progress");
  assert.equal(run.pilotEvidence.clientReviewed, false);
  assert.equal(run.pilotEvidence.reviewNotes, "");
  assert.equal(elements["pilot-correction-section"].hidden, true);
  assert.equal(elements["step-chat"].hidden, false);

  await elements["pilot-submit-review"].emit("click");
  assert.equal(run.status, "waiting_for_user");
  elements["pilot-client-reviewed"].checked = true;
  elements["pilot-source-fidelity-reviewed"].checked = true;
  elements["pilot-review-notes"].value = "Källtrohet och avvikelser granskade.";
  elements["pilot-workflow"].emit("input");
  assert.equal(elements["pilot-accept"].disabled, false);
  await elements["pilot-accept"].emit("click");
  assert.equal(run.phase, "expansion");
  assert.equal(run.status, "in_progress");
  assert.equal(run.decisions.at(-1).outcome, "accepted");
  elements["workflow-stepper"].children[5].emit("click");
  await settled();
  assert.equal(elements["completed-step"].hidden, false);
  assert.match(elements["completed-evidence"].textContent, /PILOT-DELIVERY|pilotArea/);
});

test("Q4 and Q5 unsaved fields do not cross run or project boundaries", async () => {
  const { elements, dynamicElements, context, ready } = harness([]);
  await ready;
  vm.runInNewContext(`
    activeRun = { projectId: "project-a", id: "run", plan: { sourceId: "source-a" },
      sourceBaseline: [], decisions: [], gateEvidence: [], g2Setup: { languageIds: [] } };
    q4Evidence = null; q5Evidence = null; renderQ4Q5Evidence();
  `, context);
  dynamicElements["q4-get_navigation_tree-result"].value = "unsaved Q4";
  elements["q4-section"].emit("input");
  elements["q5-source-map"].value = "unsaved Q5";
  dynamicElements["q5-link-source-a-note"].value = "unsaved source link";
  elements["q5-section"].emit("input");
  vm.runInNewContext(`
    activeRun = { ...activeRun, projectId: "project-b" };
    renderQ4Q5Evidence();
  `, context);
  assert.equal(dynamicElements["q4-get_navigation_tree-result"].value, "");
  assert.equal(elements["q5-source-map"].value, "");
  assert.equal(dynamicElements["q5-link-source-a-note"].value, "");
});

test("Q4 loads the approved register and uses exact titles in its prompt", async () => {
  const { elements, context, ready } = harness([]);
  await ready;
  await vm.runInNewContext(`
    activeProject = { definition: { name: "Test" } };
    activeRun = { projectId: "project", id: "run", phase: "q4_q5",
      plan: { sourceId: "source" }, sourceBaseline: [], targetRepositoryId: "repo",
      g2Setup: { languageIds: [] }, inheritedRunIds: [],
      gateEvidence: [{ gate: "g1", artifactName: "G1-DESIGN.md", artifactRevision: "revision" }],
      decisions: [{ gate: "g1", actor: "business_specialist", outcome: "accepted", artifactRevision: "revision" }] };
    readRunArtifact = async () => ({ text: '<!-- IMS-G1-SCOPE\\n' + JSON.stringify({
      version: 2, projectId: "project", runId: "run", pilotArea: "Support",
      pilotProcess: "Handle requests", plannedAreas: ["Support"],
      processRegister: [{ title: "Handle requests", sourceId: "source" }]
    }) + '\\n-->\\nA sufficiently long reviewed design narrative for this test.' });
    loadQ4Register(activeRun);
  `, context);
  assert.match(elements["q4-process-register"].textContent, /^Handle requests — /);
  const prompt = vm.runInNewContext(`stepPrompt({id: "q4_q5", purpose: "", instructions: []})`, context);
  assert.match(prompt, /expected=\[{"title":"Handle requests"}\]/);
  vm.runInNewContext(`activeRun.gateEvidence[0].artifactRevision = "other"`, context);
  const stalePrompt = vm.runInNewContext(`stepPrompt({id: "q4_q5", purpose: "", instructions: []})`, context);
  assert.doesNotMatch(stalePrompt, /expected=\[{"title":"Handle requests"}\]/);
});

test("L0 shows missing, unexpected and incorrectly parented navigation models", async () => {
  const { elements, context, ready } = harness([]);
  await ready;
  const root = "11111111-1111-4111-8111-111111111111";
  const overview = "22222222-2222-4222-8222-222222222222";
  const detail = "33333333-3333-4333-8333-333333333333";
  const missing = "44444444-4444-4444-8444-444444444444";
  const unexpected = "55555555-5555-4555-8555-555555555555";
  elements["l0-model-id"].value = root;
  vm.runInNewContext(`
    activeRun = { id: "run", projectId: "project", pilotEvidence: null };
    expansionEvidence = { areas: [{ name: "Support", disposition: "completed",
      overviewModelId: "${overview}", detailModelIds: ["${detail}", "${missing}"] }] };
    workflowToolEventsRunId = "run"; workflowToolEventsProjectId = "project";
    workflowToolEventsError = "";
    workflowToolEvents = [{ storageOrigin: "server", phase: "l0", tool: "get_navigation_tree",
      requestedModelId: "${root}", outcome: "succeeded", eventId: "event",
      result: JSON.stringify({ data: { roots: [{ modelId: "${root}", children: [
        { modelId: "${overview}", children: [] }, { modelId: "${detail}", children: [] },
        { modelId: "${unexpected}", children: [] }
      ] }], missingUpwardLinks: [{ modelId: "${missing}" }] } }) }];
    renderL0NavigationWarnings();
  `, context);
  const warnings = JSON.parse(elements["l0-navigation-warnings"].textContent);
  assert.deepEqual(warnings.missingModels, [missing]);
  assert.deepEqual(warnings.unexpectedModels, [unexpected]);
  assert.equal(warnings.missingAreaLinks.length, 2);
  assert.equal(warnings.missingUpwardLinks[0].modelId, missing);
  elements["l0-model-id"].value = detail;
  vm.runInNewContext("renderL0NavigationWarnings()", context);
  assert.match(elements["l0-navigation-warnings"].textContent, /Ingen registrerad/);
});

test("a late workflow update cannot replace the selected run", async () => {
  let release;
  const delayed = new Promise(resolve => { release = resolve; });
  const { context, ready } = harness([], {
    __fetch: async (url, options) => {
      if (url === "/v1/projects/project-a/ims/runs/run-a" && options.method === "PATCH") return delayed;
    }
  });
  await ready;
  vm.runInNewContext(`
    activeProject = { id: "project-a" };
    activeRun = { id: "run-a", projectId: "project-a", revision: 1 };
  `, context);
  const pending = vm.runInNewContext('patchWorkflowRun({}, () => false, "saved")', context);
  await settled();
  vm.runInNewContext(`
    activeProject = { id: "project-b" };
    activeRun = { id: "run-b", projectId: "project-b", revision: 1 };
  `, context);
  release({ id: "run-a", projectId: "project-a", revision: 2 });
  assert.equal(await pending, false);
  assert.equal(vm.runInNewContext("activeRun.id", context), "run-b");
});

test("a workflow artifact saved after switching runs is not attached to the new run", async () => {
  let release;
  const delayed = new Promise(resolve => { release = resolve; });
  const { context, calls, ready } = harness([], {
    __fetch: async (url, options) => {
      if (url === "/v1/projects/project-a/artifacts/Q4-VALIDATION.json") {
        return options.method === "PUT" ? delayed : { status: 404, error: "Not found" };
      }
    }
  });
  await ready;
  vm.runInNewContext(`
    activeProject = { id: "project-a" };
    activeRun = { id: "run-a", projectId: "project-a", revision: 1 };
  `, context);
  const pending = vm.runInNewContext(
    'saveWorkflowArtifactCheckpoint("q4", "Q4-VALIDATION.json", {})', context);
  await settled();
  vm.runInNewContext(`
    activeProject = { id: "project-b" };
    activeRun = { id: "run-b", projectId: "project-b", revision: 1 };
  `, context);
  release({ revision: "saved" });
  await assert.rejects(pending, /Körningen ändrades/);
  assert.equal(calls.some(call => call.options.method === "PATCH"), false);
});

test("a pilot artifact saved after switching runs is not attached to the new run", async () => {
  let release;
  const delayed = new Promise(resolve => { release = resolve; });
  const { context, calls, ready } = harness([], {
    __fetch: async (url, options) => {
      if (url === "/v1/projects/project-a/artifacts/PILOT-DELIVERY.json") {
        return options.method === "PUT" ? delayed : { status: 404, error: "Not found" };
      }
    }
  });
  await ready;
  vm.runInNewContext(`
    activeProject = { id: "project-a" };
    activeRun = { id: "run-a", projectId: "project-a", revision: 1,
      targetRepositoryId: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa" };
  `, context);
  const pending = vm.runInNewContext('savePilotState({}, "saved")', context);
  await settled();
  vm.runInNewContext(`
    activeProject = { id: "project-b" };
    activeRun = { id: "run-b", projectId: "project-b", revision: 1 };
  `, context);
  release({ revision: "saved" });
  await assert.rejects(pending, /Körningen ändrades/);
  assert.equal(calls.some(call => call.options.method === "PATCH"), false);
});

test("the guided Expansion-to-delivery flow persists decisions and supports correction", async () => {
  const projectId = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
  const runId = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
  const planId = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
  const sourceId = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";
  const targetRepositoryId = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
  const project = {
    version: 1, id: projectId,
    definition: { name: "Kundservice", description: "Order till leverans" }
  };
  const pilotEvidence = {
    pilotArea: "Support",
    detailModelIds: [
      "11111111-1111-4111-8111-111111111111",
      "22222222-2222-4222-8222-222222222222"
    ],
    overviewModelId: "33333333-3333-4333-8333-333333333333",
    modelsReviewed: true, findingsResolved: true, breakdownsLinked: true,
    translationsVerified: true, documentsVerified: true, handoffsVerified: true,
    clientReviewed: true, sourceFidelityReviewed: true, reviewNotes: ""
  };
  pilotEvidence.modelReviews = [...pilotEvidence.detailModelIds, pilotEvidence.overviewModelId].map((modelId, index) => ({
    modelId, check: { tool: "review_process_model", passed: true, result: "Reviewed",
      exception: null, eventId: `aaaaaaaa-0000-4000-8000-${String(230 + index).padStart(12, "0")}` }
  }));
  const g2Setup = {
    repositoryConfirmed: true, emptyRepositoryConfirmed: true,
    languageIds: ["44444444-4444-4444-8444-444444444443", "44444444-4444-4444-8444-444444444444", "44444444-4444-4444-8444-444444444445"],
    documentRootKey: "ims-docs", documentRootValue: "https://example.test/ims/",
    smokeSymbolId: "55555555-5555-4555-8555-555555555555",
    smokeLinkVerified: true, allLanguagesVerified: true, fixtureRemoved: true,
    writeScopeLocked: true, writeScopeRepositoryId: targetRepositoryId
  };
  const translatedIds = g2Setup.languageIds.slice(1);
  const primaryLanguageId = g2Setup.languageIds[0];
  pilotEvidence.modelBreakdowns = pilotEvidence.detailModelIds.map((modelId, index) => ({
    modelId, check: { tool: "get_breakdowns", passed: true, result: "Reviewed",
      exception: null, eventId: `aaaaaaaa-0000-4000-8000-${String(240 + index).padStart(12, "0")}` }
  }));
  pilotEvidence.checks = ["verify_handoffs", "verify_document_links",
    ...translatedIds.map(() => "list_untranslated_symbols")].map((tool, index) => ({
    tool, passed: true, result: "Reviewed", exception: null,
    eventId: `aaaaaaaa-0000-4000-8000-${String(250 + index).padStart(12, "0")}`,
    ...(tool === "list_untranslated_symbols" ? { languageId: translatedIds[index - 2] } : {})
  }));
  const decision = (id, gate, actor) => ({
    id, gate, actor, outcome: "accepted", decidedAtMs: 1
  });
  let run = {
    version: 1, revision: 1, id: runId, projectId, createdAtMs: 1,
    plan: { sourceId: planId, sha256: "a".repeat(64) },
    sourceBaseline: [{ sourceId, sha256: "b".repeat(64) }],
    baselineSha256: "c".repeat(64), targetRepositoryId,
    phase: "expansion", status: "in_progress",
    gateEvidence: [
      { gate: "g0", artifactName: "STATE.md", artifactRevision: "66666666-6666-4666-8666-666666666666" },
      { gate: "g1", artifactName: "G1-DESIGN.md", artifactRevision: "77777777-7777-4777-8777-777777777777" },
      { gate: "g2", artifactName: "G2-REPOSITORY.json", artifactRevision: "88888888-8888-4888-8888-888888888888" },
      { gate: "g3", artifactName: "PILOT-DELIVERY.json", artifactRevision: "99999999-9999-4999-8999-999999999999" }
    ],
    decisions: [
      decision("aaaaaaaa-0000-4000-8000-000000000001", "g0", "consultant"),
      { ...decision("aaaaaaaa-0000-4000-8000-000000000002", "g1", "business_specialist"),
        artifactRevision: "77777777-7777-4777-8777-777777777777" },
      decision("aaaaaaaa-0000-4000-8000-000000000003", "g2", "consultant"),
      decision("aaaaaaaa-0000-4000-8000-000000000004", "g3", "business_specialist")
    ],
    g2Setup, pilotEvidence, generatedModels: []
  };
  const sourceIndex = {
    version: 1, project_id: projectId, name: "IMS-SOURCE-INDEX.json",
    revision: "bbbbbbbb-0000-4000-8000-000000000001",
    text: JSON.stringify({ version: 1, entries: [
      { sourceId: planId, name: "plan.md", kind: "plan", sha256: "a".repeat(64) },
      { sourceId, name: "source.md", kind: "source", sha256: "b".repeat(64) }
    ] })
  };
  const latestArtifacts = new Map();
  const artifactRevisions = new Map();
  artifactRevisions.set("G1-DESIGN.md", new Map([[
    "77777777-7777-4777-8777-777777777777",
    { text: g1Design(projectId, runId, "Support", ["Support", "Compliance"]) }
  ]]));
  artifactRevisions.set("PILOT-DELIVERY.json", new Map([[
    "99999999-9999-4999-8999-999999999999",
    { text: JSON.stringify({ version: 2, projectId, runId, targetRepositoryId, evidence: pilotEvidence }) }
  ]]));
  let revision = 1;
  const missing = () => ({ status: 404, error: "Artifact not found" });
  const recordedChecks = [
    ["expansion", ["review_process_model", "verify_handoffs", "verify_document_links", "list_untranslated_symbols"]],
    ["l0", ["review_process_model", "get_navigation_tree"]],
    ["q4_q5", ["get_navigation_tree", "verify_process_coverage", "verify_handoffs",
      "verify_document_links", "list_orphan_symbols", "list_untranslated_symbols"]]
,
    ["consolidation", ["verify_handoffs", "list_orphan_symbols", "list_untranslated_symbols",
      "describe_role", "verify_document_links"]]
  ].flatMap(([phase, tools], phaseIndex) => tools.map((tool, index) => ({
    eventId: `aaaaaaaa-0000-4000-8000-${String(phaseIndex * 10 + index + 1).padStart(12, "0")}`,
    phase, tool, outcome: "succeeded", result: `Actual ${tool}`, storageOrigin: "server",
    checkScopeComplete: ["verify_document_links", "list_orphan_symbols", "list_untranslated_symbols"].includes(tool) ? true : null,
    requestedLanguageId: tool === "list_untranslated_symbols" ? translatedIds[0] : null,
    compareLanguageId: tool === "list_untranslated_symbols" ? primaryLanguageId : null,
    reviewLayoutMode: phase === "l0" && tool === "review_process_model" ? "threeBand" : null,
    requestedModelId: phase === "l0" && tool === "review_process_model" ? "77777777-7777-4777-8777-777777777777"
      : ["get_breakdowns", "review_process_model"].includes(tool) ? "66666666-6666-4666-8666-666666666666"
      : ["get_navigation_tree", "verify_process_coverage"].includes(tool)
        ? "77777777-7777-4777-8777-777777777777" : null,
    recordedAtMs: 1
  })));
  const createdModels = [...pilotEvidence.detailModelIds, pilotEvidence.overviewModelId].map((modelId, index) => {
    const operationId = `aaaaaaaa-0000-4000-8000-${String(200 + index).padStart(12, "0")}`;
    recordedChecks.push({
      eventId: `aaaaaaaa-0000-4000-8000-${String(210 + index).padStart(12, "0")}`,
      phase: "pilot", tool: "create_process_model", eventKind: "finished", operationId,
      outcome: "succeeded", result: `Created ${modelId}`, storageOrigin: "server"
    }, {
      eventId: `aaaaaaaa-0000-4000-8000-${String(220 + index).padStart(12, "0")}`,
      phase: "pilot", tool: "get_process_overview", verifiedCreationOperationId: operationId,
      requestedModelId: modelId, outcome: "succeeded", result: `Read back ${modelId}`, storageOrigin: "server"
    }, {
      eventId: pilotEvidence.modelReviews[index].check.eventId, phase: "pilot",
      tool: "review_process_model", requestedModelId: modelId,
      outcome: "succeeded", result: `Pilot review ${modelId}`, storageOrigin: "server"
    });
    return { phase: "pilot", modelId, operationId, verified: true };
  });
  for (const [index, [phase, modelId]] of [
    ["expansion", "66666666-6666-4666-8666-666666666666"],
    ["expansion", "88888888-8888-4888-8888-888888888888"],
    ["expansion", "99999999-9999-4999-8999-999999999999"],
    ["l0", "77777777-7777-4777-8777-777777777777"]
  ].entries()) {
    const operationId = `aaaaaaaa-0000-4000-8000-${String(300 + index).padStart(12, "0")}`;
    createdModels.push({ phase, modelId, operationId, verified: true });
    recordedChecks.push({
      eventId: `aaaaaaaa-0000-4000-8000-${String(310 + index).padStart(12, "0")}`,
      phase, tool: "create_process_model", eventKind: "finished", operationId,
      outcome: "succeeded", result: `Created ${modelId}`, storageOrigin: "server"
    }, {
      eventId: `aaaaaaaa-0000-4000-8000-${String(320 + index).padStart(12, "0")}`,
      phase, tool: "get_process_overview", verifiedCreationOperationId: operationId,
      requestedModelId: modelId, outcome: "succeeded", result: `Read back ${modelId}`, storageOrigin: "server"
    });
  }
  for (const item of pilotEvidence.modelBreakdowns) {
    recordedChecks.push({ eventId: item.check.eventId, phase: "pilot", tool: item.check.tool,
      requestedModelId: item.modelId, outcome: "succeeded", result: `Breakdown ${item.modelId}`, storageOrigin: "server" });
  }
  for (const check of pilotEvidence.checks) {
    recordedChecks.push({ eventId: check.eventId, phase: "pilot", tool: check.tool,
      requestedLanguageId: check.languageId || null, compareLanguageId: check.languageId ? primaryLanguageId : null, outcome: "succeeded",
      result: `Pilot ${check.tool}`, storageOrigin: "server" });
  }
  for (const [index, modelId] of ["66666666-6666-4666-8666-666666666666", "88888888-8888-4888-8888-888888888888"].entries()) {
    recordedChecks.push({ eventId: `aaaaaaaa-0000-4000-8000-${String(400 + index).padStart(12, "0")}`,
      phase: "expansion", tool: "get_breakdowns", requestedModelId: modelId, outcome: "succeeded",
      result: `Expansion breakdown ${modelId}`, storageOrigin: "server" });
  }
  for (const phase of ["expansion", "q4_q5", "consolidation"]) {
    recordedChecks.push({
      eventId: { expansion: "aaaaaaaa-0000-4000-8000-000000000101", q4_q5: "aaaaaaaa-0000-4000-8000-000000000102",
        consolidation: "aaaaaaaa-0000-4000-8000-000000000104" }[phase],
      phase, tool: "list_untranslated_symbols", outcome: "succeeded", result: "Second language",
      storageOrigin: "server", checkScopeComplete: true, requestedLanguageId: translatedIds[1], compareLanguageId: primaryLanguageId, recordedAtMs: 1
    });
  }
  recordedChecks.push({
    eventId: "aaaaaaaa-0000-4000-8000-000000000103",
    phase: "expansion", tool: "list_untranslated_symbols", outcome: "succeeded",
    result: "Older event without a language", storageOrigin: "server", checkScopeComplete: true,
    recordedAtMs: 2
  });
  recordedChecks.push({
    eventId: "aaaaaaaa-0000-4000-8000-000000000099",
    phase: "expansion", tool: "review_process_model", outcome: "succeeded",
    result: "Review of another model", storageOrigin: "server",
    requestedModelId: pilotEvidence.detailModelIds[0], recordedAtMs: 2
  });
  for (const [index, modelId] of [
    "88888888-8888-4888-8888-888888888888",
    "99999999-9999-4999-8999-999999999999"
  ].entries()) {
    recordedChecks.push({
      eventId: `aaaaaaaa-0000-4000-8000-${String(104 + index).padStart(12, "0")}`,
      phase: "expansion", tool: "review_process_model", outcome: "succeeded",
      result: `Review ${modelId}`, storageOrigin: "server", requestedModelId: modelId
    });
  }
  recordedChecks.push({
    eventId: "aaaaaaaa-0000-4000-8000-000000000100",
    phase: "q4_q5", tool: "get_navigation_tree", outcome: "succeeded",
    result: "Navigation from the wrong root", storageOrigin: "server",
    requestedModelId: pilotEvidence.detailModelIds[0], recordedAtMs: 2
  });
  let failDeliveryEvents = true;
  let failQ5Events = false;
  const { elements, dynamicElements, context, calls, ready } = harness([], {
    "/v1/project-pages?limit=100": [{ projects: [project], nextCursor: null }],
    __fetch: async (url, options) => {
      const method = options.method || "GET";
      if (url === `/v1/projects/${projectId}/ims/runs/${runId}/tool-events`) {
        if (run.phase === "q4_q5" && failQ5Events) {
          return { status: 503, error: "Tool event storage unavailable" };
        }
        if (run.phase === "acceptance" && failDeliveryEvents) {
          return { status: 503, error: "Tool event storage unavailable" };
        }
        return { events: recordedChecks, createdModels };
      }
      if (url === `/v1/projects/${projectId}/ims/runs?limit=100`) {
        return { runs: [{
          id: run.id, projectId, revision: run.revision, createdAtMs: run.createdAtMs,
          phase: run.phase, status: run.status, baselineSha256: run.baselineSha256
        }], nextCursor: null };
      }
      if (url === `/v1/projects/${projectId}/ims/runs/${runId}` && method === "GET") return run;
      if (url === `/v1/projects/${projectId}/ims/runs/${runId}` && method === "PATCH") {
        run = { ...run, ...JSON.parse(options.body), revision: run.revision + 1 };
        return run;
      }
      if (url === `/v1/projects/${projectId}/sources?limit=100`) {
        return { sources: [planId, sourceId], next_cursor: null };
      }
      if (url === `/v1/projects/${projectId}/artifacts/IMS-SOURCE-INDEX.json`) return sourceIndex;
      const artifactRevision = url.match(
        new RegExp(`/v1/projects/${projectId}/artifacts/([^/?]+)/revisions/([^/?]+)$`)
      );
      if (artifactRevision) {
        return artifactRevisions.get(artifactRevision[1])?.get(decodeURIComponent(artifactRevision[2]))
          || missing();
      }
      const artifact = url.match(new RegExp(`/v1/projects/${projectId}/artifacts/([^/?]+)$`));
      if (artifact) {
        const name = decodeURIComponent(artifact[1]);
        if (method === "GET") return latestArtifacts.get(name) || missing();
        if (method === "PUT") {
          const saved = {
            version: 2, project_id: projectId, name,
            revision: `cccccccc-0000-4000-8000-${String(revision++).padStart(12, "0")}`,
            text: JSON.parse(options.body).text
          };
          latestArtifacts.set(name, saved);
          if (!artifactRevisions.has(name)) artifactRevisions.set(name, new Map());
          artifactRevisions.get(name).set(saved.revision, saved);
          return saved;
        }
      }
      return undefined;
    }
  });
  await ready;
  await elements["project-nav"].children[0].emit("click");
  assert.equal(elements["expansion-workflow"].hidden, false);

  await settled();
  assert.equal(elements["expansion-planned-areas"].value, "Support\nCompliance");
  await elements["expansion-save-plan"].emit("click");
  assert.deepEqual(JSON.parse(latestArtifacts.get("IMS-EXPANSION.json").text).plannedAreas,
    ["Support", "Compliance"]);

  elements["expansion-detail-ids"].value = "66666666-6666-4666-8666-666666666666\n88888888-8888-4888-8888-888888888888";
  elements["expansion-overview-id"].value = "99999999-9999-4999-8999-999999999999";
  elements["expansion-workflow"].emit("input");
  for (const id of ["66666666-6666-4666-8666-666666666666", "88888888-8888-4888-8888-888888888888"]) {
    dynamicElements[`expansion-model-review_process_model-${id}-passed`].checked = true;
    dynamicElements[`expansion-model-review_process_model-${id}-result`].value = "Observed model review";
    dynamicElements[`expansion-model-get_breakdowns-${id}-passed`].checked = true;
    dynamicElements[`expansion-model-get_breakdowns-${id}-result`].value = "Observed breakdown";
  }
  for (const [tool] of [
    ["verify_handoffs"],
    ["verify_document_links"], ["list_untranslated_symbols"]
  ]) {
    for (const languageId of tool === "list_untranslated_symbols" ? translatedIds : [""]) {
      const field = `expansion-${tool}${languageId ? `-${languageId}` : ""}`;
      dynamicElements[`${field}-passed`].checked = true;
      dynamicElements[`${field}-result`].value = `Observed ${tool} ${languageId}`;
    }
  }
  elements["expansion-workflow"].emit("input");
  await elements["expansion-save-area"].emit("click");
  assert.match(elements["expansion-status"].textContent, /Registrera en modellgranskning/);
  dynamicElements["expansion-model-review_process_model-99999999-9999-4999-8999-999999999999-passed"].checked = true;
  dynamicElements["expansion-model-review_process_model-99999999-9999-4999-8999-999999999999-result"].value = "Observed overview review";
  await elements["expansion-save-area"].emit("click");
  assert.equal(expansionSavedAreaCount(latestArtifacts), 1);
  assert.equal(JSON.parse(latestArtifacts.get("IMS-EXPANSION.json").text).areas[0].modelReviews[0].check.eventId,
    recordedChecks[0].eventId);
  assert.equal(JSON.parse(latestArtifacts.get("IMS-EXPANSION.json").text).areas[0].modelReviews.length, 3);
  assert.deepEqual(JSON.parse(latestArtifacts.get("IMS-EXPANSION.json").text).areas[0].modelBreakdowns
    .map(item => item.check.eventId), ["aaaaaaaa-0000-4000-8000-000000000400", "aaaaaaaa-0000-4000-8000-000000000401"]);
  assert.equal(JSON.parse(latestArtifacts.get("IMS-EXPANSION.json").text).version, 3);
  const translationChecks = JSON.parse(latestArtifacts.get("IMS-EXPANSION.json").text)
    .areas[0].checks.filter(check => check.tool === "list_untranslated_symbols");
  assert.deepEqual(translationChecks.map(check => check.languageId), translatedIds);
  assert.deepEqual(translationChecks.map(check => check.eventId), [
    recordedChecks.find(item => item.phase === "expansion" && item.requestedLanguageId === translatedIds[0]).eventId,
    "aaaaaaaa-0000-4000-8000-000000000101"
  ]);
  assert.equal(elements["expansion-approve"].disabled, true);
  assert.ok(run.generatedModels.some(model => model.modelId === pilotEvidence.detailModelIds[0]));
  assert.ok(run.generatedModels.some(model => model.modelId === "66666666-6666-4666-8666-666666666666"));
  await elements["project-nav"].children[0].emit("click");
  assert.equal(elements["expansion-planned-areas"].value, "Support\nCompliance");
  assert.equal(elements["expansion-detail-ids"].value,
    "66666666-6666-4666-8666-666666666666\n88888888-8888-4888-8888-888888888888");
  assert.equal(dynamicElements[`expansion-list_untranslated_symbols-${translatedIds[1]}-result`].value,
    `Observed list_untranslated_symbols ${translatedIds[1]}`);

  elements["expansion-area-select"].value = "Compliance";
  elements["expansion-area-select"].emit("change");
  elements["expansion-disposition"].value = "outOfScope";
  elements["expansion-disposition"].emit("change");
  elements["expansion-out-of-scope-reason"].value = "Ägs av ett separat kvalitetssystem.";
  await elements["expansion-save-area"].emit("click");
  elements["expansion-reviewed"].checked = true;
  elements["expansion-workflow"].emit("input");
  assert.equal(elements["expansion-approve"].disabled, false,
    `${elements["expansion-status"].textContent} ${elements["expansion-review-summary"].textContent}`);
  await elements["expansion-approve"].emit("click");
  assert.equal(run.phase, "l0");
  assert.equal(run.decisions.at(-1).gate, "expansion");
  assert.equal(JSON.parse(latestArtifacts.get("IMS-EXPANSION.json").text).areas.length, 2);

  elements["l0-model-id"].value = "77777777-7777-4777-8777-777777777777";
  for (const [tool] of [["review_process_model"], ["get_navigation_tree"]]) {
    dynamicElements[`l0-${tool}-passed`].checked = true;
    dynamicElements[`l0-${tool}-result`].value = `Observed ${tool}`;
  }
  elements["l0-reviewed"].checked = true;
  elements["l0-workflow"].emit("input");
  await elements["l0-approve"].emit("click");
  assert.equal(run.phase, "consolidation");
  assert.equal(run.decisions.at(-1).gate, "l0");
  await elements["project-nav"].children[0].emit("click");
  elements["consolidation-process-models"].value = `Hantera ärende | ${pilotEvidence.detailModelIds[0]}`;
  for (const [tool] of [["verify_handoffs"], ["list_orphan_symbols"], ["list_untranslated_symbols"],
    ["describe_role"], ["verify_document_links"]]) {
    for (const languageId of tool === "list_untranslated_symbols" ? translatedIds : [""]) {
      const field = `consolidation-${tool}${languageId ? `-${languageId}` : ""}`;
      dynamicElements[`${field}-passed`].checked = true;
      dynamicElements[`${field}-result`].value = `Observed ${tool} ${languageId}`;
    }
  }
  elements["consolidation-reviewed"].checked = true;
  elements["consolidation-workflow"].emit("input");
  await elements["consolidation-approve"].emit("click");
  assert.equal(run.phase, "q4_q5", elements["consolidation-status"].textContent);
  assert.equal(run.decisions.at(-1).gate, "consolidation");
  assert.deepEqual(JSON.parse(latestArtifacts.get("CONSOLIDATION.json").text).processModels,
    [{ processTitle: "Hantera ärende", modelId: pilotEvidence.detailModelIds[0] }]);
  await elements["project-nav"].children[0].emit("click");

  for (const [tool] of [
    ["get_navigation_tree"], ["verify_process_coverage"], ["verify_handoffs"],
    ["verify_document_links"], ["list_orphan_symbols"], ["list_untranslated_symbols"]
  ]) {
    for (const languageId of tool === "list_untranslated_symbols" ? translatedIds : [""]) {
      const field = `q4-${tool}${languageId ? `-${languageId}` : ""}`;
      dynamicElements[`${field}-passed`].checked = true;
      dynamicElements[`${field}-result`].value = `Observed ${tool} ${languageId}`;
    }
  }
  elements["q4-section"].emit("input");
  vm.runInNewContext("renderQ4Q5Evidence()", context);
  assert.equal(dynamicElements[`q4-list_untranslated_symbols-${translatedIds[1]}-result`].value,
    `Observed list_untranslated_symbols ${translatedIds[1]}`);
  elements["q4-reviewed"].checked = true;
  elements["q4q5-workflow"].emit("input");
  await elements["q4-approve"].emit("click");
  assert.equal(run.decisions.at(-1).gate, "q4");
  assert.equal(JSON.parse(latestArtifacts.get("Q4-VALIDATION.json").text).checks.length, 7);
  assert.equal(JSON.parse(latestArtifacts.get("Q4-VALIDATION.json").text).checks[0].eventId,
    recordedChecks.find(item => item.phase === "q4_q5" && item.tool === "get_navigation_tree").eventId);

  elements["q5-source-map"].value = `Plan ${planId} maps to the IMS.`;
  elements["q5-reviewed"].checked = true;
  elements["q5-section"].emit("input");
  vm.runInNewContext("renderQ4Q5Evidence()", context);
  assert.equal(elements["q5-source-map"].value, `Plan ${planId} maps to the IMS.`);
  assert.equal(elements["q5-reviewed"].checked, true);
  elements["q5-reviewed"].emit("change");
  await elements["q5-approve"].emit("click");
  assert.match(elements["q5-status"].textContent, /varje ID från utgångspunkten/);
  assert.notEqual(run.decisions.at(-1).gate, "q5");
  elements["q5-source-map"].value =
    `Plan ${planId} maps to the IMS; source ${sourceId} supports the agreed process.`;
  await elements["q5-approve"].emit("click");
  assert.match(elements["q5-status"].textContent, /motivering/);
  dynamicElements[`q5-link-${planId}-note`].value = "Plan supports the pilot model.";
  dynamicElements[`q5-link-${planId}-models`].value = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
  dynamicElements[`q5-link-${sourceId}-note`].value = "Reference material without a specific model.";
  dynamicElements[`q5-link-${sourceId}-exception`].checked = true;
  await elements["q5-approve"].emit("click");
  assert.match(elements["q5-status"].textContent, /modell utanför/);
  dynamicElements[`q5-link-${planId}-models`].value = pilotEvidence.detailModelIds[0];
  failQ5Events = true;
  await vm.runInNewContext("loadQ5ModelEvidence(activeRun)", context);
  assert.match(elements["q5-model-evidence-status"].textContent, /kunde inte läsas/);
  await elements["q5-approve"].emit("click");
  assert.match(elements["q5-status"].textContent, /Läs in modellernas/);
  failQ5Events = false;
  await vm.runInNewContext("loadQ5ModelEvidence(activeRun)", context);
  assert.match(elements["q5-model-evidence"].textContent, /Read back 77777777-7777-4777-8777-777777777777/,
    elements["q5-model-evidence-status"].textContent);
  await elements["q5-approve"].emit("click");
  assert.deepEqual(JSON.parse(latestArtifacts.get("Q5-SOURCE-MAP.json").text).mappedSourceIds,
    [planId, sourceId]);
  assert.equal(JSON.parse(latestArtifacts.get("Q5-SOURCE-MAP.json").text).version, 2);
  assert.equal(elements["q4q5-continue"].disabled, false);
  await elements["q4q5-continue"].emit("click");
  assert.equal(run.phase, "acceptance");
  assert.match(elements["delivery-support-status"].textContent, /kunde inte läsas/);
  assert.equal(elements["delivery-submit"].disabled, true);
  failDeliveryEvents = false;
  const missingReadbackIndex = recordedChecks.findIndex(item =>
    item.tool === "get_process_overview" && item.requestedModelId === pilotEvidence.detailModelIds[0]);
  const [missingReadback] = recordedChecks.splice(missingReadbackIndex, 1);
  await elements["delivery-support-retry"].emit("click");
  assert.match(elements["delivery-support-status"].textContent, /har inte skapats och lästs tillbaka/);
  assert.equal(elements["delivery-submit"].disabled, true);
  recordedChecks.push(missingReadback);
  await elements["delivery-support-retry"].emit("click");
  assert.match(elements["delivery-support"].textContent, /toolResult/, elements["q4q5-review-summary"].textContent);
  assert.match(elements["delivery-support"].textContent, /Actual verify_handoffs/);
  assert.match(elements["delivery-support"].textContent, /Matcha dokumentrötterna/);
  assert.match(elements["delivery-support"].textContent, /"openExceptions"/);
  assert.match(elements["delivery-support"].textContent, /Second language/);
  assert.match(elements["delivery-support"].textContent, /Read back 11111111-1111-4111-8111-111111111111/);
  assert.match(elements["delivery-support"].textContent, /Plan supports the pilot model/);
  assert.match(elements["delivery-support"].textContent, /Reference material without a specific model/);
  assert.match(elements["delivery-support"].textContent, /Pilot review 11111111-1111-4111-8111-111111111111/);

  elements["delivery-summary"].value = "IMS: Kundorder och handoffs är avstämda.";
  elements["delivery-human-tasks"].value = "Verksamheten utser processägare.";
  await elements["delivery-submit"].emit("click");
  assert.equal(run.status, "waiting_for_user", `${elements["delivery-status"].textContent} / ${elements["q4q5-review-summary"].textContent}`);
  assert.equal(JSON.parse(latestArtifacts.get("IMS-DELIVERY.json").text).evidence.length, 6);
  await elements["project-nav"].children[0].emit("click");
  assert.match(elements["delivery-support"].textContent, /Actual verify_handoffs/);
  elements["delivery-business-reviewed"].checked = true;
  elements["delivery-review-notes"].value = "Förtydliga ägarskapet för en handoff.";
  elements["delivery-review-notes"].emit("input");
  await elements["delivery-reject"].emit("click");
  assert.equal(run.status, "needs_correction");
  assert.equal(run.decisions.at(-1).outcome, "rejected");
  assert.match(JSON.parse(latestArtifacts.get("IMS-DELIVERY.json").text).reviewNotes,
    /Förtydliga ägarskapet/);

  elements["delivery-summary"].value = "IMS: Kundorder och ägarskap är nu förtydligade.";
  elements["delivery-human-tasks"].value = "Verksamheten följer upp processägaren.";
  elements["delivery-corrections-confirmed"].checked = true;
  elements["acceptance-workflow"].emit("input");
  await elements["delivery-submit"].emit("click");
  assert.equal(run.status, "waiting_for_user");
  elements["delivery-business-reviewed"].checked = true;
  elements["delivery-business-reviewed"].emit("change");
  await elements["delivery-accept"].emit("click");
  assert.equal(run.status, "complete");
  assert.equal(run.decisions.at(-1).outcome, "accepted");
  assert.equal(elements["acceptance-workflow"].hidden, true);
  await settled();
  assert.match(elements["completed-evidence"].textContent, /Kundorder och ägarskap/);

  function expansionSavedAreaCount(artifacts) {
    return JSON.parse(artifacts.get("IMS-EXPANSION.json").text).areas.length;
  }
});

test("reruns load the full historical baseline and restrict changed plans to G0", async () => {
  const projectId = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
  const runId = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
  const firstPlanId = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
  const artifactRevision = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";
  const project = {
    version: 1, id: projectId,
    definition: { name: "Kundservice", description: "Order till leverans" }
  };
  const run = {
    version: 1, revision: 3, id: runId, projectId, createdAtMs: 1,
    plan: { sourceId: firstPlanId, sha256: "a".repeat(64) },
    sourceBaseline: [], baselineSha256: "b".repeat(64), targetRepositoryId: null,
    phase: "handoff", status: "in_progress",
    gateEvidence: [
      { gate: "g0", artifactName: "STATE.md", artifactRevision },
      { gate: "g1", artifactName: "G1-DESIGN.md", artifactRevision }
    ],
    decisions: [
      { gate: "g0", actor: "consultant", outcome: "accepted" },
      { gate: "g1", actor: "business_specialist", outcome: "accepted" }
    ],
    generatedModels: []
  };
  const sources = new Map([[firstPlanId, { source_id: firstPlanId, sha256: "a".repeat(64) }]]);
  let sourceIndex = {
    version: 2, project_id: projectId, name: "IMS-SOURCE-INDEX.json",
    revision: artifactRevision,
    text: JSON.stringify({ version: 1, entries: [{
      sourceId: firstPlanId, name: "plan.md", kind: "plan", sha256: "a".repeat(64)
    }] })
  };
  const { elements, calls, ready } = harness([], {
    "/v1/project-pages?limit=100": [{ projects: [project], nextCursor: null }],
    __fetch: async (url, options) => {
      const method = options.method || "GET";
      if (url === `/v1/projects/${projectId}/ims/runs?limit=100`) {
        return { runs: [{
          id: runId, projectId, revision: run.revision, createdAtMs: run.createdAtMs,
          phase: run.phase, status: run.status, baselineSha256: run.baselineSha256
        }], nextCursor: null };
      }
      if (url === `/v1/projects/${projectId}/ims/runs/${runId}`) return run;
      if (url === `/v1/projects/${projectId}/sources?limit=100`) {
        return { sources: [...sources.keys()], next_cursor: null };
      }
      if (url === `/v1/projects/${projectId}/artifacts/IMS-SOURCE-INDEX.json`) {
        if (method === "GET") return sourceIndex;
        const update = JSON.parse(options.body);
        sourceIndex = { ...sourceIndex, revision: artifactRevision, text: update.text };
        return sourceIndex;
      }
      const sourceMatch = url.match(new RegExp(`/v1/projects/${projectId}/sources/([^/?]+)$`));
      if (sourceMatch && method === "PUT") {
        const sourceId = decodeURIComponent(sourceMatch[1]);
        const source = { source_id: sourceId, sha256: "e".repeat(64) };
        sources.set(sourceId, source);
        return source;
      }
      return undefined;
    }
  });
  await ready;
  await elements["project-nav"].children[0].emit("click");
  await elements["rerun-open"].emit("click");
  assert.deepEqual(elements["rerun-start-phase"].children.map(option => option.value),
    ["g0", "g1", "handoff"]);
  assert.ok(calls.some(call => call.url === `/v1/projects/${projectId}/ims/runs/${runId}`));
  elements["rerun-cancel"].emit("click");

  const newPlan = "# Ny IMS-plan\nNytt avstämt mål och en uppdaterad omfattning.";
  elements["additional-kind"].value = "plan";
  elements["additional-files"].files = [{
    name: "plan-v2.md",
    size: new TextEncoder().encode(newPlan).length,
    arrayBuffer: async () => new TextEncoder().encode(newPlan).buffer
  }];
  await elements["add-sources-form"].emit("submit");
  const newPlanId = [...sources.keys()].find(id => id !== firstPlanId);
  assert.ok(newPlanId);

  await elements["rerun-open"].emit("click");
  elements["rerun-plan-source"].value = newPlanId;
  elements["rerun-plan-source"].emit("change");
  assert.deepEqual(elements["rerun-start-phase"].children.map(option => option.value), ["g0"]);
  assert.match(elements["rerun-diff"].children[0].textContent, /Baslinjen skiljer sig/);
});

test("login, select an available model and repo, and chat", async () => {
  const { elements, calls, ready } = harness([{ models: [{
    id: "fixture-model-id", name: "Fixture Model", metadata: { billing: { multiplier: 1.5 } }
  }] }]);
  await ready;
  elements["base-url"].value = "https://example.test/mt-backend";
  elements["api-key"].value = "test-key";
  elements.writes.checked = true;
  await elements.login.emit("click");
  assert.equal(elements.model.children[0].textContent, "Fixture Model");
  assert.equal(elements.model.value, "fixture-model-id");
  assert.equal(JSON.parse(elements["model-details"].textContent).billing.multiplier, 1.5);
  await elements.connect.emit("click");
  assert.equal(elements["api-key"].value, "");
  assert.equal(elements.repository.children[1].textContent, "Testrepo");
  elements.repository.value = elements.repository.children[1].value;
  elements.repository.emit("change");
  assert.equal(elements.start.disabled, false);
  await elements.start.emit("click");
  elements.message.value = "Visa processerna";
  await elements["chat-form"].emit("submit");
  assert.equal(elements.conversation.children.length, 2);
  assert.equal(elements.conversation.children[1].children[1].textContent, "Klart");
  const connect = JSON.parse(calls.find(call => call.url === "/simple/connect").options.body);
  assert.equal(connect.allowWrites, true);
  const chat = JSON.parse(calls.find(call => call.url === "/v1/chat").options.body);
  const session = JSON.parse(calls.find(call => call.url === "/v1/sessions").options.body);
  assert.equal(session.model, "fixture-model-id");
  assert.equal(chat.context.repositoryId, elements.repository.value);
  assert.equal(chat.expectedProvider, "copilot-2c8-grounded");
  assert.ok(calls.every(call => call.options.headers.Authorization === "Bearer agent-token"));
});

test("the model last used with a provider is chosen again and saved on start", async () => {
  const listed = { models: [{ id: "auto", name: "Auto" }, { id: "fast", name: "Fast" }] };
  const choice = "/simple/model-choice?provider=local";
  for (const [saved, chosen] of [[{ model: "fast" }, "fast"], [{ model: "gone" }, "auto"],
    [{ model: null }, "auto"], [{ error: "saknas", status: 503 }, "auto"]]) {
    const { elements, calls, ready } = harness([], {
      "/v1/providers": [{ providers: [{id: "local", enabled: true, requiresLogin: false}] }],
      "/v1/providers/local/models": [listed],
      [choice]: [saved],
      "/v1/sessions": [{ sessionId: "session", provider: "local", model: chosen }],
      "/simple/model-choice": [{ status: "saved" }],
    });
    await ready;
    assert.equal(elements.model.value, chosen);
    assert.equal(calls.some(call => call.url === "/simple/model-choice"), false);
    elements.repository.value = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    elements.repository.emit("change");
    await elements.start.emit("click");
    const stored = calls.find(call => call.url === "/simple/model-choice");
    assert.equal(stored.options.method, "POST");
    assert.deepEqual(JSON.parse(stored.options.body), { provider: "local", model: chosen });
  }
});

test("the model is changed in a running chat, within the provider, and the chat shows it", async () => {
  const listed = { models: [{ id: "auto", name: "Auto" },
    { id: "fast", name: "Fast", metadata: { supportedReasoningEfforts: ["low", "high"] } }] };
  const { elements, calls, ready } = harness([], {
    "/v1/providers": [{ providers: [{ id: "local", name: "Lokal", enabled: true, requiresLogin: false }] }],
    "/v1/providers/local/models": [listed],
    "/simple/model-choice?provider=local": [{ model: "auto" }],
    "/v1/sessions": [{ sessionId: "session", provider: "local", model: "auto" }],
    "/simple/model-choice": [{ status: "saved" }, { status: "saved" }],
    "/v1/session/model": [{ sessionId: "session", provider: "local", model: "fast" },
      { error: "Session busy", status: 409 }],
  });
  await ready;
  elements.repository.value = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
  elements.repository.emit("change");
  await elements.start.emit("click");
  // The provider is shown by its name and the reasoning level follows the model.
  assert.match(elements["session-summary"].textContent, /Lokal · auto/);
  assert.equal(elements["reasoning-container"].hidden, true);
  elements.model.value = "fast";
  await elements.model.emit("change");
  assert.deepEqual(JSON.parse(calls.find(call => call.url === "/v1/session/model").options.body),
    { sessionId: "session", provider: "local", model: "fast" });
  assert.equal(calls.filter(call => call.url === "/v1/sessions").length, 1);
  assert.match(elements["session-summary"].textContent, /Lokal · fast/);
  assert.equal(elements["reasoning-container"].hidden, false);
  assert.equal(elements.conversation.children.at(-1).textContent, "Modell: Fast");
  assert.equal(elements.model.disabled, false);
  // A refused change leaves the chat and the select as they were.
  elements.model.value = "auto";
  await elements.model.emit("change");
  assert.equal(elements.model.value, "fast");
  assert.match(elements["chat-status"].textContent, /Modellen kunde inte bytas/);
  assert.equal(elements.conversation.children.length, 1);
});

test("the first message starts the chat and is then sent in it", async () => {
  const { elements, calls, ready } = harness([], { ...localProvider(),
    "/v1/sessions": [{ sessionId: "session", provider: "local", model: "m" }],
    "/v1/chat": [{ reply: "Hej själv", error: null }],
  });
  await ready;
  // Nothing can be written before a repository and a model are chosen.
  assert.equal(elements.message.disabled, true);
  await choose(elements);
  assert.equal(elements.message.disabled, false);
  elements.message.value = "Hej";
  await elements["chat-form"].emit("submit");
  await settled();
  const urls = calls.map(call => call.url);
  assert.ok(urls.indexOf("/v1/sessions") < urls.indexOf("/v1/chat"));
  assert.equal(JSON.parse(calls.find(call => call.url === "/v1/chat").options.body).message, "Hej");
  assert.equal(elements["setup-notes"].hidden, true);
  assert.equal(elements.conversation.children.length, 2);
});

test("a provider is chosen from the list in the middle", async () => {
  const { elements, calls, ready } = harness([], {
    "/v1/providers": [{ providers: [
      { id: "local", name: "Lokal", enabled: true, requiresLogin: false },
      { id: "other", name: "Annan", enabled: true, requiresLogin: false }] }],
    "/v1/providers/local/models": [{ models: [{ id: "m", name: "M", metadata: {} }] }],
    "/v1/providers/other/models": [{ models: [{ id: "o", name: "O", metadata: {} }] }],
  });
  await ready;
  await settled();
  const choices = elements["provider-choices"].children;
  assert.deepEqual(choices.map(choice => choice.children[0].textContent), ["Lokal", "Annan"]);
  assert.equal(choices[0].attributes["aria-checked"], "true");
  await choices[1].emit("click");
  await settled();
  assert.equal(elements.provider.value, "other");
  assert.equal(elements["provider-choices"].children[1].attributes["aria-checked"], "true");
  assert.equal(elements.model.value, "o");
  assert.ok(calls.some(call => call.url === "/v1/providers/other/models"));
});

const savedRepository = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const listing = `/simple/chats?repositoryId=${savedRepository}`;
const savedChat = { id: "chat", title: "Visa roller", provider: "local", model: "m",
  updated: 1796119200, turns: 2 };
// A function, since the harness consumes the replies.
const localProvider = () => ({ "/v1/providers": [{ providers:
  [{ id: "local", enabled: true, requiresLogin: false }] }],
  "/v1/providers/local/models": [{ models: [{ id: "m", name: "M", metadata: {} }] }] });

// Waits for the page to have loaded its models, then picks the repository.
async function choose(elements) {
  for (let turn = 0; turn < 10 && !elements.model.value; turn++) await settled();
  assert.equal(elements.model.value, "m");
  elements.repository.value = savedRepository;
  await elements.repository.emit("change");
  await settled();
}

test("chats are saved only once the user turns it on, before the first question", async () => {
  const { elements, calls, ready } = harness([], { ...localProvider(),
    "/simple/chats?repositoryId=": [{ saving: false, chats: [] }],
    [listing]: [{ saving: false, chats: [] }, { saving: true, chats: [] },
      { saving: true, chats: [savedChat] }],
    "/simple/chats/saving": [{ saving: true }],
    "/simple/chats/track": [{ chatId: "chat" }],
    "/v1/sessions": [{ sessionId: "session", provider: "local", model: "m" }],
  });
  await ready;
  await settled();
  assert.equal(elements["save-chats"].checked, false);
  assert.equal(elements["save-chats"].disabled, false);
  await choose(elements);
  elements["save-chats"].checked = true;
  await elements["save-chats"].emit("change");
  assert.deepEqual(JSON.parse(calls.find(call => call.url === "/simple/chats/saving").options.body),
    { saving: true });
  assert.equal(calls.some(call => call.url === "/simple/chats/track"), false);
  await elements.start.emit("click");
  assert.deepEqual(JSON.parse(calls.find(call => call.url === "/simple/chats/track").options.body),
    { sessionId: "session" });
  elements.message.value = "Visa roller";
  await elements["chat-form"].emit("submit");
  await settled();
  const [card] = elements["saved-chats"].children;
  assert.equal(card.children[0].textContent, "Visa roller");
  assert.match(card.children[1].textContent, /local · m · 2 meddelanden/);
});

test("a saved chat is continued in a new session with its earlier messages", async () => {
  const opened = { sessionId: "continued", provider: "local", model: "m",
    repositoryId: savedRepository, saving: true, turns: [
      { role: "User", content: "Visa roller" }, { role: "Assistant", content: "<b>Nio</b>" }] };
  const { elements, calls, ready } = harness([], { ...localProvider(),
    "/simple/chats?repositoryId=": [{ saving: true, chats: [] }],
    [listing]: [{ saving: true, chats: [savedChat] }, { saving: true, chats: [savedChat] }],
    "/simple/chats/chat/open": [opened],
  });
  await ready;
  await choose(elements);
  const [card] = elements["saved-chats"].children;
  const open = card.children[2];
  const first = open.emit("click");
  // A second click while the chat opens asks for nothing more.
  await open.emit("click");
  await first;
  assert.equal(calls.filter(call => call.url === "/simple/chats/chat/open").length, 1);
  assert.deepEqual(elements.conversation.children.map(item => item.children[0].textContent),
    ["Du", "JAIne"]);
  assert.equal(elements.conversation.children[1].children[1].textContent, "<b>Nio</b>");
  assert.match(elements["session-status"].textContent, /Sparad chatt öppnad/);
  assert.doesNotMatch(elements["session-status"].textContent, /sparas inte/);
  elements.message.value = "Mer";
  await elements["chat-form"].emit("submit");
  const chat = JSON.parse(calls.find(call => call.url === "/v1/chat").options.body);
  assert.equal(chat.sessionId, "continued");
  assert.equal(chat.context.repositoryId, savedRepository);
});

test("a saved chat of another provider is not sent to the chosen one", async () => {
  const { elements, calls, ready } = harness([], { ...localProvider(),
    "/simple/chats?repositoryId=": [{ saving: false, chats: [] }],
    [listing]: [{ saving: false, chats: [{ ...savedChat, provider: "copilot-2c8-grounded" }] }],
  });
  await ready;
  await choose(elements);
  await elements["saved-chats"].children[0].children[2].emit("click");
  assert.match(elements["saved-status"].textContent, /Ny chatt, välj providern copilot-2c8-grounded/);
  assert.equal(calls.some(call => call.url.endsWith("/open")), false);
});

test("the chat in progress is not opened again while its answer is pending", async () => {
  let answer;
  const listed = { saving: true, chats: [savedChat] };
  const { elements, calls, ready } = harness([], { ...localProvider(),
    "/simple/chats?repositoryId=": [{ saving: true, chats: [] }],
    [listing]: [listed, listed],
    "/simple/chats/track": [{ chatId: "chat" }],
    "/v1/sessions": [{ sessionId: "session", provider: "local", model: "m" }],
    "/v1/chat": [new Promise(resolve => { answer = resolve; })],
  });
  await ready;
  await choose(elements);
  await elements.start.emit("click");
  await settled();
  elements.message.value = "Visa roller";
  const pending = elements["chat-form"].emit("submit");
  await elements["saved-chats"].children[0].children[2].emit("click");
  assert.match(elements["saved-status"].textContent, /Vänta på svaret/);
  assert.equal(calls.some(call => call.url.endsWith("/open")), false);
  answer({ reply: "Nio", error: null });
  await pending;
});

test("removing the chat in progress says that it is no longer saved", async () => {
  const listed = { saving: true, chats: [savedChat] };
  const { elements, ready } = harness([], { ...localProvider(),
    "/simple/chats?repositoryId=": [{ saving: true, chats: [] }],
    [listing]: [listed, listed, { saving: true, chats: [] }],
    "/simple/chats/track": [{ chatId: "chat" }],
    "/simple/chats/chat": [{ status: "deleted" }],
    "/v1/sessions": [{ sessionId: "session", provider: "local", model: "m" }],
  });
  await ready;
  await choose(elements);
  await elements.start.emit("click");
  await settled();
  const remove = elements["saved-chats"].children[0].children[3];
  await remove.emit("click");
  await remove.emit("click");
  assert.match(elements["saved-status"].textContent, /sparas inte längre/);
});

test("saved chats are removed only after a confirming click", async () => {
  const empty = { saving: false, chats: [] };
  const { elements, calls, ready } = harness([], { ...localProvider(),
    "/simple/chats?repositoryId=": [empty],
    [listing]: [{ saving: false, chats: [savedChat] }, empty, empty],
    "/simple/chats/chat": [{ status: "deleted" }],
    "/simple/chats": [{ status: "deleted" }],
  });
  await ready;
  await choose(elements);
  const deleted = () => calls.filter(call => call.options.method === "DELETE")
    .map(call => call.url);
  const remove = elements["saved-chats"].children[0].children[3];
  await remove.emit("click");
  assert.equal(remove.textContent, "Bekräfta borttagning");
  assert.deepEqual(deleted(), []);
  await remove.emit("click");
  assert.deepEqual(deleted(), ["/simple/chats/chat"]);
  assert.equal(elements["saved-chats"].children.length, 0);
  await elements["delete-chats"].emit("click");
  // Leaving the button takes the question back.
  elements["delete-chats"].emit("blur");
  await elements["delete-chats"].emit("click");
  assert.deepEqual(deleted(), ["/simple/chats/chat"]);
  await elements["delete-chats"].emit("click");
  assert.deepEqual(deleted(), ["/simple/chats/chat", "/simple/chats"]);
});

test("a provider without login uses the same model and session APIs", async () => {
  const { elements, calls, ready } = harness([], {
    "/v1/providers": [{ providers: [{id: "future-provider", enabled: true, requiresLogin: false}] }],
    "/v1/providers/future-provider/models": [{ models: [{ id: "local", name: "Local", metadata: { origin: "test" } }] }],
    "/v1/sessions": [{ sessionId: "session", provider: "future-provider", model: "local" }],
  });

  await ready;
  assert.equal(elements.model.value, "local");
  assert.equal(elements.login.disabled, true);
  elements.repository.value = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
  elements.repository.emit("change");
  await elements.start.emit("click");
  elements.message.value = "Hej";
  await elements["chat-form"].emit("submit");
  assert.equal(JSON.parse(calls.find(call => call.url === "/v1/sessions").options.body).provider, "future-provider");
  assert.equal(JSON.parse(calls.find(call => call.url === "/v1/chat").options.body).expectedProvider, "future-provider");
});

const connected = { modelm8ProcessConnected: true, modelm8Process: { state: "running" } };
const repositories = { repositories: [{ id: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", name: "Testrepo" }] };

test("a reloaded page lists repositories again and shows the running write choice", async () => {
  const { elements, calls, ready } = harness([], {
    "/health": [connected],
    "/simple/repositories": [{ ...repositories, writesAllowed: true }],
  });
  await ready;
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(elements.repository.disabled, false);
  assert.equal(elements.repository.children[1].textContent, "Testrepo");
  assert.equal(elements.writes.checked, true);
  // The fields stay editable, so that new settings can be saved for the next start.
  assert.equal(elements.writes.disabled, false);
  assert.equal(elements["save-settings"].hidden, false);
  assert.equal(elements.connect.disabled, true);
  assert.match(elements["connect-status"].textContent, /tillåtna/);
  assert.equal(calls.filter(call => call.url === "/simple/connect").length, 0);
});

test("the provider, model and repository chosen last are chosen again when the page opens", async () => {
  const { elements, calls, ready } = harness([], {
    "/health": [connected],
    "/simple/repositories": [{ repositories: [
      { id: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb", name: "Annat" },
      { id: savedRepository, name: "Testrepo" }] }],
    "/simple/last-choice": [{ provider: "other", repositoryId: savedRepository }],
    "/v1/providers": [{ providers: [
      { id: "local", name: "Lokal", enabled: true, requiresLogin: false },
      { id: "other", name: "Annan", enabled: true, requiresLogin: false }] }],
    "/v1/providers/local/models": [{ models: [{ id: "l", name: "L", metadata: {} }] }],
    "/v1/providers/other/models": [{ models: [{ id: "a", name: "A", metadata: {} }, { id: "b", name: "B", metadata: {} }] }],
    "/simple/model-choice?provider=other": [{ model: "b" }],
  });
  await ready;
  for (let turn = 0; turn < 10; turn++) await settled();
  assert.equal(elements.provider.value, "other");
  assert.equal(elements["provider-choices"].children[1].attributes["aria-checked"], "true");
  assert.equal(elements.model.value, "b");
  assert.equal(elements.repository.value, savedRepository);
  assert.equal(elements.start.disabled, false);
  // Choosing again is saved, part by part.
  elements.repository.value = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
  await elements.repository.emit("change");
  const saved = calls.filter(call => call.url === "/simple/last-choice" && call.options.method === "POST");
  assert.deepEqual(saved.map(call => JSON.parse(call.options.body)),
    [{ repositoryId: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb" }]);
});

test("a failed repository fetch can be retried without sending the settings again", async () => {
  const awaiting = { modelm8ProcessConnected: false, modelm8Process: { state: "awaiting_key" } };
  const { elements, calls, ready } = harness([], {
    "/health": [awaiting, awaiting, connected, connected, connected],
    "/simple/repositories": [{ error: "Kunde inte hämta repon" }, { ...repositories, writesAllowed: false }],
  });
  await ready;
  await elements.connect.emit("click");
  assert.equal(elements.connect.disabled, false);
  assert.equal(elements["connect-status"].textContent, "Kunde inte hämta repon");
  await elements.connect.emit("click");
  assert.equal(elements.repository.disabled, false);
  assert.equal(calls.filter(call => call.url === "/simple/connect").length, 1);
});

test("a new chat started during a pending reply can send", async () => {
  let release;
  const delayed = new Promise(resolve => { release = resolve; });
  const session = { sessionId: "session", provider: "local", model: "m" };
  const { elements, calls, ready } = harness([], {
    "/v1/providers": [{ providers: [{id: "local", enabled: true, requiresLogin: false}] }],
    "/v1/providers/local/models": [{ models: [{ id: "m", name: "M", metadata: {} }] }],
    "/v1/sessions": [session, session],
    "/v1/chat/stop": [{ stopping: true }],
    "/v1/chat": [delayed, { reply: "Nytt svar", error: null }],
  });
  await ready;
  elements.repository.value = "repo";
  elements.repository.emit("change");
  await elements.start.emit("click");
  elements.message.value = "Första";
  const pending = elements["chat-form"].emit("submit");
  await elements.start.emit("click");
  elements.message.value = "Andra";
  await elements["chat-form"].emit("submit");
  release({ reply: "Gammalt svar", error: null });
  await pending;
  assert.equal(calls.filter(call => call.url === "/v1/chat").length, 2);
  assert.equal(elements.conversation.children[1].children[1].textContent, "Nytt svar");
  assert.equal(elements.conversation.children.length, 2);
});

test("reuses a login already started by another client", async () => {
  const { elements, calls, ready } = harness([{ models: [{ id: "shared", name: "Shared", metadata: {} }] }], {
    "/v1/providers/copilot-2c8-grounded/login": [{ status: "pending" }, { status: "ready" }],
  });
  await ready;
  assert.equal(elements.model.value, "shared");
  assert.equal(calls.filter(call => call.url.endsWith("/login") && call.options.method === "POST").length, 0);
});

test("changing repository discards an in-flight reply", async () => {
  let release;
  const delayed = new Promise(resolve => { release = resolve; });
  const { elements, ready } = harness([], {
    "/v1/providers": [{ providers: [{id: "local", enabled: true, requiresLogin: false}] }],
    "/v1/providers/local/models": [{ models: [{ id: "m", name: "M", metadata: {} }] }],
    "/v1/sessions": [{ sessionId: "session", provider: "local", model: "m" }],
    "/v1/chat": [delayed],
  });
  await ready;
  elements.repository.value = "first";
  elements.repository.emit("change");
  await elements.start.emit("click");
  elements.message.value = "Hej";
  const pending = elements["chat-form"].emit("submit");
  assert.equal(elements.send.disabled, true);
  elements.repository.value = "second";
  elements.repository.emit("change");
  release({ reply: "Gammalt svar", error: null });
  await pending;
  assert.equal(elements.conversation.children.length, 0);
  // The new choices can start a chat, with the first message.
  assert.equal(elements.send.disabled, false);
});

test("model fetch failure and empty list keep chat disabled and permit retry", async () => {
  const { elements, ready } = harness([
    { error: "Modellerna kunde inte hämtas" },
    { models: [] },
    { models: [{ id: "retry-id", name: "Retry Model", metadata: {} }] },
  ]);
  await ready;
  elements.repository.value = "repo";
  await elements.login.emit("click");
  assert.equal(elements.start.disabled, true);
  assert.equal(elements["models-status"].textContent, "Modellerna kunde inte hämtas");
  assert.equal(elements["retry-models"].hidden, false);
  await elements["retry-models"].emit("click");
  assert.match(elements["models-status"].textContent, /Inga tillgängliga/);
  assert.equal(elements.start.disabled, true);
  await elements["retry-models"].emit("click");
  assert.equal(elements.model.value, "retry-id");
  assert.equal(elements.start.disabled, false);
  assert.equal(elements["retry-models"].hidden, true);
});

test("show all received metadata for the selected model", async () => {
  const first = { id: "first", billing: { multiplier: 0, tokenPrices: { inputPrice: 1.25 } }, metadata: { example: "<b>text</b>" } };
  const second = { id: "second", capabilities: { supports: { vision: true } }, custom: { nested: [1, 2] } };
  const { elements, ready } = harness([{ models: [
    { id: "first", name: "First", metadata: first },
    { id: "second", name: "Second", metadata: second }
  ] }]);
  await ready;
  await elements.login.emit("click");
  assert.deepEqual(JSON.parse(elements["model-details"].textContent), first);
  assert.equal(elements["model-details-container"].hidden, false);
  elements.model.value = "second";
  elements.model.emit("change");
  assert.deepEqual(JSON.parse(elements["model-details"].textContent), second);
  elements.model.value = "";
  elements.model.emit("change");
  assert.equal(elements["model-details-container"].hidden, true);
  assert.equal(elements["model-details"].textContent, "");
});

const question = (id, tool, destructive = false) => ({ sessionId: "session", reply: "", error: null,
  approval: { id, tool, arguments: { title: "<ny>" }, destructive, expiresInSeconds: 600 } });
const settled = () => new Promise(resolve => setImmediate(resolve));
const cards = elements => elements.conversation.children
  .filter(item => item.className === "message approval");

async function localChat(extraReplies) {
  const session = { sessionId: "session", provider: "local", model: "m" };
  const run = harness([], {
    "/v1/providers": [{ providers: [{id: "local", enabled: true, requiresLogin: false}] }],
    "/v1/providers/local/models": [{ models: [{ id: "m", name: "M", metadata: {} }] }],
    "/v1/sessions": [session, session],
    ...extraReplies,
  });
  await run.ready;
  run.elements.repository.value = "repo";
  run.elements.repository.emit("change");
  await run.elements.start.emit("click");
  run.elements.message.value = "Ändra";
  return run;
}

test("the card says what is changed, and the answer is written below it", async () => {
  const id = "cccccccc-cccc-4ccc-8ccc-cccccccccc09";
  const { elements } = await localChat({
    "/v1/chat": [{ sessionId: "session", reply: "", error: null, approval: { id, tool: "move_canvas_vertices",
      arguments: { modelId: "m", vertices: [{}, {}, {}] }, modelTitle: "Översikt sälj", destructive: false,
      sessionApprovable: false, expiresInSeconds: 600 } }],
    [`/v1/approvals/${id}`]: [{ reply: "Klart", error: null }],
  });
  const pending = elements["chat-form"].emit("submit");
  await settled();
  const [card] = cards(elements);
  const [, summary, , approve] = card.children;
  assert.match(summary.textContent, /^Flytta 3 symboler i modellen "Översikt sälj"\./);
  approve.emit("click");
  await pending;
  assert.equal(card.children.length, 5);
  const note = elements.conversation.children.find(item => item.className === "approval-note");
  assert.equal(note.textContent, "Godkänt.");
  assert.ok(elements.conversation.children.indexOf(note) === elements.conversation.children.indexOf(card) + 1);
});

test("each change waits for the user's approval or denial", async () => {
  const [first, second] = ["cccccccc-cccc-4ccc-8ccc-cccccccccc01", "cccccccc-cccc-4ccc-8ccc-cccccccccc02"];
  const { elements, calls } = await localChat({
    "/v1/chat": [question(first, "update_titles")],
    [`/v1/approvals/${first}`]: [question(second, "delete_model", true)],
    [`/v1/approvals/${second}`]: [{ reply: "Klart", error: null }],
  });
  const pending = elements["chat-form"].emit("submit");
  await settled();
  assert.equal(JSON.parse(calls.find(call => call.url === "/v1/chat").options.body).interactiveApproval, true);
  assert.equal(elements["chat-status"].textContent, "Väntar på din bekräftelse.");
  assert.equal(calls.filter(call => call.url.startsWith("/v1/approvals/")).length, 0);
  const [card] = cards(elements);
  const [, summary, details, approve] = card.children;
  assert.match(summary.textContent, /update_titles/);
  assert.doesNotMatch(summary.textContent, /kan inte ångras/);
  assert.equal(details.textContent, JSON.stringify({ title: "<ny>" }, null, 2));
  approve.emit("click");
  await settled();
  const [, warning, , , deny] = cards(elements)[1].children;
  assert.match(warning.textContent, /delete_model.*kan inte ångras/);
  // A second click on an answered card does not answer the next question.
  approve.emit("click");
  await settled();
  assert.equal(calls.filter(call => call.url.startsWith("/v1/approvals/")).length, 1);
  deny.emit("click");
  await pending;
  assert.deepEqual(calls.filter(call => call.url.startsWith("/v1/approvals/"))
    .map(call => JSON.parse(call.options.body)),
  [{ sessionId: "session", approve: true }, { sessionId: "session", approve: false }]);
  assert.equal(elements.conversation.children.at(-1).children[1].textContent, "Klart");
  assert.equal(elements.send.disabled, false);
});

test("starting a new chat stops the answer and denies the open question", async () => {
  const id = "cccccccc-cccc-4ccc-8ccc-cccccccccc03";
  const { elements, calls } = await localChat({
    "/v1/chat/stop": [{ stopping: true }],
    "/v1/chat": [question(id, "update_titles")],
    [`/v1/approvals/${id}`]: [{ reply: "Gammalt svar", error: null }],
  });
  const pending = elements["chat-form"].emit("submit");
  await settled();
  await elements.start.emit("click");
  await pending;
  const answer = calls.find(call => call.url === `/v1/approvals/${id}`);
  assert.equal(JSON.parse(answer.options.body).approve, false);
  const stop = calls.findIndex(call => call.url === "/v1/chat/stop");
  assert.deepEqual(JSON.parse(calls[stop].options.body), { sessionId: "session" });
  assert.ok(stop < calls.indexOf(answer));
  assert.equal(elements.conversation.children.length, 0);
  assert.equal(elements.send.disabled, false);
});

test("an expired confirmation is reported and the chat stays usable", async () => {
  const id = "cccccccc-cccc-4ccc-8ccc-cccccccccc04";
  const { elements } = await localChat({
    "/v1/chat": [question(id, "update_titles")],
    [`/v1/approvals/${id}`]: [{ error: "Bekräftelsen har gått ut." }],
  });
  const pending = elements["chat-form"].emit("submit");
  await settled();
  cards(elements)[0].children[3].emit("click");
  await pending;
  assert.equal(elements["chat-status"].textContent, "Bekräftelsen har gått ut.");
  assert.equal(elements.send.disabled, false);
});

test("an unanswered question is denied at expiry and the final reply is shown", async () => {
  const id = "cccccccc-cccc-4ccc-8ccc-cccccccccc05";
  const { elements, calls, timers } = await localChat({
    "/v1/chat": [question(id, "update_titles")],
    [`/v1/approvals/${id}`]: [{ reply: "Inget ändrades", error: null,
      approvals: [{ tool: "update_titles", decision: "timedOut" }] }],
  });
  const pending = elements["chat-form"].emit("submit");
  await settled();
  assert.equal(timers.size, 1);
  [...timers.values()][0]();
  await pending;
  assert.equal(timers.size, 0);
  assert.equal(JSON.parse(calls.at(-1).options.body).approve, false);
  assert.equal(elements.conversation.children.at(-1).children[1].textContent,
    "update_titles: inget svar i tid");
});

test("closing the page denies the open question with a request that outlives it", async () => {
  const id = "cccccccc-cccc-4ccc-8ccc-cccccccccc06";
  const { elements, calls, windowHandlers } = await localChat({
    "/v1/chat/stop": [{ stopping: true }],
    "/v1/chat": [question(id, "update_titles")],
    [`/v1/approvals/${id}`]: [{ reply: "Nekat", error: null }],
  });
  const pending = elements["chat-form"].emit("submit");
  await settled();
  windowHandlers.pagehide();
  await pending;
  assert.equal(JSON.parse(calls.at(-1).options.body).approve, false);
  assert.equal(calls.at(-1).options.keepalive, true);
});

test("a failure after an approval warns that 2c8 may have changed", async () => {
  const id = "cccccccc-cccc-4ccc-8ccc-cccccccccc07";
  const { elements } = await localChat({
    "/v1/chat": [question(id, "delete_model", true)],
    [`/v1/approvals/${id}`]: [{ error: "Modellen svarade inte" }],
  });
  const pending = elements["chat-form"].emit("submit");
  await settled();
  cards(elements)[0].children[3].emit("click");
  await pending;
  assert.match(elements.conversation.children.at(-1).children[1].textContent,
    /delete_model.*Kontrollera i 2c8/);
  assert.equal(elements["chat-status"].textContent, "Modellen svarade inte");
});

test("the stop button ends the answer and shows what the agent reports", async () => {
  const id = "cccccccc-cccc-4ccc-8ccc-cccccccccc08";
  const { elements, calls } = await localChat({
    "/v1/chat/stop": [{ stopping: true }],
    "/v1/chat": [question(id, "update_titles")],
    [`/v1/approvals/${id}`]: [{ reply: "Svaret avbröts.", error: null }],
  });
  const pending = elements["chat-form"].emit("submit");
  await settled();
  assert.equal(elements.stop.hidden, false);
  await elements.stop.emit("click");
  await pending;
  const urls = calls.map(call => call.url);
  assert.ok(urls.indexOf("/v1/chat/stop") < urls.indexOf(`/v1/approvals/${id}`));
  assert.equal(JSON.parse(calls.at(-1).options.body).approve, false);
  assert.equal(elements.conversation.children.at(-1).children[1].textContent, "Svaret avbröts.");
  assert.equal(elements.stop.hidden, true);
  assert.equal(elements.send.disabled, false);
});

test("a failed stop leaves the open question and the button usable", async () => {
  const id = "cccccccc-cccc-4ccc-8ccc-cccccccccc09";
  const { elements, calls } = await localChat({
    "/v1/chat/stop": [{ error: "Det finns inget pågående svar att avbryta." }],
    "/v1/chat": [question(id, "update_titles")],
    [`/v1/approvals/${id}`]: [{ reply: "Klart", error: null }],
  });
  const pending = elements["chat-form"].emit("submit");
  await settled();
  await elements.stop.emit("click");
  assert.equal(elements.stop.disabled, false);
  assert.match(elements["chat-status"].textContent, /inget pågående/);
  assert.equal(calls.filter(call => call.url === `/v1/approvals/${id}`).length, 0);
  cards(elements)[0].children[4].emit("click");
  await pending;
});

test("a question that arrives after stop was pressed is denied without being shown", async () => {
  const id = "cccccccc-cccc-4ccc-8ccc-cccccccccc10";
  let release;
  const delayed = new Promise(resolve => { release = resolve; });
  const { elements, calls } = await localChat({
    "/v1/chat/stop": [{ stopping: true }],
    "/v1/chat": [delayed],
    [`/v1/approvals/${id}`]: [{ reply: "Svaret avbröts.", error: null }],
  });
  const pending = elements["chat-form"].emit("submit");
  await settled();
  await elements.stop.emit("click");
  release(question(id, "update_titles"));
  await pending;
  assert.equal(cards(elements).length, 0);
  assert.equal(JSON.parse(calls.at(-1).options.body).approve, false);
});

test("a late stop reply does not answer the next question", async () => {
  const id = "cccccccc-cccc-4ccc-8ccc-cccccccccc11";
  let release;
  const lateStop = new Promise(resolve => { release = resolve; });
  const { elements, calls } = await localChat({
    "/v1/chat/stop": [lateStop],
    "/v1/chat": [{ reply: "Först", error: null }, question(id, "update_titles")],
    [`/v1/approvals/${id}`]: [{ reply: "Klart", error: null }],
  });
  const first = elements["chat-form"].emit("submit");
  const stopping = elements.stop.emit("click");
  await first;
  elements.message.value = "Nästa";
  const second = elements["chat-form"].emit("submit");
  await settled();
  release({ stopping: true });
  await stopping;
  assert.equal(calls.filter(call => call.url === `/v1/approvals/${id}`).length, 0);
  cards(elements)[0].children[3].emit("click");
  await second;
});

const approvable = (id, sessionApproval = false) => ({ sessionId: "session", reply: "", error: null,
  sessionApproval, approval: { id, tool: "update_titles", arguments: {}, destructive: false,
    sessionApprovable: true, expiresInSeconds: 600 } });

test("a change can be approved for the whole session and revoked again", async () => {
  const id = "cccccccc-cccc-4ccc-8ccc-cccccccccc20";
  const { elements, calls } = await localChat({
    "/v1/chat": [approvable(id)],
    [`/v1/approvals/${id}`]: [{ reply: "Klart", error: null, sessionApproval: true,
      approvals: [{ tool: "update_titles", decision: "approved", bySession: true }] }],
    "/v1/session/approval/revoke": [{ revoked: true }],
  });
  const pending = elements["chat-form"].emit("submit");
  await settled();
  const [, summary, , approve, all, deny] = cards(elements)[0].children;
  assert.deepEqual([approve.textContent, all.textContent, deny.textContent],
    ["Godkänn", "Godkänn alla ändringar i sessionen", "Neka"]);
  assert.match(summary.textContent, /inte om (några )?fler/);
  all.emit("click");
  await pending;
  const answer = calls.find(call => call.url === `/v1/approvals/${id}`);
  assert.deepEqual(JSON.parse(answer.options.body),
    { sessionId: "session", approve: true, forSession: true });
  assert.equal(elements["session-approval"].hidden, false);
  assert.match(elements.conversation.children.at(-1).children[1].textContent,
    /godkänt automatiskt för sessionen/);
  await elements["revoke-approval"].emit("click");
  assert.equal(elements["session-approval"].hidden, true);
  assert.deepEqual(JSON.parse(calls.at(-1).options.body), { sessionId: "session" });
});

test("a call that must be approved alone offers no approval for the session", async () => {
  const id = "cccccccc-cccc-4ccc-8ccc-cccccccccc21";
  const { elements, calls } = await localChat({
    "/v1/chat": [question(id, "delete_model", true)],
    [`/v1/approvals/${id}`]: [{ reply: "Klart", error: null }],
  });
  const pending = elements["chat-form"].emit("submit");
  await settled();
  const buttons = cards(elements)[0].children.map(item => item.textContent);
  assert.equal(buttons.includes("Godkänn alla ändringar i sessionen"), false);
  cards(elements)[0].children[3].emit("click");
  await pending;
  assert.equal("forSession" in JSON.parse(calls.at(-1).options.body), false);
});

test("leaving a chat ends its approval for the session", async () => {
  const id = "cccccccc-cccc-4ccc-8ccc-cccccccccc22";
  const { elements, calls } = await localChat({
    "/v1/chat": [approvable(id)],
    [`/v1/approvals/${id}`]: [{ reply: "Klart", error: null, sessionApproval: true }],
    "/v1/session/approval/revoke": [{ revoked: true }],
  });
  const pending = elements["chat-form"].emit("submit");
  await settled();
  cards(elements)[0].children[4].emit("click");
  await pending;
  await elements.start.emit("click");
  assert.equal(elements["session-approval"].hidden, true);
  assert.equal(calls.filter(call => call.url === "/v1/session/approval/revoke").length, 1);
});

test("a failed turn warns that automatically approved changes may have run", async () => {
  for (const [reply, expected] of [
    // The agent's report names what ran.
    [{ error: "Modellen svarade inte", sessionApproval: true,
      approvals: [{ tool: "reuse_symbol", decision: "approved", bySession: true }] },
      /update_titles, reuse_symbol/],
    // Without a report, say that more may have run.
    [null, /update_titles.*godkänts för sessionen kan också/],
  ]) {
    const id = "cccccccc-cccc-4ccc-8ccc-cccccccccc23";
    const { elements } = await localChat({
      "/v1/chat": [approvable(id)],
      // A missing reply stands for a lost connection.
      [`/v1/approvals/${id}`]: reply ? [reply] : [],
    });
    const pending = elements["chat-form"].emit("submit");
    await settled();
    cards(elements)[0].children[4].emit("click");
    await pending;
    assert.match(elements.conversation.children.at(-1).children[1].textContent, expected);
  }
});

async function sessionApprovedChat(extraReplies = {}) {
  const id = "cccccccc-cccc-4ccc-8ccc-cccccccccc24";
  const run = await localChat({
    "/v1/chat": [approvable(id), { error: "Unauthorized", status: 401 }],
    [`/v1/approvals/${id}`]: [{ reply: "Klart", error: null, sessionApproval: true }],
    "/v1/session/approval/revoke": [{ revoked: true }],
    ...extraReplies,
  });
  const pending = run.elements["chat-form"].emit("submit");
  await settled();
  cards(run.elements)[0].children[4].emit("click");
  await pending;
  const revocations = () =>
    run.calls.filter(call => call.url === "/v1/session/approval/revoke");
  return { ...run, revocations };
}

test("closing the page ends the session approval", async () => {
  const closed = await sessionApprovedChat();
  closed.windowHandlers.pagehide();
  assert.equal(closed.revocations().length, 1);
  assert.equal(closed.revocations()[0].options.keepalive, true);
  assert.equal(closed.elements["session-approval"].hidden, true);
});

test("a rejected request warns about nothing and the banner follows the agent", async () => {
  const run = await sessionApprovedChat({
    "/v1/session/approval?sessionId=session": [{ sessionId: "session", active: false }],
  });
  const shown = run.elements.conversation.children.length;
  run.elements.message.value = "Igen";
  await run.elements["chat-form"].emit("submit");
  await settled();
  // Only the user's own message is added.
  assert.equal(run.elements.conversation.children.length, shown + 1);
  assert.equal(run.elements["session-approval"].hidden, true);
});

test("a chat left while its approval fails to arrive still revokes it", async () => {
  const id = "cccccccc-cccc-4ccc-8ccc-cccccccccc25";
  let fail;
  const { elements, calls } = await localChat({
    "/v1/chat": [approvable(id)],
    [`/v1/approvals/${id}`]: [new Promise(resolve => { fail = resolve; })],
    "/v1/chat/stop": [{ stopping: true }],
    "/v1/session/approval/revoke": [{ revoked: false }, { revoked: true }],
  });
  const pending = elements["chat-form"].emit("submit");
  await settled();
  cards(elements)[0].children[4].emit("click");
  await settled();
  await elements.start.emit("click");
  fail({ error: "Modellen svarade inte", status: 503 });
  await pending;
  assert.equal(calls.filter(call => call.url === "/v1/session/approval/revoke").length, 2);
});

test("a local model is warmed up with the chosen level, which a new chat keeps", async () => {
  const metadata = { supportedReasoningEfforts: ["off", "on"], defaultReasoningEffort: "on" };
  const { elements, calls, ready } = harness([], {
    "/v1/providers": [{ providers: [{id: "ollama", enabled: true, requiresLogin: false}] }],
    "/v1/providers/ollama/models": [{ models: [{ id: "m", name: "M", metadata }] }],
    "/v1/sessions": [{ sessionId: "first", provider: "ollama", model: "m" },
      { sessionId: "second", provider: "ollama", model: "m" }],
    "/v1/chat/warmup": [{ warming: true }, { warming: true }, { warming: true },
      { warming: true }],
    "/v1/chat": [{ reply: "Klart", error: null }],
  });
  await ready;
  const warmed = () => calls.filter(call => call.url === "/v1/chat/warmup")
    .map(call => JSON.parse(call.options.body));
  elements.repository.value = "repo";
  elements.repository.emit("change");
  await elements.start.emit("click");
  assert.deepEqual(warmed(), [{ sessionId: "first" }]);
  elements.reasoning.value = "off";
  await elements.reasoning.emit("change");
  assert.deepEqual(warmed().at(-1), { sessionId: "first", reasoningEffort: "off" });
  await elements.start.emit("click");
  assert.equal(elements.reasoning.value, "off");
  assert.deepEqual(warmed().at(-1), { sessionId: "second", reasoningEffort: "off" });
  // The agent holds it back until the answer in progress is done.
  elements.message.value = "Hej";
  const answered = elements["chat-form"].emit("submit");
  elements.reasoning.value = "on";
  await elements.reasoning.emit("change");
  assert.deepEqual(warmed().at(-1), { sessionId: "second", reasoningEffort: "on" });
  await answered;
});

test("a reasoning level is offered only for a model that lists levels", async () => {
  for (const [metadata, offered] of [
    [{ supportedReasoningEfforts: ["low", "medium", "<b>"], defaultReasoningEffort: "medium" },
      ["Modellens standard (medium)", "low", "medium"]],
    [{}, null],
    [{ supportedReasoningEfforts: ["off", "on", "low"], defaultReasoningEffort: "on" },
      ["Modellens standard (på)", "av", "på", "low"]],
  ]) {
    const { elements, calls, ready } = harness([], {
      "/v1/providers": [{ providers: [{id: "local", enabled: true, requiresLogin: false}] }],
      "/v1/providers/local/models": [{ models: [{ id: "m", name: "M", metadata }] }],
      "/v1/sessions": [{ sessionId: "session", provider: "local", model: "m" }],
      "/v1/chat": [{ reply: "Ett", error: null }, { reply: "Två", error: null }],
    });
    await ready;
    elements.repository.value = "repo";
    elements.repository.emit("change");
    await elements.start.emit("click");
    assert.equal(elements["reasoning-container"].hidden, !offered);
    if (offered) {
      assert.deepEqual(elements.reasoning.children.map(item => item.textContent), offered);
    }
    const sent = () => JSON.parse(calls.filter(call => call.url === "/v1/chat").at(-1).options.body);
    elements.message.value = "Ett";
    await elements["chat-form"].emit("submit");
    // A model that can be steered starts on "low"; one that cannot gets no level.
    assert.equal(sent().reasoningEffort, offered ? "low" : undefined);
    assert.equal(calls.some(call => call.url === "/v1/chat/warmup"), false);
    elements.reasoning.value = "";
    elements.message.value = "Två";
    await elements["chat-form"].emit("submit");
    assert.equal("reasoningEffort" in sent(), false);
  }
});

test("progress is shown while the answer runs and cleared when it ends", async () => {
  let answer;
  const progress = "/v1/chat/progress?sessionId=session";
  const { elements, calls, intervals } = await localChat({
    "/v1/chat": [new Promise(resolve => { answer = resolve; })],
    [progress]: [
      { running: true, phase: null, tool: null, seconds: 0, count: 0, steps: [] },
      { running: true, phase: "model", tool: null, seconds: 8, count: 1,
        steps: [{ tool: "search_symbols" }] },
      { running: true, phase: "tool", tool: "update_titles", seconds: 1, count: 22,
        steps: [{ tool: "search_symbols", failed: true }] },
      { error: "offline" },
    ],
  });
  const pending = elements["chat-form"].emit("submit");
  await settled();
  const [poll] = intervals.values();
  await poll();
  assert.equal(elements["chat-progress"].textContent, "Förbereder svaret …");
  await poll();
  assert.equal(elements["chat-progress"].textContent,
    "Steg 2: väntar på modellen (8 s). Anrop: search_symbols.");
  await poll();
  assert.equal(elements["chat-progress"].textContent,
    "Steg 23: kör update_titles (1 s). Anrop: …, search_symbols (misslyckades).");
  // A failed poll changes nothing.
  await poll();
  assert.match(elements["chat-progress"].textContent, /kör update_titles/);
  assert.equal(elements["chat-status"].textContent, "JAIne arbetar …");
  answer({ reply: "Klart", error: null });
  await pending;
  assert.equal(elements["chat-progress"].textContent, "");
  assert.equal(intervals.size, 0);
  assert.equal(calls.filter(call => call.url === progress).length, 4);
});

test("the answer appears while it is written and gives way to the finished one", async () => {
  let answer;
  const progress = "/v1/chat/progress?sessionId=session";
  const writing = { running: true, phase: "model", tool: null, seconds: 4, count: 0, steps: [] };
  const { elements, intervals } = await localChat({
    "/v1/chat": [new Promise(resolve => { answer = resolve; })],
    [progress]: [
      { ...writing, thinking: true },
      { ...writing, draft: "<b>Det finns" },
      { ...writing, draft: "<b>Det finns två" },
      { ...writing, draft: "<b>Det finns två roller" },
    ],
  });
  const draft = elements["chat-draft"];
  const pending = elements["chat-form"].emit("submit");
  await settled();
  const [poll] = intervals.values();
  await poll();
  assert.equal(elements["chat-progress"].textContent, "Steg 1: modellen tänker (4 s).");
  assert.equal(draft.hidden, true);
  await poll();
  assert.equal(elements["chat-progress"].textContent, "Steg 1: skriver svaret (4 s).");
  assert.deepEqual([draft.hidden, draft.textContent], [false, "<b>Det finns"]);
  // A reader who has scrolled up stays there; at the end the draft is followed.
  Object.assign(draft, { scrollHeight: 500, clientHeight: 100, scrollTop: 40 });
  await poll();
  assert.equal(draft.textContent, "<b>Det finns två");
  assert.equal(draft.scrollTop, 40);
  Object.assign(draft, { scrollTop: 400 });
  await poll();
  assert.equal(draft.scrollTop, 500);
  answer({ reply: "Det finns två roller.", error: null });
  await pending;
  assert.deepEqual([draft.hidden, draft.textContent], [true, ""]);
});

test("a chat that has been left is not asked about its progress", async () => {
  let answer;
  const { elements, calls, intervals } = await localChat({
    "/v1/chat": [new Promise(resolve => { answer = resolve; })],
    "/v1/chat/stop": [{ stopping: true }],
  });
  const pending = elements["chat-form"].emit("submit");
  await settled();
  const [poll] = intervals.values();
  elements.repository.emit("change");
  await poll();
  assert.equal(calls.some(call => call.url.startsWith("/v1/chat/progress")), false);
  answer({ reply: "Klart", error: null });
  await pending;
  assert.equal(intervals.size, 0);
});

test("a start with saved settings connects by itself without opening the settings", async () => {
  const { elements, calls, ready } = harness([], { ...localProvider(),
    "/health": [{ modelm8ProcessConnected: false, modelm8Process: { state: "starting" } },
      { modelm8ProcessConnected: true }],
    "/simple/chats?repositoryId=": [{ saving: false, chats: [] }],
    "/v1/settings": [{ twoC8: { baseUrl: "https://example.test/mt-backend" } }],
  });
  await ready;
  await settled();
  await settled();
  assert.equal(calls.some(call => call.url === "/simple/connect"), false);
  assert.equal(elements.repository.children.length, 2);
  assert.equal(elements["connect-hint"].hidden, true);
  assert.equal(elements["base-url"].value, "https://example.test/mt-backend");
});

test("saved settings that failed can be changed or forgotten in the settings", async () => {
  let opened = 0;
  const failed = { modelm8ProcessConnected: false, modelm8Process: { state: "failed" } };
  const { elements, calls, ready } = harness([], { ...localProvider(),
    "/health": [failed],
    "/simple/chats?repositoryId=": [{ saving: false, chats: [] }],
    "/v1/settings/2c8": [{ status: "saved", appliesAfterRestart: true }],
    "/v1/settings": [{ twoC8: {} }, { status: "forgotten" }],
  });
  elements.settings.showModal = () => { opened++; };
  await ready;
  await settled();
  assert.equal(opened, 1);
  assert.match(elements["connect-status"].textContent, /misslyckades/);
  assert.equal(elements["save-settings"].hidden, false);
  elements["base-url"].value = " https://example.test/mt ";
  elements["api-key"].value = "new-key";
  await elements["save-settings"].emit("click");
  const put = calls.find(call => call.url === "/v1/settings/2c8");
  assert.equal(put.options.method, "PUT");
  assert.deepEqual(JSON.parse(put.options.body),
    { baseUrl: "https://example.test/mt", allowWrites: false, apiKey: "new-key" });
  assert.equal(elements["api-key"].value, "");
  // Without a key typed, none is sent, so the agent keeps the saved one.
  await elements["save-settings"].emit("click");
  assert.equal("apiKey" in JSON.parse(calls.filter(call => call.url === "/v1/settings/2c8")[1]?.options.body ?? "{}"), false);
});

test("a start that waits for the key opens the settings", async () => {
  let opened = 0;
  const { elements, ready } = harness([], { ...localProvider(),
    "/simple/chats?repositoryId=": [{ saving: false, chats: [] }] });
  elements.settings.showModal = () => { opened++; };
  await ready;
  await settled();
  assert.equal(opened, 1);
});

test("the choices give way to a summary of the chat, and a new chat brings them back", async () => {
  const { elements, ready } = harness([], { ...localProvider(),
    "/simple/chats?repositoryId=": [{ saving: false, chats: [] }],
    [listing]: [{ saving: false, chats: [] }, { saving: false, chats: [] }],
    "/v1/sessions": [{ sessionId: "session", provider: "local", model: "m" }],
  });
  await ready;
  await choose(elements);
  await elements.start.emit("click");
  await settled();
  assert.equal(elements["setup-notes"].hidden, true);
  assert.equal(elements["session-summary"].hidden, false);
  assert.match(elements["session-summary"].textContent, /Testrepo · local · m/);
  elements["new-chat"].classList = { remove() {} };
  await elements["new-chat"].emit("click");
  assert.equal(elements["setup-notes"].hidden, false);
  assert.equal(elements["session-summary"].hidden, true);
  // The repository and model are still chosen, so the next chat can start with a message.
  assert.equal(elements.message.disabled, false);
});

test("Enter sends the message and Shift+Enter does not", async () => {
  const { elements, ready } = harness([], localProvider());
  await ready;
  let submitted = 0;
  elements["chat-form"].requestSubmit = () => { submitted++; };
  elements.send.disabled = false;
  const press = shiftKey => elements.message.handlers.keydown(
    { key: "Enter", shiftKey, preventDefault() {} });
  press(true);
  assert.equal(submitted, 0);
  press(false);
  assert.equal(submitted, 1);
  elements.send.disabled = true;
  press(false);
  assert.equal(submitted, 1);
});

test("a saved chat opens from a click on its row but not from its buttons", async () => {
  const { elements, calls, ready } = harness([], { ...localProvider(),
    "/simple/chats?repositoryId=": [{ saving: true, chats: [] }],
    [listing]: [{ saving: true, chats: [savedChat] }],
    "/simple/chats/chat/open": [{ sessionId: "continued", provider: "local", model: "m",
      repositoryId: savedRepository, saving: true, turns: [] }],
  });
  await ready;
  await choose(elements);
  const [card] = elements["saved-chats"].children;
  await card.handlers.click({ target: { tagName: "BUTTON" } });
  assert.equal(calls.some(call => call.url.endsWith("/open")), false);
  await card.handlers.click({ target: { tagName: "STRONG" } });
  assert.equal(calls.filter(call => call.url.endsWith("/open")).length, 1);
});

test("the G1 analysis is started on the server, followed while it runs and shown from saved cards", async () => {
  const draft = {
    design: "# Utkast\n\n## Processkort (FÖRSLAG)\n\nplatshållare\n\n## CATALOG.md (skelett)\n\nkatalog",
    pilotArea: "Sales", pilotProcess: "Sales Practice", plannedAreas: ["Sales"],
    processRegister: [
      { title: "Sales Practice", sourceId: "src-1", file: "Processes/Sales Practice.docx" },
      { title: "Broken", sourceId: "src-1", file: "Processes/Broken.docx" }
    ]
  };
  const card = "Syfte: Sälja.\nÖverlämning: Order | Sälja | Leverera\nÖverlämning: Order | Sälja | Leverera";
  let cards = { status: 404, error: "missing" };
  const statuses = [
    { state: "running", done: 0, failed: 0, total: 2, current: "Sales Practice" },
    { state: "running", done: 1, failed: 0, total: 2, current: "Broken" },
    { state: "finished", done: 1, failed: 1, total: 2 }
  ];
  const { elements, context, calls, ready } = harness([], {
    __fetch: async (url, options) => {
      const method = options?.method || "GET";
      if (url.endsWith("/artifacts/G1-DRAFT-run.json")) return { revision: "r", text: JSON.stringify(draft) };
      if (url.endsWith("/artifacts/G1-CARDS-run.json")) return cards;
      if (url.endsWith("/ims/runs/run/analysis") && method === "POST") return { state: "running", done: 0, failed: 0, total: 2 };
      if (url.endsWith("/ims/runs/run/analysis")) {
        const next = statuses.length > 1 ? statuses.shift() : statuses[0];
        if (next.done === 1) {
          cards = { revision: "c", text: JSON.stringify({
            "Sales Practice": { status: "done", text: card },
            Broken: { status: "error", text: "modellen svarade inte" }
          }) };
        }
        return next;
      }
      return undefined;
    }
  });
  await ready;
  elements.repository.value = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
  elements.provider.value = "ollama";
  elements.model.value = "m";
  vm.runInNewContext(`
    activeProject = { id: "p", definition: { name: "P" } };
    activeRun = { id: "run", projectId: "p", phase: "g1", status: "in_progress", plan: { sourceId: "x" } };
  `, context);
  await vm.runInNewContext("g1AutoStart()", context);
  const start = calls.find(call => call.url.endsWith("/ims/runs/run/analysis") && call.options?.method === "POST");
  assert.deepEqual(JSON.parse(start.options.body), {
    repositoryId: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", provider: "ollama", model: "m"
  });
  // No browser-side chat sessions: the work is done by the agent.
  assert.equal(calls.some(call => call.url === "/v1/sessions" || call.url === "/v1/chat"), false);
  const design = elements["g1-design"].value;
  assert.match(design, /### Sales Practice/);
  assert.match(design, /Kunde inte analyseras/);
  assert.match(design, /## CATALOG\.md/);
  assert.doesNotMatch(design, /platshållare/);
  assert.match(elements["g1-auto-status"].textContent, /Klart: 1 av 2 processkort klara, 1 misslyckade/);
  assert.equal(elements["g1-auto-start"].disabled, false);
  assert.equal(elements["g1-auto-stop"].hidden, true);
  const rows = vm.runInNewContext("g1HandoffRows", context)(JSON.parse(cards.text));
  assert.equal(JSON.stringify(rows), JSON.stringify(["Order | Sälja | Leverera"]));
});

test("the G1 analysis refuses to start without a model and reports a refusal from the agent", async () => {
  const { elements, context, calls, ready } = harness([], {
    __fetch: async (url, options) => (
      url.endsWith("/analysis") && options?.method === "POST"
        ? { status: 409, error: "Analysen pågår redan" } : undefined)
  });
  await ready;
  vm.runInNewContext(`
    activeProject = { id: "p", definition: { name: "P" } };
    activeRun = { id: "run", projectId: "p", phase: "g1", status: "in_progress", plan: { sourceId: "x" } };
  `, context);
  await vm.runInNewContext("g1AutoStart()", context);
  assert.match(elements["g1-auto-status"].textContent, /Välj repository och modell/);
  assert.equal(calls.some(call => call.url.endsWith("/analysis")), false);
  elements.repository.value = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
  elements.model.value = "m";
  await vm.runInNewContext("g1AutoStart()", context);
  assert.match(elements["g1-auto-status"].textContent, /Analysen pågår redan/);
  assert.equal(elements["g1-auto-start"].disabled, false);
});

test("the folder browser fills the path from the agent's native dialog and handles a cancel", async () => {
  const answers = [{ path: "/Users/x/Foretag" }, { path: null }, { status: 503, error: "Mappväljaren kunde inte öppnas: x" }];
  const { elements, calls, ready } = harness([], {
    __fetch: async url => (url === "/v1/system/pick-folder" ? answers.shift() : undefined)
  });
  await ready;
  await elements["folder-browse"].emit("click");
  assert.equal(elements["folder-path"].value, "/Users/x/Foretag");
  assert.equal(calls.find(call => call.url === "/v1/system/pick-folder").options.method, "POST");
  await elements["folder-browse"].emit("click");
  assert.equal(elements["folder-path"].value, "/Users/x/Foretag");
  assert.match(elements["plan-import-status"].textContent, /Ingen mapp valdes/);
  await elements["folder-browse"].emit("click");
  assert.match(elements["plan-import-status"].textContent, /kunde inte öppnas/);
  assert.equal(elements["folder-browse"].disabled, false);
});

test("the handoff step fills repository, languages, document root and contract without typing", async () => {
  const draft = { setup: {
    repositoryName: "Acme IMS", primaryLocale: "sv_SE", secondaryLocale: "en_GB",
    documentRootKey: "acme-docs", documentRootValue: "file:///Users/x/Acme/"
  } };
  const cards = {
    "Sales Practice": { status: "done", text: "Överlämning: Order | Sälja | Leverera\nÖverlämning: Handoverdokument | Sälja (Managed Services) | Leverera — BEHÖVER BEKRÄFTAS\nÖverlämning: Rapport | Audit | Management review" }
  };
  const scope = { version: 2, projectId: "p", runId: "run", pilotArea: "Sälja", pilotProcess: "Sälja",
    plannedAreas: ["Sälja"], processRegister: [
      { title: "Sälja", sourceId: "00000000-0000-4000-8000-000000000001" },
      { title: "Leverera", sourceId: "00000000-0000-4000-8000-000000000001" }] };
  const design = `<!-- IMS-G1-SCOPE\n${JSON.stringify(scope)}\n-->\nDen granskade designen beskriver säljprocessen och leveransen.`;
  const repo = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
  const { elements, context, calls, ready } = harness([], {
    "/simple/repositories": [{ repositories: [{ id: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", name: "Annat" }, { id: repo, name: "Acme IMS" }] }],
    __fetch: async url => {
      if (url.endsWith("/artifacts/G1-DRAFT-run.json")) return { revision: "r", text: JSON.stringify(draft) };
      if (url.endsWith("/artifacts/G1-CARDS-run.json")) return { revision: "c", text: JSON.stringify(cards) };
      if (url.includes("/artifacts/G1-DESIGN.md/revisions/")) return { revision: "d", text: design };
      if (url.startsWith("/simple/repository-setup")) {
        return { languages: [{ id: "11111111-1111-4111-8111-111111111111", label: "Svenska" },
          { id: "22222222-2222-4222-8222-222222222222", label: "English" }],
        primaryAndSecondaryMatched: true, models: 0 };
      }
      return undefined;
    }
  });
  await ready;
  vm.runInNewContext(`
    activeProject = { id: "p", definition: { name: "P" } };
    activeRun = { id: "run", projectId: "p", phase: "handoff", status: "in_progress",
      plan: { sourceId: "00000000-0000-4000-8000-000000000001" }, sourceBaseline: [],
      gateEvidence: [{ gate: "g1", artifactName: "G1-DESIGN.md", artifactRevision: "d" }] };
  `, context);
  await vm.runInNewContext("ensureG2Repositories()", context);
  await new Promise(resolve => setImmediate(resolve));
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(elements["handoff-target-repository"].value, repo);
  assert.equal(elements["handoff-language-ids"].value,
    "11111111-1111-4111-8111-111111111111\n22222222-2222-4222-8222-222222222222");
  assert.equal(elements["handoff-root-key"].value, "acme-docs");
  assert.equal(elements["handoff-root-value"].value, "file:///Users/x/Acme/");
  assert.equal(elements["handoff-contract"].value, "Process: Sälja -> Leverera\nLeverabler: Order, Handoverdokument");
  assert.equal(elements["handoff-suggestion-note"].textContent, "");  // unmatched guesses are not listed
  assert.doesNotMatch(elements["handoff-autofill-status"].textContent, /Audit/);
  assert.equal(elements["handoff-summary"].children.length, 1);
  assert.match(elements["handoff-autofill-status"].textContent, /valdes automatiskt/);
  assert.match(elements["handoff-autofill-status"].textContent, /inga modeller/);
  // JAIne's own reading of the repository (no models) is the confirmation; nobody ticks anything.
  assert.equal(elements["handoff-repository-confirmed"].checked, true);
  assert.equal(elements["handoff-empty-confirmed"].checked, true);
  assert.match(elements["handoff-prepared"].textContent, /✓ Målrepository: .*finns och är tomt/);
  assert.match(elements["handoff-prepared"].textContent, /✓ Språk: Svenska och Engelska/);
  assert.match(elements["handoff-prepared"].textContent, /✓ Dokumentrot: .*file:\/\/\/Users\/x\/Acme\//);
  assert.match(elements["handoff-prepared"].textContent, /✓ Leveranser: 2 mellan 2 processer/);
  assert.doesNotMatch(elements["handoff-prepared"].textContent, /[0-9a-f]{8}-[0-9a-f]{4}-/);
  assert.match(elements["handoff-auto-status"].textContent, /är förberedd/);
  assert.equal(elements["handoff-auto-status"].dataset.busy, undefined);
  assert.equal(elements["handoff-adjust"].open, false);
  const setupCall = calls.find(call => call.url.startsWith("/simple/repository-setup"));
  assert.match(setupCall.url, /repositoryId=bbbbbbbb/);
  assert.equal(elements["handoff-primary-locale"].value, "sv_SE");
  assert.equal(elements["handoff-secondary-locale"].value, "en_GB");
});

test("a missing target repository can be created from the handoff step and is then filled in", async () => {
  const draft = { setup: {
    repositoryName: "Acme IMS", primaryLocale: "sv_SE", secondaryLocale: "en_GB",
    documentRootKey: "acme-docs", documentRootValue: "file:///Users/x/Acme/"
  } };
  const created = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
  const { elements, context, calls, ready } = harness([], {
    "/simple/repositories": [
      { repositories: [{ id: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", name: "Annat" }] },
      { repositories: [{ id: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", name: "Annat" }, { id: created, name: "Acme IMS" }] }
    ],
    __fetch: async (url, options) => {
      if (url.endsWith("/artifacts/G1-DRAFT-run.json")) return { revision: "r", text: JSON.stringify(draft) };
      if (url.endsWith("/artifacts/G1-CARDS-run.json")) return { status: 404, error: "missing" };
      if (url === "/simple/create-repository") return { id: created, name: "Acme IMS", created: true };
      if (url.startsWith("/simple/repository-setup")) {
        return { languages: [{ id: "11111111-1111-4111-8111-111111111111", label: "Svenska" }],
          primaryAndSecondaryMatched: true, models: 0 };
      }
      return undefined;
    }
  });
  await ready;
  vm.runInNewContext(`
    activeProject = { id: "p", definition: { name: "P" } };
    activeRun = { id: "run", projectId: "p", phase: "handoff", status: "in_progress", plan: { sourceId: "x" } };
  `, context);
  await vm.runInNewContext("ensureG2Repositories()", context);
  await new Promise(resolve => setImmediate(resolve));
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(elements["handoff-create-box"].hidden, false);
  assert.equal(elements["handoff-new-repository-name"].value, "Acme IMS");
  assert.equal(elements["handoff-primary-locale"].value, "sv_SE");
  assert.equal(elements["handoff-secondary-locale"].value, "en_GB");
  // No match: "create new" is chosen for the person, who is only asked for the name.
  assert.equal(elements["handoff-target-repository"].value, "__new__");
  assert.match(elements["handoff-prepared"].textContent, /Acme IMS. JAIne skapar det i 2c8 när du godkänner/);
  await vm.runInNewContext("createHandoffRepository()", context);
  const create = calls.find(call => call.url === "/simple/create-repository");
  assert.deepEqual(JSON.parse(create.options.body), { name: "Acme IMS", primaryLocale: "sv_SE", secondaryLocale: "en_GB" });
  assert.equal(elements["handoff-target-repository"].value, created);
  assert.equal(elements["handoff-create-box"].hidden, true);
  assert.equal(elements["handoff-repository-confirmed"].checked, true);
  assert.equal(elements["handoff-empty-confirmed"].checked, true);
  assert.equal(elements["handoff-language-ids"].value, "11111111-1111-4111-8111-111111111111");
  assert.match(elements["handoff-autofill-status"].textContent, /Repositoryt skapades/);
});

test("the G2 smoke fixture is refused until the repository is confirmed and cleanup ticks the removal box only when 2c8 reads back clean", async () => {
  const smoke = { calls: 0, status: "removed" };
  const { elements, context, calls, ready } = harness([], {
    __fetch: async (url, options) => {
      if (url.endsWith("/g2-smoke")) {
        smoke.calls += 1;
        return { status: smoke.status, steps: ["Rensade."], leftovers: ["symbol"] };
      }
      return undefined;
    }
  });
  await ready;
  vm.runInNewContext(`
    activeProject = { id: "p", definition: { name: "P" } };
    activeRun = { id: "run", projectId: "p", phase: "g2", status: "in_progress" };
  `, context);
  await elements["g2-smoke-create"].emit("click");
  assert.equal(smoke.calls, 0);
  assert.match(elements["g2-smoke-status"].textContent, /Bekräfta först/);
  smoke.status = "cleanup_incomplete";
  await elements["g2-smoke-cleanup"].emit("click");
  assert.equal(elements["g2-fixture-removed"].checked, false);
  assert.match(elements["g2-smoke-status"].textContent, /Kvar: symbol/);
  smoke.status = "removed";
  await elements["g2-smoke-cleanup"].emit("click");
  assert.equal(elements["g2-fixture-removed"].checked, true);
  assert.equal(JSON.parse(calls.filter(c => c.url.endsWith("/g2-smoke")).pop().options.body).action, "cleanup");
});

test("opening another project clears every workflow field and status of the previous one", async () => {
  const { elements, context, ready } = harness([], {
    "/v1/projects/b/ims/runs": [{ runs: [] }]
  });
  await ready;
  vm.runInNewContext(`activeProject = { id: "a", definition: { name: "A" } };`, context);
  elements["g1-design"].value = "A:s underlag";
  elements["pilot-review-notes"].value = "A:s anteckning";
  elements["expansion-reviewed"].checked = true;
  elements["g2-fixture-removed"].checked = true;
  elements["g1-auto-status"].textContent = "12 av 20 processkort klara";
  elements["folder-path"].value = "/Users/x/A";
  await vm.runInNewContext(`openProject({ id: "b", definition: { name: "B" } })`, context);
  assert.equal(elements["g1-design"].value, "");
  assert.equal(elements["pilot-review-notes"].value, "");
  assert.equal(elements["expansion-reviewed"].checked, false);
  assert.equal(elements["g2-fixture-removed"].checked, false);
  assert.equal(elements["g1-auto-status"].textContent, "");
  assert.equal(elements["folder-path"].value, "");
});

test("a project is deleted only after a second click and the library is refreshed", async () => {
  const { elements, context, calls, ready } = harness([], {
    __fetch: async (url, options) => {
      if (url === "/v1/projects/p" && options?.method === "DELETE") return { deleted: true };
      return undefined;
    }
  });
  await ready;
  vm.runInNewContext(`activeProject = { id: "p", definition: { name: "P" } };`, context);
  await elements["project-delete"].emit("click");
  assert.equal(calls.some(call => call.options?.method === "DELETE"), false);
  assert.match(elements["project-delete"].textContent, /Klicka igen/);
  await elements["project-delete"].emit("click");
  const del = calls.find(call => call.options?.method === "DELETE");
  assert.equal(del.url, "/v1/projects/p");
  assert.equal(vm.runInNewContext("activeProject", context), null);
  assert.equal(elements["project-library"].hidden, false);
});

test("the left panel can be hidden and shown with the button on a wide screen", async () => {
  const { elements, ready } = harness();
  await ready;
  await elements["sidebar-toggle"].emit("click");
  assert.match(elements.sidebar.className, /collapsed/);
  assert.equal(elements["sidebar-toggle"].attributes["aria-expanded"], "false");
  await elements["sidebar-toggle"].emit("click");
  assert.doesNotMatch(elements.sidebar.className, /collapsed/);
  assert.equal(elements["sidebar-toggle"].attributes["aria-expanded"], "true");
});

test("the handoff step suggests a repository from the project name when 2c8 has none and no plan setup was saved", async () => {
  const created = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
  const { elements, context, calls, ready } = harness([], {
    "/simple/repositories": [{ repositories: [] }, { repositories: [{ id: created, name: "Kundservice IMS" }] }],
    __fetch: async url => {
      if (url.includes("/artifacts/")) return { status: 404, error: "missing" };
      if (url === "/simple/create-repository") return { id: created, name: "Kundservice IMS", created: true };
      if (url.startsWith("/simple/repository-setup")) {
        return { languages: [{ id: "11111111-1111-4111-8111-111111111111", label: "Svenska" }],
          primaryAndSecondaryMatched: true, models: 0, found: 1 };
      }
      return undefined;
    }
  });
  await ready;
  vm.runInNewContext(`
    activeProject = { id: "p", definition: { name: "Kundservice" } };
    activeRun = { id: "run", projectId: "p", phase: "handoff", status: "in_progress", plan: { sourceId: "x" } };
  `, context);
  await vm.runInNewContext("ensureG2Repositories()", context);
  await new Promise(resolve => setImmediate(resolve));
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(elements["handoff-create-box"].hidden, false);
  assert.equal(elements["handoff-new-repository-name"].value, "Kundservice IMS");
  assert.equal(elements["handoff-target-repository"].value, "__new__");
  elements["handoff-primary-locale"].value = "en_GB";
  elements["handoff-secondary-locale"].value = "";
  await vm.runInNewContext("createHandoffRepository()", context);
  const body = JSON.parse(calls.find(call => call.url === "/simple/create-repository").options.body);
  assert.deepEqual(body, { name: "Kundservice IMS", primaryLocale: "en_GB" });
  assert.equal(elements["handoff-target-repository"].value, created);
  assert.equal(elements["handoff-language-ids"].value, "11111111-1111-4111-8111-111111111111");
  assert.match(elements["handoff-languages-summary"].textContent, /Svenska/);
});

test("deliverables text is read into rows, checked against the process register and summarised per process", async () => {
  const { context, elements, ready } = harness();
  await ready;
  const parse = vm.runInNewContext("parseDeliverables", context);
  const ok = parse("Process: sälja -> Leverera\nLeverabler: Handoverdokument, Leveransavtal\n\nProcess: Leverera → Fakturera\nLeverabler: Order",
    ["Sälja", "Leverera", "Fakturera"]);
  assert.equal(JSON.stringify(ok.problems), "[]");
  assert.equal(JSON.stringify(ok.rows.map(row => [row.businessObject, row.producerProcess, row.consumerProcess])),
    JSON.stringify([["Handoverdokument", "Sälja", "Leverera"], ["Leveransavtal", "Sälja", "Leverera"], ["Order", "Leverera", "Fakturera"]]));
  const bad = parse("Process: Sälja -> Okänd\nLeverabler: X\n\nBara text", ["Sälja"]);
  assert.match(bad.problems.join(" "), /"Okänd" finns inte i processregistret/);
  assert.match(bad.problems.join(" "), /Block 2/);
  vm.runInNewContext(`handoffRegisterTitles = ["Sälja", "Leverera"];`, context);
  elements["handoff-contract"].value = "Process: Sälja -> Leverera\nLeverabler: Avtal";
  vm.runInNewContext("renderHandoffSummary()", context);
  assert.equal(elements["handoff-contract-problems"].textContent, "");
  assert.equal(elements["handoff-summary"].children[0].children.length, 3); // header + two processes
});

test("the repository name agreed in G0 wins over the name derived from the folder", async () => {
  const draft = { setup: { repositoryName: "TechSeed IMS", primaryLocale: "en_GB", secondaryLocale: "sv_SE",
    documentRootKey: "k", documentRootValue: "file:///x/" } };
  const state = "Omfattning.\n\n## Målrepository (G0)\n- Avstämt namn: loop5_TechSeed IMS\n- Repository-ID och åtkomst verifieras i G2.\n";
  const { elements, context, ready } = harness([], {
    "/simple/repositories": [{ repositories: [{ id: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", name: "TechSeed IMS" }] }],
    __fetch: async url => {
      if (url.endsWith("/artifacts/G1-DRAFT-run.json")) return { revision: "r", text: JSON.stringify(draft) };
      if (url.endsWith("/artifacts/G1-CARDS-run.json")) return { status: 404, error: "missing" };
      if (url.includes("/artifacts/STATE.md/revisions/")) return { revision: "s", text: state };
      if (url.includes("/artifacts/G1-DESIGN.md/revisions/")) return { status: 404, error: "missing" };
      return undefined;
    }
  });
  await ready;
  vm.runInNewContext(`
    activeProject = { id: "p", definition: { name: "TechSeed" } };
    activeRun = { id: "run", projectId: "p", phase: "handoff", status: "in_progress", plan: { sourceId: "x" },
      sourceBaseline: [], gateEvidence: [{ gate: "g0", artifactName: "STATE.md", artifactRevision: "s" }] };
  `, context);
  await vm.runInNewContext("ensureG2Repositories()", context);
  await new Promise(resolve => setImmediate(resolve));
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(elements["handoff-target-repository"].value, "__new__");
  assert.equal(elements["handoff-new-repository-name"].value, "loop5_TechSeed IMS");
});

// ---------------------------------------------------------------------------
// AP4: the areas are built and checked by JAIne; the person only approves.
// ---------------------------------------------------------------------------
const expansionRepo = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
const expansionCheck = (tool, passed = true, exception = null) =>
  ({ tool, passed, result: "ok", exception, eventId: "aaaaaaaa-0000-4000-8000-000000000001" });

function expansionResult(overrides = {}) {
  return {
    plannedAreas: ["Support", "Sales"],
    areas: [
      { name: "Support", disposition: "completed",
        detailModelIds: ["11111111-1111-4111-8111-111111111111", "22222222-2222-4222-8222-222222222222"],
        overviewModelId: "33333333-3333-4333-8333-333333333333",
        modelReviews: [{ modelId: "11111111-1111-4111-8111-111111111111", check: expansionCheck("review_process_model") }],
        modelBreakdowns: [{ modelId: "11111111-1111-4111-8111-111111111111", check: expansionCheck("get_breakdowns") }],
        checks: [expansionCheck("verify_handoffs", false, "Inga överlämningar mellan pilotens processer; processerna är fristående."),
          expansionCheck("verify_document_links")],
        reason: "" },
      { name: "Sales", disposition: "outOfScope", detailModelIds: [], overviewModelId: null,
        modelReviews: [], modelBreakdowns: [], checks: [], reason: "Inga processdokument i G1-processregistret hör till området." }
    ],
    allPassed: true, problems: [], notes: ["Processen Avtala ligger i ingen planerad mapp och byggdes inte."],
    steps: ["Support: Översikten skapades."],
    ...overrides
  };
}

async function expansionHarness(result) {
  const polls = [];
  const { elements, context, calls, ready } = harness([], {
    __fetch: async (url, options) => {
      if (url.endsWith("/expansion-run")) {
        if (options?.method === "POST") { polls.push("start"); return { state: "running" }; }
        polls.push("poll");
        return polls.filter(item => item === "poll").length < 2
          ? { state: "running", message: "Bygger område 1 av 2: Support …" }
          : { state: "finished", result };
      }
      if (url.includes("/artifacts/EXPANSION-AUTO-")) return { status: 404, error: "missing" };
      return undefined;
    }
  });
  await ready;
  vm.runInNewContext(`
    activeProject = { id: "p", definition: { name: "P" } };
    activeRun = { id: "run", projectId: "p", phase: "expansion", status: "in_progress", revision: 1,
      targetRepositoryId: "${expansionRepo}", gateEvidence: [], decisions: [], generatedModels: [] };
    projectRuns = [activeRun];
    expansionDesignScope = { plannedAreas: ["Support", "Sales"] };
    globalThis.__saved = null;
    saveWorkflowArtifactCheckpoint = async (gate, name, artifact, options) => {
      globalThis.__saved = { gate, name, artifact, options };
      return { saved: { revision: "r" }, applied: true };
    };
  `, context);
  return { elements, context, calls, polls };
}

test("Expansion runs as a server job, shows names and counts, and is approved with one click", async () => {
  const { elements, context, calls, polls } = await expansionHarness(expansionResult());
  vm.runInNewContext("renderExpansionAuto()", context);
  assert.equal(elements["expansion-auto-approve"].disabled, true);
  await elements["expansion-run"].emit("click");
  const start = calls.find(call => call.url.endsWith("/expansion-run") && call.options?.method === "POST");
  assert.deepEqual(Object.keys(JSON.parse(start.options.body)).sort().slice(0, 2), ["model", "provider"]);
  assert.deepEqual(polls.filter(item => item === "poll").length, 2);
  assert.equal(elements["expansion-auto-status"].dataset.busy, undefined);
  assert.match(elements["expansion-auto-status"].textContent, /Alla områden är byggda och kontrollerade/);
  assert.equal(elements["expansion-auto-result"].hidden, false);
  const rows = elements["expansion-auto-areas"].children.map(row => row.children.map(cell => cell.textContent));
  assert.deepEqual(rows, [
    ["Support", "2 processer och en översikt. Godkänd."],
    ["Sales", "Utanför omfattning: Inga processdokument i G1-processregistret hör till området."]
  ]);
  assert.match(elements["expansion-auto-notes"].children[0].textContent, /Avtala/);
  assert.doesNotMatch(elements["expansion-auto-areas"].children.map(row => row.children[1].textContent).join(" "), /[0-9a-f]{8}-[0-9a-f]{4}-/);
  assert.equal(elements["expansion-auto-approve"].disabled, false);

  await elements["expansion-auto-approve"].emit("click");
  const saved = vm.runInNewContext("globalThis.__saved", context);
  assert.equal(saved.gate, "expansion");
  assert.equal(saved.name, "IMS-EXPANSION.json");
  assert.equal(saved.artifact.version, 3);
  assert.deepEqual([...saved.artifact.plannedAreas], ["Support", "Sales"]);
  assert.equal(saved.artifact.areas.length, 2);
  assert.equal(saved.options.phase, "l0");
  assert.equal(saved.options.decisions.at(-1).gate, "expansion");
  assert.equal(saved.options.generatedModels.length, 3);
  assert.match(elements["expansion-auto-status"].textContent, /Expansion godkänd/);
});

test("Expansion cannot be approved while something must be corrected, and a rerun is offered", async () => {
  const { elements, context } = await expansionHarness(expansionResult({
    allPassed: false, problems: ["Område Support: dokumentlänkarna godkändes inte."]
  }));
  await elements["expansion-run"].emit("click");
  assert.match(elements["expansion-auto-status"].textContent, /något måste rättas/);
  assert.equal(elements["expansion-auto-problems"].children.length, 1);
  assert.equal(elements["expansion-auto-approve"].disabled, true);
  assert.equal(elements["expansion-run"].hidden, false);
  assert.match(elements["expansion-run"].textContent, /Kör om/);
  await elements["expansion-auto-approve"].emit("click");
  assert.equal(vm.runInNewContext("globalThis.__saved", context), null);
});

test("a stopped Expansion job says how far it got and offers to continue", async () => {
  const { elements, context, ready } = harness([], {
    __fetch: async url => {
      if (url.includes("/artifacts/EXPANSION-AUTO-")) {
        return { revision: "r", text: JSON.stringify({ state: "partial", builtAreas: { Support: {}, Sales: {} }, problems: [] }) };
      }
      if (url.endsWith("/expansion-run")) return { state: "idle" };
      return undefined;
    }
  });
  await ready;
  vm.runInNewContext(`
    activeProject = { id: "p", definition: { name: "P" } };
    activeRun = { id: "run", projectId: "p", phase: "expansion", status: "in_progress", targetRepositoryId: "${expansionRepo}" };
    projectRuns = [activeRun];
    renderExpansionAuto();
    void loadExpansionAuto(activeRun);
  `, context);
  await settled();
  assert.match(elements["expansion-auto-partial"].textContent, /stannade efter 2 byggda områden/);
  assert.equal(elements["expansion-run"].hidden, false);
  assert.equal(elements["expansion-auto-result"].hidden, true);
  assert.equal(elements["expansion-auto-approve"].disabled, true);
});

// ---------------------------------------------------------------------------
// AP5: L0 is built and checked by JAIne; the person only approves it.
// ---------------------------------------------------------------------------
function l0Result(overrides = {}) {
  return {
    modelId: "44444444-4444-4444-8444-444444444444",
    bands: [{ band: "Ledning", areas: [] }, { band: "Kärna", areas: ["Sales", "Delivery"] }, { band: "Stöd", areas: ["Finance"] }],
    review: expansionCheck("review_process_model"),
    navigation: expansionCheck("get_navigation_tree"),
    allPassed: true, problems: [], steps: ["L0 skapades med 3 områden och lästes tillbaka."],
    ...overrides
  };
}

async function l0Harness(result) {
  const bodies = [];
  const { elements, context, calls, ready } = harness([], {
    __fetch: async (url, options) => {
      if (url.endsWith("/l0-run")) {
        if (options?.method === "POST") { bodies.push(JSON.parse(options.body)); return { state: "running" }; }
        return { state: "finished", result };
      }
      if (url.includes("/artifacts/L0-AUTO-")) return { status: 404, error: "missing" };
      return undefined;
    }
  });
  await ready;
  vm.runInNewContext(`
    activeProject = { id: "p", definition: { name: "Acme" } };
    activeRun = { id: "run", projectId: "p", phase: "l0", status: "in_progress", revision: 1,
      targetRepositoryId: "${expansionRepo}", gateEvidence: [], decisions: [], generatedModels: [] };
    projectRuns = [activeRun];
    globalThis.__saved = null;
    saveWorkflowArtifactCheckpoint = async (gate, name, artifact, options) => {
      globalThis.__saved = { gate, name, artifact, options };
      return { saved: { revision: "r" }, applied: true };
    };
  `, context);
  return { elements, context, calls, bodies };
}

test("L0 is built as a server job, shown by band without IDs, and approved with the checks as evidence", async () => {
  const { elements, context, bodies } = await l0Harness(l0Result());
  vm.runInNewContext("renderL0Auto()", context);
  assert.equal(elements["l0-auto-approve"].disabled, true);
  await elements["l0-run"].emit("click");
  assert.equal(bodies[0].title, "L0 – Acme");
  assert.match(elements["l0-auto-status"].textContent, /L0 är byggd och alla kontroller är godkända/);
  assert.equal(elements["l0-auto-status"].dataset.busy, undefined);
  const bands = elements["l0-auto-bands"].children.map(row => row.children.map(cell => cell.textContent));
  assert.deepEqual(bands, [["Kärna", "Sales, Delivery"], ["Stöd", "Finance"]]);
  assert.deepEqual(elements["l0-auto-checks"].children.map(row => row.children[1].textContent), ["Godkänd", "Godkänd"]);
  assert.equal(elements["l0-auto-approve"].disabled, false);

  await elements["l0-auto-approve"].emit("click");
  const saved = vm.runInNewContext("globalThis.__saved", context);
  assert.equal(saved.gate, "l0");
  assert.equal(saved.name, "L0-DELIVERY.json");
  assert.equal(saved.artifact.version, 2);
  assert.equal(saved.artifact.modelId, "44444444-4444-4444-8444-444444444444");
  assert.equal(saved.artifact.review.tool, "review_process_model");
  assert.equal(saved.artifact.navigation.tool, "get_navigation_tree");
  assert.equal(saved.options.phase, "consolidation");
  assert.equal(saved.options.decisions.at(-1).gate, "l0");
  assert.match(elements["l0-auto-status"].textContent, /L0 godkänd/);
});

test("L0 cannot be approved while a check fails, and the checks can be run again", async () => {
  const { elements, context } = await l0Harness(l0Result({
    allPassed: false, navigation: expansionCheck("get_navigation_tree", false, "get_navigation_tree godkändes inte av 2c8."),
    problems: ["L0 leder inte till: Finance."]
  }));
  await elements["l0-run"].emit("click");
  assert.deepEqual(elements["l0-auto-checks"].children.map(row => row.children[1].textContent), ["Godkänd", "Inte godkänd"]);
  assert.match(elements["l0-auto-problems"].children[0].textContent, /Finance/);
  assert.equal(elements["l0-auto-approve"].disabled, true);
  assert.equal(elements["l0-run"].hidden, false);
  await elements["l0-auto-approve"].emit("click");
  assert.equal(vm.runInNewContext("globalThis.__saved", context), null);
});

// ---------------------------------------------------------------------------
// AP6: the consolidation is done by JAIne; the person only approves it.
// ---------------------------------------------------------------------------
function consolidationResult(overrides = {}) {
  return {
    processModels: [{ processTitle: "Sälja", modelId: "11111111-1111-4111-8111-111111111111" }],
    checks: [
      expansionCheck("verify_handoffs"), expansionCheck("list_orphan_symbols"),
      { ...expansionCheck("list_untranslated_symbols"), languageId: "22222222-2222-4222-8222-222222222222" },
      expansionCheck("describe_role", false, "Det finns ingen roll i repositoryt att ta ett stickprov på."),
      expansionCheck("verify_document_links")
    ],
    allPassed: true, problems: [], notes: [], steps: ["1 processer i överlämningarna kopplades till sina modeller."],
    ...overrides
  };
}

async function consolidationHarness(result) {
  const { elements, context, ready } = harness([], {
    __fetch: async (url, options) => {
      if (url.endsWith("/consolidation-run")) {
        return options?.method === "POST" ? { state: "running" } : { state: "finished", result };
      }
      if (url.includes("/artifacts/CONSOLIDATION-AUTO-")) return { status: 404, error: "missing" };
      return undefined;
    }
  });
  await ready;
  vm.runInNewContext(`
    activeProject = { id: "p", definition: { name: "P" } };
    activeRun = { id: "run", projectId: "p", phase: "consolidation", status: "in_progress", revision: 1,
      targetRepositoryId: "${expansionRepo}", gateEvidence: [], decisions: [], generatedModels: [] };
    projectRuns = [activeRun];
    globalThis.__saved = null;
    saveWorkflowArtifactCheckpoint = async (gate, name, artifact, options) => {
      globalThis.__saved = { gate, name, artifact, options };
      return { saved: { revision: "r" }, applied: true };
    };
  `, context);
  return { elements, context };
}

test("the consolidation runs as a server job, reads a missing role as nothing to check, and is approved with the checks as evidence", async () => {
  const { elements, context } = await consolidationHarness(consolidationResult());
  vm.runInNewContext("renderConsolidationAuto()", context);
  assert.equal(elements["consolidation-auto-approve"].disabled, true);
  await elements["consolidation-run"].emit("click");
  assert.match(elements["consolidation-auto-status"].textContent, /Konsolideringen är klar/);
  assert.deepEqual(elements["consolidation-auto-checks"].children.map(row => row.children.map(cell => cell.textContent)), [
    ["Överlämningar mot hela kontraktet", "Godkänd"], ["Symboler utan användning", "Godkänd"],
    ["Översättningar", "Godkänd"], ["Stickprov på en roll", "Inget att kontrollera"], ["Dokumentlänkar", "Godkänd"]
  ]);
  assert.equal(elements["consolidation-auto-approve"].disabled, false);
  await elements["consolidation-auto-approve"].emit("click");
  const saved = vm.runInNewContext("globalThis.__saved", context);
  assert.equal(saved.gate, "consolidation");
  assert.equal(saved.name, "CONSOLIDATION.json");
  assert.equal(saved.artifact.version, 1);
  assert.equal(saved.artifact.processModels[0].processTitle, "Sälja");
  assert.equal(saved.artifact.checks.length, 5);
  assert.equal(saved.options.phase, "q4_q5");
  assert.equal(saved.options.decisions.at(-1).gate, "consolidation");
});

test("the consolidation cannot be approved while something must be corrected", async () => {
  const { elements, context } = await consolidationHarness(consolidationResult({
    allPassed: false, problems: ["Det finns symboler som inte används på någon modell."],
    notes: ["Symboler utan användning: Gammal roll."],
    checks: [expansionCheck("list_orphan_symbols", false, "list_orphan_symbols godkändes inte av 2c8.")]
  }));
  await elements["consolidation-run"].emit("click");
  assert.match(elements["consolidation-auto-notes"].children[0].textContent, /Gammal roll/);
  assert.equal(elements["consolidation-auto-problems"].children.length, 1);
  assert.equal(elements["consolidation-auto-approve"].disabled, true);
  assert.equal(elements["consolidation-run"].hidden, false);
  await elements["consolidation-auto-approve"].emit("click");
  assert.equal(vm.runInNewContext("globalThis.__saved", context), null);
});

// ---------------------------------------------------------------------------
// AP7: Q4 and Q5 are run by JAIne; the person approves both at once.
// ---------------------------------------------------------------------------
function qaResult(overrides = {}) {
  const source = "11111111-1111-4111-8111-111111111111";
  return {
    checks: [expansionCheck("get_navigation_tree"), expansionCheck("verify_process_coverage"),
      expansionCheck("verify_handoffs", false, "Inga överlämningar mellan pilotens processer; processerna är fristående."),
      expansionCheck("verify_document_links"), expansionCheck("list_orphan_symbols"),
      { ...expansionCheck("list_untranslated_symbols"), languageId: "22222222-2222-4222-8222-222222222222" }],
    mappedSourceIds: [source, "33333333-3333-4333-8333-333333333333"],
    sourceMap: `| Plan | ${source} |`,
    sourceLinks: [{ sourceId: source, modelIds: [], note: "Planen gäller hela ledningssystemet.", exception: true },
      { sourceId: "33333333-3333-4333-8333-333333333333", modelIds: ["44444444-4444-4444-8444-444444444444"], note: "Grund för Sälja.", exception: false }],
    sources: [{ name: "plan.md", processes: [], linked: false, note: "Planen gäller hela ledningssystemet." },
      { name: "Sälj.docx", processes: ["Sälja"], linked: true, note: "Grund för Sälja." }],
    allPassed: true, problems: [], steps: ["1 av 2 källor knöts till modeller; resten är markerade med skäl."],
    ...overrides
  };
}

async function qaHarness(result) {
  const { elements, context, ready } = harness([], {
    __fetch: async (url, options) => {
      if (url.endsWith("/qa-run")) return options?.method === "POST" ? { state: "running" } : { state: "finished", result };
      if (url.includes("/artifacts/QA-AUTO-")) return { status: 404, error: "missing" };
      return undefined;
    }
  });
  await ready;
  vm.runInNewContext(`
    activeProject = { id: "p", definition: { name: "P" } };
    activeRun = { id: "run", projectId: "p", phase: "q4_q5", status: "in_progress", revision: 1,
      targetRepositoryId: "${expansionRepo}", gateEvidence: [], decisions: [], generatedModels: [] };
    projectRuns = [activeRun];
    globalThis.__saved = [];
    globalThis.__patched = null;
    saveWorkflowArtifactCheckpoint = async (gate, name, artifact, options) => {
      globalThis.__saved.push({ gate, name, artifact });
      activeRun.decisions = options.decisions;
      return { saved: { revision: "r" }, applied: true };
    };
    patchWorkflowRun = async update => { globalThis.__patched = update; return true; };
    loadDeliverySupport = async () => {};
    renderProjectWorkspace = () => {};
  `, context);
  return { elements, context };
}

test("Q4 and Q5 run as one server job and one approval saves both decisions and moves on to delivery", async () => {
  const { elements, context } = await qaHarness(qaResult());
  vm.runInNewContext("renderQaAuto()", context);
  assert.equal(elements["q4q5-auto-approve"].disabled, true);
  await elements["q4q5-run"].emit("click");
  assert.match(elements["q4q5-auto-status"].textContent, /Q4 är godkänd och källkartan är byggd/);
  assert.deepEqual(elements["q4q5-auto-checks"].children.map(row => row.children[1].textContent),
    ["Godkänd", "Godkänd", "Inga överlämningar", "Godkänd", "Godkänd", "Godkänd"]);
  assert.deepEqual(elements["q4q5-auto-sources"].children.map(row => row.children[0].textContent), ["plan.md", "Sälj.docx"]);
  assert.match(elements["q4q5-auto-sources"].children[1].children[1].textContent, /Sälja/);
  assert.equal(elements["q4q5-auto-approve"].disabled, false);

  await elements["q4q5-auto-approve"].emit("click");
  const saved = vm.runInNewContext("globalThis.__saved", context);
  assert.deepEqual(JSON.parse(JSON.stringify(saved.map(item => [item.gate, item.name]))),
    [["q4", "Q4-VALIDATION.json"], ["q5", "Q5-SOURCE-MAP.json"]]);
  assert.equal(saved[0].artifact.version, 1);
  assert.equal(saved[0].artifact.checks.length, 6);
  assert.equal(saved[1].artifact.version, 2);
  assert.equal(saved[1].artifact.sourceLinks.length, 2);
  assert.equal(vm.runInNewContext("globalThis.__patched.phase", context), "acceptance");
  assert.match(elements["q4q5-auto-status"].textContent, /Körningen fortsätter till leveransen/);
});

test("Q4 and Q5 are not approved while a check fails", async () => {
  const { elements, context } = await qaHarness(qaResult({
    allPassed: false, problems: ["Dessa processer i registret saknar en modell med samma titel: Hantera ärende."]
  }));
  await elements["q4q5-run"].emit("click");
  assert.match(elements["q4q5-auto-problems"].children[0].textContent, /Hantera ärende/);
  assert.equal(elements["q4q5-auto-approve"].disabled, true);
  assert.equal(elements["q4q5-run"].hidden, false);
  await elements["q4q5-auto-approve"].emit("click");
  assert.equal(vm.runInNewContext("globalThis.__saved.length", context), 0);
});

// ---------------------------------------------------------------------------
// AP2: handoff and G2 are one click plus an approval.
// ---------------------------------------------------------------------------
async function g2AutoHarness({ check, smoke }) {
  const sequence = [];
  const { elements, context, ready } = harness([], {
    __fetch: async (url, options) => {
      if (url.endsWith("/g2-check")) { sequence.push("check"); return check; }
      if (url.endsWith("/g2-smoke")) {
        const action = JSON.parse(options.body).action;
        sequence.push(action);
        return smoke[action];
      }
      return undefined;
    }
  });
  await ready;
  vm.runInNewContext(`
    activeProject = { id: "p", definition: { name: "P" } };
    activeRun = { id: "run", projectId: "p", phase: "g2", status: "in_progress",
      targetRepositoryId: "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee" };
    projectRuns = [{ id: "run" }];
    saveG2Progress = async () => true;
  `, context);
  elements["g2-language-ids"].value = "11111111-1111-4111-8111-111111111111";
  elements["g2-root-key"].value = "ims-docs";
  elements["g2-root-value"].value = "https://example.test/ims/";
  return { elements, context, sequence };
}

const g2Ok = { repositoryConfirmed: true, emptyRepositoryConfirmed: true, writeScopeLocked: true, problems: [] };
const g2Created = { status: "created", symbolId: "22222222-2222-4222-8222-222222222222", linkVerified: true, steps: ["Skapad."] };

test("G2 runs check, smoke test and cleanup from one click and only then lets the person approve", async () => {
  const { elements, sequence } = await g2AutoHarness({
    check: g2Ok, smoke: { create: g2Created, cleanup: { status: "removed", steps: ["Borttagen."] } }
  });
  await elements["g2-auto-start"].emit("click");
  assert.deepEqual(sequence, ["check", "create", "cleanup"]);
  assert.equal(elements["g2-smoke-link-verified"].checked, true);
  assert.equal(elements["g2-languages-verified"].checked, true);
  assert.equal(elements["g2-fixture-removed"].checked, true);
  assert.equal(elements["g2-approve"].disabled, false);
  assert.match(elements["g2-auto-status"].textContent, /^Klart:/);
  assert.equal(elements["g2-auto-status"].dataset.busy, undefined);
  assert.equal(elements["g2-auto-start"].disabled, false);
});

test("G2 writes nothing when the repository check fails, and reports a link that did not verify", async () => {
  const refused = await g2AutoHarness({
    check: { ...g2Ok, emptyRepositoryConfirmed: false, problems: ["Repositoryt har modeller."] },
    smoke: { create: g2Created, cleanup: { status: "removed", steps: [] } }
  });
  await refused.elements["g2-auto-start"].emit("click");
  assert.deepEqual(refused.sequence, ["check"]);
  assert.match(refused.elements["g2-auto-status"].textContent, /kunde inte slutföras/);
  assert.equal(refused.elements["g2-approve"].disabled, true);

  const unverified = await g2AutoHarness({
    check: g2Ok, smoke: { create: { ...g2Created, linkVerified: false }, cleanup: { status: "removed", steps: [] } }
  });
  await unverified.elements["g2-auto-start"].emit("click");
  assert.deepEqual(unverified.sequence, ["check", "create", "cleanup"]);
  assert.match(unverified.elements["g2-auto-status"].textContent, /misslyckades/);
  assert.equal(unverified.elements["g2-languages-verified"].checked, false);
  assert.equal(unverified.elements["g2-approve"].disabled, true);
});

test("G2 reports leftovers from an incomplete cleanup and keeps approval closed", async () => {
  const { elements } = await g2AutoHarness({
    check: g2Ok, smoke: { create: g2Created, cleanup: { status: "cleanup_incomplete", leftovers: ["symbolen"], steps: [] } }
  });
  await elements["g2-auto-start"].emit("click");
  assert.match(elements["g2-auto-status"].textContent, /Kvar: symbolen/);
  assert.equal(elements["g2-fixture-removed"].checked, false);
  assert.equal(elements["g2-approve"].disabled, true);
});

test("the handoff step cannot be approved onto a repository JAIne found to have models", async () => {
  const { elements, context, calls, ready } = harness([], {
    "/simple/repositories": [{ repositories: [{ id: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb", name: "Acme IMS" }] }],
    __fetch: async url => {
      if (url.endsWith("/artifacts/G1-DRAFT-run.json")) {
        return { revision: "r", text: JSON.stringify({ setup: { repositoryName: "Acme IMS", primaryLocale: "sv_SE",
          documentRootKey: "k", documentRootValue: "file:///x/" } }) };
      }
      if (url.endsWith("/artifacts/G1-CARDS-run.json")) return { status: 404, error: "missing" };
      if (url.startsWith("/simple/repository-setup")) {
        return { languages: [{ id: "11111111-1111-4111-8111-111111111111", label: "Svenska" }], models: 3 };
      }
      return undefined;
    }
  });
  await ready;
  vm.runInNewContext(`
    activeProject = { id: "p", definition: { name: "P" } };
    activeRun = { id: "run", projectId: "p", phase: "handoff", status: "in_progress", plan: { sourceId: "x" },
      sourceBaseline: [], gateEvidence: [{ gate: "g1", artifactName: "G1-DESIGN.md", artifactRevision: "d" }] };
  `, context);
  await vm.runInNewContext("ensureG2Repositories()", context);
  await new Promise(resolve => setImmediate(resolve));
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(elements["handoff-empty-confirmed"].checked, false);
  assert.match(elements["handoff-prepared"].textContent, /✗ Målrepository: Acme IMS/);
  assert.equal(elements["handoff-adjust"].open, true);
  assert.match(elements["handoff-auto-status"].textContent, /kunde inte förberedas helt/);
  await elements["handoff-form"].emit("submit");
  assert.match(elements["project-status"].textContent, /inte kunnat bekräfta/);
  assert.equal(calls.some(call => call.url === "/simple/create-repository"), false);
});

// ---------------------------------------------------------------------------
// AP8: the delivery text is put together by JAIne and sent without typing.
// ---------------------------------------------------------------------------
test("the delivery is composed on the server, filled in and sent for approval", async () => {
  const requests = [];
  const { elements, context, ready } = harness([], {
    __fetch: async (url, options) => {
      if (url.endsWith("/delivery-run")) {
        requests.push({ method: options?.method || "GET", body: options?.body });
        return options?.method === "POST"
          ? { state: "running" }
          : { state: "finished", result: { summary: "IMS:et är byggt.", humanTasks: "- Utse ansvarig." } };
      }
      return undefined;
    }
  });
  await ready;
  vm.runInNewContext(`
    activeProject = { id: "p", definition: { name: "P" } };
    activeRun = { id: "run", projectId: "p", phase: "acceptance", status: "in_progress", revision: 1,
      targetRepositoryId: "${expansionRepo}", gateEvidence: [], decisions: [], generatedModels: [] };
    projectRuns = [activeRun];
    globalThis.__submitted = 0;
  `, context);
  await elements["delivery-auto"].emit("click");
  assert.equal(requests[0].method, "POST");
  assert.ok(!/[0-9a-f]{8}-[0-9a-f]{4}/.test(JSON.parse(requests[0].body).repositoryName || ""));
  assert.equal(elements["delivery-summary"].value, "IMS:et är byggt.");
  assert.equal(elements["delivery-human-tasks"].value, "- Utse ansvarig.");
  // The ordinary send path ran: without a loaded verification basis it says so instead of staying silent.
  assert.match(elements["delivery-status"].textContent, /Leveransen kunde inte skickas: Underlag för G3 saknas/);
});

test("the G1 card shows modelM8's own rendering only when the setting asks for it", () => {
  const { context } = harness([]);
  const cardText = vm.runInNewContext("g1CardText", context);
  const card = { text: "Fritext", modelm8Card: "Steg:\n1. Kvalificera kund" };
  assert.equal(cardText(card), "Fritext");
  context.localStorage = { getItem: key => (key === "jaine.g1Card" ? "modelm8" : null) };
  assert.equal(cardText(card), "Steg:\n1. Kvalificera kund");
  assert.equal(cardText({ text: "Fritext" }), "Fritext");
});

test("handovers found between the documents' designs are used together with the card text", () => {
  const { context } = harness([]);
  const rows = vm.runInNewContext("g1HandoffRows", context)({
    a: { status: "done", text: "Syfte: x", handoffRows: ["Kundavtal | Sälja | Leverera"] },
    b: { status: "done", text: "Överlämning: Order | Sälja | Leverera" },
    c: { status: "done", text: "Syfte: y", handoffRows: ["Kundavtal | Sälja | Leverera"] }
  });
  assert.equal(JSON.stringify(rows), JSON.stringify(["Kundavtal | Sälja | Leverera", "Order | Sälja | Leverera"]));
});
