const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const { join } = require("node:path");
const test = require("node:test");
const vm = require("node:vm");
const { randomUUID, webcrypto, createHash } = require("node:crypto");

const source = readFileSync(join(__dirname, "app.js"), "utf8");
const repo = "12345678-1234-1234-1234-123456789abc";

class Element {
  constructor() {
    this.value = "";
    this.textContent = "";
    this.disabled = false;
    this.checked = false;
    this.children = [];
    this.handlers = {};
  }
  addEventListener(name, callback) { this.handlers[name] = callback; }
  appendChild(element) { this.children.push(element); }
  replaceChildren() { this.children = []; }
  querySelectorAll(selector) {
    if (selector !== "input") return [];
    return this.children.flatMap(child =>
      child.tagName === "INPUT" ? [child] : child.querySelectorAll ? child.querySelectorAll(selector) : []);
  }
  emit(name) { return this.handlers[name]({ preventDefault() {} }); }
}

function setup(fetch, fragment = "") {
  const elements = Object.fromEntries(
    ["token", "repository", "message", "chat-form", "send", "stop-chat", "conversation", "status", "new-session",
      "session-approval", "revoke-approval", "chat-progress", "chat-draft",
      "read-model", "load-models", "models", "select-model", "current-model", "model-status", "new-copilot", "copilot-model", "copilot-mode", "copilot-auth", "copilot-pat", "clear-copilot",
      "stop-modelm8", "stop-modelm8-status", "modelm8-key", "start-modelm8-key", "start-modelm8-key-status",
      "review-model-id", "review-model", "review-status", "review-result", "load-copilot-status", "copilot-status"]
      .concat(["load-sessions", "sessions", "more-sessions", "view-history", "more-history", "history-status", "history", "history-id"])
      .concat(["load-projects", "projects", "more-projects", "select-project", "current-project", "project-status"])
      .concat(["project-name", "create-project", "abandon-project", "creation-status"])
      .concat(["load-ims-projects", "ims-project-list", "more-ims-projects", "ims-project-status",
        "ims-project-detail", "ims-project-title", "ims-project-summary", "ims-project-next", "ims-runs", "ims-run-status",
        "ims-workspace", "ims-source-file", "ims-import-source", "ims-abandon-source", "ims-source-status",
        "ims-load-sources", "ims-plan-source", "ims-source-choices", "ims-target-repository", "ims-create-run",
        "ims-rerun-panel", "ims-rerun-source", "ims-rerun-phase", "ims-rerun-compare",
        "ims-rerun-source-diff", "ims-rerun-expected", "ims-rerun-current", "ims-rerun-prompt",
        "ims-rerun-confirm", "ims-create-rerun", "ims-rerun-status",
        "ims-abandon-run", "ims-workflow-status", "ims-g0-stage", "ims-g0-parameters", "ims-g0-extract",
        "ims-g0-methodology", "ims-g0-repositories", "ims-g0-notes", "ims-save-g0", "ims-submit-g0",
        "ims-g1-stage", "ims-g1-design", "ims-save-g1", "ims-approve-g1", "ims-reject-g1",
        "ims-g2-stage", "ims-bind-chat", "ims-bind-chat-status", "ims-g2-target-repository",
        "ims-g2-repository-confirmed", "ims-g2-empty-confirmed", "ims-g2-languages",
        "ims-g2-root-key", "ims-g2-root-value", "ims-g2-smoke-symbol", "ims-g2-scope-locked",
        "ims-g2-prompt", "ims-start-g2", "ims-g2-active-controls", "ims-g2-smoke-path",
        "ims-g2-smoke-linked", "ims-g2-all-languages", "ims-g2-fixture-removed",
        "ims-save-g2", "ims-approve-g2", "ims-pilot-stage", "ims-pilot-area", "ims-pilot-details",
        "ims-pilot-overview", "ims-pilot-models-reviewed", "ims-pilot-findings-resolved",
        "ims-pilot-breakdowns-linked", "ims-pilot-translations", "ims-pilot-documents",
        "ims-pilot-handoffs", "ims-pilot-client-reviewed", "ims-pilot-source-fidelity",
        "ims-pilot-review-notes", "ims-pilot-status", "ims-pilot-prompt", "ims-save-pilot",
        "ims-submit-pilot", "ims-resume-pilot", "ims-reject-pilot", "ims-approve-pilot",
        "ims-expansion-stage", "ims-expansion-planned-areas", "ims-load-expansion",
        "ims-expansion-area-name", "ims-expansion-disposition", "ims-expansion-model-controls",
        "ims-expansion-details", "ims-expansion-overview", "ims-expansion-reason",
        "ims-save-expansion-area", "ims-expansion-area-list", "ims-expansion-status",
        "ims-approve-expansion", "ims-expansion-review-passed", "ims-expansion-review-result",
        "ims-expansion-review-exception", "ims-expansion-handoffs-passed",
        "ims-expansion-handoffs-result", "ims-expansion-handoffs-exception",
        "ims-expansion-prompt", "ims-expansion-documents-passed", "ims-expansion-documents-result",
        "ims-expansion-documents-exception", "ims-expansion-translations-passed",
        "ims-expansion-translations-result", "ims-expansion-translations-exception",
        "ims-l0-stage", "ims-l0-model", "ims-l0-prompt", "ims-load-l0", "ims-l0-breakdowns-passed",
        "ims-l0-breakdowns", "ims-l0-breakdowns-exception", "ims-l0-navigation-passed",
        "ims-l0-navigation", "ims-l0-navigation-exception", "ims-l0-status", "ims-save-l0",
        "ims-q4q5-stage", "ims-q4q5-prompt", "ims-q5-source-list", "ims-q5-source-map", "ims-q4q5-status",
        "ims-load-q4q5", "ims-submit-q4q5", "ims-acceptance-stage", "ims-delivery-summary",
        "ims-delivery-human-tasks", "ims-delivery-review-notes", "ims-delivery-status",
        "ims-load-delivery", "ims-submit-delivery", "ims-reject-delivery", "ims-approve-delivery",
        "ims-q4-navigation-passed", "ims-q4-navigation-result", "ims-q4-navigation-exception",
        "ims-q4-coverage-passed", "ims-q4-coverage-result", "ims-q4-coverage-exception",
        "ims-q4-handoffs-passed", "ims-q4-handoffs-result", "ims-q4-handoffs-exception",
        "ims-q4-documents-passed", "ims-q4-documents-result", "ims-q4-documents-exception",
        "ims-q4-orphans-passed", "ims-q4-orphans-result", "ims-q4-orphans-exception",
        "ims-q4-translations-passed", "ims-q4-translations-result", "ims-q4-translations-exception"])
      .concat(["load-artifacts", "artifacts", "more-artifacts", "view-artifact", "artifact-status", "artifact-content"])
      .concat(["artifact-edit-name", "artifact-edit-selected", "artifact-edit-open", "artifact-edit-new",
        "artifact-draft", "artifact-save", "artifact-reconcile", "artifact-comparison", "artifact-accept-head",
        "artifact-show-draft", "artifact-discard", "artifact-edit-status"])
      .concat(["load-revisions", "revisions", "more-revisions", "view-revision"])
      .concat(["load-sources", "sources", "more-sources", "view-source", "include-source", "source-id", "view-source-id", "source-status", "source-content"])
      .concat(["source-file", "import-source", "abandon-source-import", "import-status"])
      .map(id => [id, new Element()])
  );
  const intervals = new Map();
  let intervalIds = 0;
  const window = new Element();
  window.history = { replaceState() { window.fragmentCleared = true; } };
  elements["source-file"].files = [];
  elements["ims-source-file"].files = [];
  elements["ims-source-choices"].querySelectorAll = Element.prototype.querySelectorAll;
  const createTextNode = text => ({ textContent: text });
  Object.defineProperty(elements["source-file"], "value", {
    get() { return ""; },
    set(value) { if (value === "") this.files = []; },
  });
  window.confirm = () => true;
  const context = {
    document: {
      getElementById: id => elements[id],
      createElement: tag => {
        const element = new Element();
        element.tagName = String(tag).toUpperCase();
        return element;
      },
      createTextNode,
    },
    location: { protocol: "http:", hostname: "127.0.0.1", pathname: "/ui/", hash: fragment },
    crypto: { randomUUID, subtle: webcrypto.subtle },
    window,
    TextDecoder,
    TextEncoder,
    AbortController,
    setTimeout,
    clearTimeout,
    // Progress polls that a test can run by hand.
    setInterval: callback => { intervals.set(++intervalIds, callback); return intervalIds; },
    clearInterval: id => intervals.delete(id),
    fetch,
  };
  vm.runInNewContext(source, context);
  if (!fragment) {
    elements.token.value = "secret";
    elements.repository.value = repo;
  }
  elements["copilot-model"].value = "synthetic";
  elements["copilot-mode"].value = "copilot-chat-only";
  elements["copilot-auth"].value = "server";
  return { elements, context, intervals };
}

test("workspace handoff verifies session and repository before continuing", async () => {
  for (const provider of ["ollama", "copilot-2c8-grounded", "future-provider"]) {
    const id = randomUUID();
    const calls = [];
    const fragment = "#" + encodeURIComponent(JSON.stringify({
      token: "secret", sessionId: id, repositoryId: repo, provider,
    }));
    const {elements, context} = setup(async (url, options) => {
      calls.push({url, options});
      if (url.startsWith("/v1/session/repository-history?")) return jsonResponse({sessionId: id, repositoryId: repo, turns: []});
      if (url.startsWith("/v1/session/model?")) return jsonResponse({sessionId: id, provider, model: "test-model"});
      if (url.startsWith("/v1/session/approval?")) return jsonResponse({sessionId: id, active: false});
      if (url === "/v1/chat") return jsonResponse({sessionId: id, reply: "Svar"});
      throw new Error("unexpected request");
    }, fragment);
    await new Promise(resolve => setImmediate(resolve));
    assert.equal(context.window.fragmentCleared, true);
    assert.equal(elements["load-projects"].disabled, false);
    assert.equal(elements["history-id"].value, id);
    assert.notEqual(elements["session-approval"].hidden, false);
    assert.equal(calls.some(call => call.url === "/v1/session/approval/revoke"), false);
    elements.message.value = "Hej";
    await elements["chat-form"].emit("submit");
    const chat = JSON.parse(calls.find(call => call.url === "/v1/chat").options.body);
    assert.equal(chat.sessionId, id);
    assert.equal(chat.expectedProvider, provider);
  }
});

test("workspace handoff rejects a mismatched repository", async () => {
  const id = randomUUID();
  const fragment = "#" + encodeURIComponent(JSON.stringify({
    token: "secret", sessionId: id, repositoryId: repo, provider: "ollama",
  }));
  const {elements} = setup(async url => url.startsWith("/v1/session/model?")
    ? jsonResponse({sessionId: id, provider: "ollama", model: "m"})
    : jsonResponse({sessionId: id, repositoryId: randomUUID(), turns: []}), fragment);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(elements["load-projects"].disabled, true);
  assert.equal(elements.token.value, "");
  assert.match(elements.status.textContent, /kunde inte verifieras/);
});

test("web key start requires confirmation and capability before sending", async () => {
  const calls = [];
  const { elements, context } = setup(async (url, options) => {
    calls.push({url, options});
    return url === "/v1/capabilities"
      ? jsonResponse({version: 1, modelm8: {webKeyStart: true}})
      : {status: 202};
  });
  elements.token.emit("input");
  elements["modelm8-key"].value = "synthetic-web-key";
  context.window.confirm = () => false;
  await elements["start-modelm8-key"].emit("click");
  assert.equal(calls.length, 0);
  assert.equal(elements["modelm8-key"].value, "");
  context.window.confirm = () => true;
  elements["modelm8-key"].value = "synthetic-web-key";
  await elements["start-modelm8-key"].emit("click");
  assert.deepEqual(calls.map(call => call.url), ["/v1/capabilities", "/v1/modelm8/api-key"]);
  assert.equal(calls[1].options.method, "POST");
  assert.equal(calls[1].options.cache, "no-store");
  assert.equal(JSON.parse(calls[1].options.body).apiKey, "synthetic-web-key");
  assert.equal(elements["modelm8-key"].value, "");
  assert.match(elements["start-modelm8-key-status"].textContent, /inte verifierats/);
  assert.doesNotMatch(elements["start-modelm8-key-status"].textContent, /synthetic-web-key/);
});

test("web key start fails closed before sending and discards stale preflight", async () => {
  for (const result of [{version: 1}, {version: 1, modelm8: {webKeyStart: false}}]) {
    let calls = 0;
    const {elements} = setup(async () => { calls++; return jsonResponse(result); });
    elements.token.emit("input");
    elements["modelm8-key"].value = "synthetic-web-key";
    await elements["start-modelm8-key"].emit("click");
    assert.equal(calls, 1);
    assert.match(elements["start-modelm8-key-status"].textContent, /ingen nyckel skickades/);
  }
  let resolveResponse;
  let calls = 0;
  const {elements} = setup(() => { calls++; return new Promise(resolve => {resolveResponse = resolve;}); });
  elements.token.emit("input");
  elements["modelm8-key"].value = "synthetic-web-key";
  const request = elements["start-modelm8-key"].emit("click");
  elements.token.value = "other-token";
  elements.token.emit("input");
  resolveResponse(jsonResponse({version: 1, modelm8: {webKeyStart: true}}));
  await request;
  assert.equal(calls, 1);
  assert.equal(elements["start-modelm8-key-status"].textContent, "");
  assert.equal(elements["modelm8-key"].value, "");
});

test("web key start rejects unsafe input and reports ambiguous submission", async () => {
  let calls = 0;
  const {elements} = setup(async url => {
    calls++;
    if (url === "/v1/capabilities") return jsonResponse({version: 1, modelm8: {webKeyStart: true}});
    throw new Error("synthetic-web-key");
  });
  elements.token.emit("input");
  elements["modelm8-key"].value = "invalid\nkey";
  await elements["start-modelm8-key"].emit("click");
  assert.equal(calls, 0);
  elements["modelm8-key"].value = "synthetic-web-key";
  await elements["start-modelm8-key"].emit("click");
  assert.equal(calls, 2);
  assert.match(elements["start-modelm8-key-status"].textContent, /utfall är okänt/);
  assert.doesNotMatch(elements["start-modelm8-key-status"].textContent, /synthetic-web-key/);
});

test("stopping modelM8 needs explicit confirmation and sends no secret body", async () => {
  const calls = [];
  const { elements, context } = setup(async (url, options) => {
    calls.push({ url, options });
    return { status: 202 };
  });
  elements.token.emit("input");
  context.window.confirm = () => false;
  await elements["stop-modelm8"].emit("click");
  assert.equal(calls.length, 0);
  context.window.confirm = () => true;
  await elements["stop-modelm8"].emit("click");
  assert.equal(calls.length, 1);
  assert.equal(calls[0].url, "/v1/modelm8/stop");
  assert.equal(calls[0].options.method, "POST");
  assert.equal(calls[0].options.body, undefined);
  assert.equal(calls[0].options.headers.Authorization, "Bearer secret");
  assert.match(elements["stop-modelm8-status"].textContent, /Stopp begärt/);
});

test("stopping modelM8 reports HTTP mode and uncertain outcomes without raw errors", async () => {
  for (const [result, expected] of [[{ status: 409 }, /HTTP-server/], [{ status: 401 }, /avvisade autentiseringen/], [{ status: 500 }, /utfall är okänt/]]) {
    const { elements } = setup(async () => result);
    elements.token.emit("input");
    await elements["stop-modelm8"].emit("click");
    assert.match(elements["stop-modelm8-status"].textContent, expected);
  }
  let resolveResponse;
  const { elements } = setup(() => new Promise(resolve => { resolveResponse = resolve; }));
  elements.token.emit("input");
  const request = elements["stop-modelm8"].emit("click");
  elements.token.value = "new-token";
  elements.token.emit("input");
  resolveResponse({ status: 202 });
  await request;
  assert.equal(elements["stop-modelm8-status"].textContent, "");
});

test("stopping modelM8 rejects non-loopback origins and concurrent clicks", async () => {
  let resolveResponse;
  let calls = 0;
  const { elements, context } = setup(() => {
    calls++;
    return new Promise(resolve => { resolveResponse = resolve; });
  });
  elements.token.emit("input");
  context.location.hostname = "localhost";
  await elements["stop-modelm8"].emit("click");
  assert.equal(calls, 0);
  assert.match(elements["stop-modelm8-status"].textContent, /127\.0\.0\.1/);
  context.location.hostname = "127.0.0.1";
  const request = elements["stop-modelm8"].emit("click");
  await elements["stop-modelm8"].emit("click");
  assert.equal(calls, 1);
  resolveResponse({ status: 202 });
  await request;
});

test("modelM8 stop stays separate from a PAT session, including after failed session clear", async () => {
  const calls = [];
  const id = randomUUID();
  const { elements } = setup(async (url, options) => {
    calls.push({ url, options });
    if (url === "/v1/sessions") return jsonResponse({
      sessionId: id, provider: "copilot-chat-only", model: "synthetic",
    });
    if (url === "/v1/modelm8/stop") return { status: 202 };
    if (url === "/v1/chat") return jsonResponse({ sessionId: id, reply: "synthetic reply" });
    if (url === "/v1/copilot/sessions/clear") return { ok: false, status: 409 };
    throw new Error("unexpected request");
  });
  elements["copilot-auth"].value = "pat";
  elements["copilot-pat"].value = "fixture-pat-a";
  await elements["new-copilot"].emit("click");
  await elements["stop-modelm8"].emit("click");
  assert.equal(calls[1].url, "/v1/modelm8/stop");
  assert.equal(calls[1].options.body, undefined);
  assert.equal(calls[1].options.headers["X-JAIne-Copilot-PAT"], undefined);
  elements.message.value = "synthetic prompt";
  await elements["chat-form"].emit("submit");
  assert.equal(calls[2].options.headers["X-JAIne-Copilot-PAT"], "fixture-pat-a");
  await elements["clear-copilot"].emit("click");
  assert.equal(elements.send.disabled, true);
  assert.equal(elements["stop-modelm8"].disabled, false);
  await elements["stop-modelm8"].emit("click");
  assert.equal(calls[4].options.headers["X-JAIne-Copilot-PAT"], undefined);
  assert.equal(elements.send.disabled, true);
});

test("experimental Copilot 2c8 mode is selected explicitly and never falls back", async () => {
  const calls = [];
  const id = randomUUID();
  const { elements } = setup(async (url, options) => {
    calls.push({ url, options });
    if (url === "/v1/sessions") return jsonResponse({
      sessionId: id, provider: "copilot-2c8-grounded", model: "synthetic",
    });
    if (url === "/v1/chat") return jsonResponse({
      sessionId: id, reply: "synthetic sourced reply", toolsUsed: ["list_repositories"],
    });
    throw new Error("unexpected request");
  });
  elements["copilot-mode"].value = "copilot-2c8-grounded";
  await elements["new-copilot"].emit("click");
  assert.equal(JSON.parse(calls[0].options.body).provider, "copilot-2c8-grounded");
  assert.equal(calls.length, 1);
  assert.match(elements.status.textContent, /Lokal Copilot-session skapad/);
  assert.match(elements.status.textContent, /Modellen finns i providerns aktuella modellkatalog/);
  assert.match(elements["current-model"].textContent, /2c8-läge/);
  elements.message.value = "synthetic question";
  await elements["chat-form"].emit("submit");
  assert.equal(JSON.parse(calls[1].options.body).expectedProvider, "copilot-2c8-grounded");
});

test("experimental Copilot 2c8 displays only recognized safe error categories", async () => {
  const id = randomUUID();
  let code = "planner_failed";
  const { elements } = setup(async url => {
    if (url === "/v1/sessions") return jsonResponse({
      sessionId: id, provider: "copilot-2c8-grounded", model: "synthetic",
    });
    if (url === "/v1/chat") return {
      ...jsonResponse({errorCode: code, error: "synthetic-private-sdk-error"}),
      ok: false, status: 503,
    };
    throw new Error("unexpected request");
  });
  elements["copilot-mode"].value = "copilot-2c8-grounded";
  await elements["new-copilot"].emit("click");
  for (const [value, expected] of [
    ["planner_failed", /autentisering.*inte verifierad/],
    ["planner_timeout", /för lång tid/],
    ["modelm8", /modelM8.*anslutning/],
    ["session_storage", /Sessionslagringen/],
    ["__proto__", /Utfallet kan vara okänt/],
  ]) {
    code = value;
    elements.message.value = "synthetic question";
    await elements["chat-form"].emit("submit");
    assert.match(elements.status.textContent, expected);
    assert.doesNotMatch(elements.status.textContent, /synthetic-private-sdk-error/);
  }
});

test("web key and PAT stay separate across configuration, chat, and pagehide", async () => {
  const calls = [];
  const id = randomUUID();
  const { elements, context } = setup(async (url, options) => {
    calls.push({ url, options });
    if (url === "/v1/sessions") return jsonResponse({
      sessionId: id, provider: "copilot-chat-only", model: "synthetic",
    });
    if (url === "/v1/capabilities") return jsonResponse({ version: 1, modelm8: { webKeyStart: true } });
    if (url === "/v1/modelm8/api-key") return { status: 202 };
    if (url === "/v1/chat") return jsonResponse({ sessionId: id, reply: "synthetic reply" });
    throw new Error("unexpected request");
  });
  elements["copilot-auth"].value = "pat";
  elements["copilot-pat"].value = "fixture-pat-a";
  await elements["new-copilot"].emit("click");
  elements["modelm8-key"].value = "synthetic-web-key";
  await elements["start-modelm8-key"].emit("click");
  for (const call of calls.slice(1)) {
    assert.equal(call.options.headers["X-JAIne-Copilot-PAT"], undefined);
  }
  assert.equal(JSON.parse(calls[2].options.body).apiKey, "synthetic-web-key");
  assert.equal(elements["modelm8-key"].value, "");
  elements.message.value = "synthetic prompt";
  await elements["chat-form"].emit("submit");
  assert.equal(calls[3].options.headers["X-JAIne-Copilot-PAT"], "fixture-pat-a");
  assert.equal(calls[3].options.body.includes("synthetic-web-key"), false);
  elements["modelm8-key"].value = "unused-key";
  elements["copilot-pat"].value = "unused-pat";
  context.window.emit("pagehide");
  assert.equal(elements["modelm8-key"].value, "");
  assert.equal(elements["copilot-pat"].value, "");
});

function jsonResponse(body) {
  const bytes = new TextEncoder().encode(JSON.stringify(body));
  let delivered = false;
  return {
    ok: true,
    status: 200,
    body: {
      getReader: () => ({
        async read() {
          if (delivered) return { done: true };
          delivered = true;
          return { done: false, value: bytes };
        },
        releaseLock() {},
      }),
    },
  };
}

test("Copilot status reports local configuration without claiming verification", async () => {
  for (const [enabled, serverToken, expected] of [
    [false, null, /inte aktiverat/],
    [true, false, /Server-token är inte konfigurerad/],
    [true, true, /Server-token är konfigurerad/],
  ]) {
    const calls = [];
    const {elements} = setup(async (url, options) => {
      calls.push({url, options});
      return jsonResponse({version: 1, providers: {copilotChatOnly: {
        experimental: true, enabled, serverTokenConfigured: serverToken, verification: "not_checked",
        ignored: "synthetic-secret",
      }}});
    });
    elements.token.emit("input");
    await elements["load-copilot-status"].emit("click");
    assert.deepEqual(calls.map(call => call.url), ["/v1/capabilities"]);
    assert.equal(calls[0].options.cache, "no-store");
    assert.equal(calls[0].options.headers["X-JAIne-Copilot-PAT"], undefined);
    assert.match(elements["copilot-status"].textContent, expected);
    assert.match(elements["copilot-status"].textContent, /GitHub-anslutning, konto och modellåtkomst har inte kontrollerats/);
    assert.doesNotMatch(elements["copilot-status"].textContent, /synthetic-secret/);
  }
});

test("missing, malformed and failed Copilot status stay unknown", async () => {
  for (const capability of [
    undefined,
    {experimental: true, enabled: true, serverTokenConfigured: "true", verification: "not_checked"},
    {experimental: true, enabled: false, serverTokenConfigured: false, verification: "not_checked"},
    {experimental: true, enabled: true, serverTokenConfigured: true, verification: "verified"},
    "fail",
  ]) {
    const calls = [];
    const {elements} = setup(async (url, options) => {
      calls.push({url, options});
      if (capability === "fail") throw new Error("synthetic-secret-error");
      return jsonResponse({version: 1, providers: {copilotChatOnly: capability}});
    });
    await elements["load-copilot-status"].emit("click");
    assert.equal(calls.length, 1);
    assert.match(elements["copilot-status"].textContent, /status är okänd/);
    assert.doesNotMatch(elements["copilot-status"].textContent, /synthetic-secret-error/);
  }
});

test("Copilot status times out and releases controls even during response reading", async () => {
  for (const phase of ["fetch", "body", "late-response"]) {
    let timer;
    let cleared = 0;
    let signal;
    let finish;
    let calls = 0;
    const result = () => jsonResponse({version: 1, providers: {copilotChatOnly: {
      experimental: true, enabled: true, serverTokenConfigured: false, verification: "not_checked",
    }}});
    const {elements, context} = setup((_url, options) => {
      calls++;
      if (calls > 1) return Promise.resolve(result());
      signal = options.signal;
      const hanging = () => new Promise((resolve, reject) => {
        finish = () => resolve(result());
        if (phase !== "late-response") signal.addEventListener("abort", () => reject(new Error("aborted")));
      });
      if (phase !== "body") return hanging();
      return Promise.resolve({
        ok: true,
        body: {getReader: () => ({read: hanging, releaseLock() {}})},
      });
    });
    context.setTimeout = (callback, delay) => {
      assert.equal(delay, 20000);
      timer = callback;
      return 123;
    };
    context.clearTimeout = id => { assert.equal(id, 123); cleared++; };
    elements.token.emit("input");
    const request = elements["load-copilot-status"].emit("click");
    while (!finish) await new Promise(resolve => setImmediate(resolve));
    assert.equal(elements["load-copilot-status"].disabled, true);
    assert.equal(elements["send"].disabled, true);
    timer();
    assert.equal(signal.aborted, true);
    if (phase === "late-response") finish();
    await request;
    assert.match(elements["copilot-status"].textContent, /status är okänd/);
    assert.equal(elements["load-copilot-status"].disabled, false);
    assert.equal(elements["send"].disabled, false);
    assert.equal(cleared, 1);
    await elements["load-copilot-status"].emit("click");
    assert.match(elements["copilot-status"].textContent, /aktiverades/);
    assert.equal(cleared, 2);
  }
});

test("stale Copilot status cannot cross a token or repository change", async () => {
  for (const field of ["token", "repository"]) {
    let resolve;
    let signal;
    const {elements} = setup((_url, options) => {
      signal = options.signal;
      return new Promise(r => { resolve = r; });
    });
    const request = elements["load-copilot-status"].emit("click");
    elements[field].value = field === "token" ? "another-secret" : randomUUID();
    elements[field].emit("input");
    assert.equal(signal.aborted, true);
    resolve(jsonResponse({version: 1, providers: {copilotChatOnly: {
      experimental: true, enabled: true, serverTokenConfigured: true, verification: "not_checked",
    }}}));
    await request;
    assert.match(elements["copilot-status"].textContent, /inte kontrollerats/);
    assert.doesNotMatch(elements["copilot-status"].textContent, /aktiverades/);
  }
});

test("stale Copilot status cleanup does not unblock a newer request", async () => {
  const replies = [];
  const cleared = [];
  let nextTimer = 0;
  const {elements, context} = setup(() => new Promise(resolve => replies.push(resolve)));
  context.setTimeout = () => ++nextTimer;
  context.clearTimeout = id => cleared.push(id);
  elements.token.emit("input");
  const oldRequest = elements["load-copilot-status"].emit("click");
  elements.token.value = "another-secret";
  elements.token.emit("input");
  const newRequest = elements["load-copilot-status"].emit("click");
  replies[0](jsonResponse({version: 1}));
  await oldRequest;
  assert.equal(elements["load-copilot-status"].disabled, true);
  assert.deepEqual(cleared, [1]);
  replies[1](jsonResponse({version: 1, providers: {copilotChatOnly: {
    experimental: true, enabled: false, serverTokenConfigured: null, verification: "not_checked",
  }}}));
  await newRequest;
  assert.equal(elements["load-copilot-status"].disabled, false);
  assert.match(elements["copilot-status"].textContent, /inte aktiverat/);
  assert.deepEqual(cleared, [1, 2]);
});

test("Copilot status never sends PAT or changes the active PAT session", async () => {
  const calls = [];
  const id = randomUUID();
  const {elements} = setup(async (url, options) => {
    calls.push({url, options});
    if (url === "/v1/sessions") return jsonResponse({
      sessionId: id, provider: "copilot-chat-only", model: "synthetic",
    });
    if (url === "/v1/capabilities") return jsonResponse({version: 1, providers: {copilotChatOnly: {
      experimental: true, enabled: true, serverTokenConfigured: false, verification: "not_checked",
    }}});
    return jsonResponse({sessionId: id, reply: "synthetic"});
  });
  elements["copilot-auth"].value = "pat";
  elements["copilot-pat"].value = "fixture-pat-a";
  await elements["new-copilot"].emit("click");
  await elements["load-copilot-status"].emit("click");
  elements.message.value = "synthetic prompt";
  await elements["chat-form"].emit("submit");
  assert.equal(calls[1].url, "/v1/capabilities");
  assert.equal(calls[1].options.headers["X-JAIne-Copilot-PAT"], undefined);
  assert.equal(calls[2].options.headers["X-JAIne-Copilot-PAT"], "fixture-pat-a");
  assert.equal(JSON.parse(calls[2].options.body).sessionId, id);
});

test("explicit model review uses the exact session, repository and model without Copilot", async () => {
  const calls = [];
  const modelId = randomUUID();
  const { elements } = setup(async (url, options) => {
    calls.push({url, options});
    const body = JSON.parse(options.body);
    if (url === "/v1/chat") return jsonResponse({sessionId: body.sessionId, reply: "session"});
    if (url === "/v1/process-model/review") return jsonResponse({
      ...body, reply: "<img>synthetic finding", toolsUsed: ["describe_process", "review_process_model"],
    });
    throw new Error("unexpected request");
  });
  elements["review-model-id"].value = modelId;
  await elements["review-model"].emit("click");
  assert.equal(calls.length, 0);
  elements.message.value = "start";
  await elements["chat-form"].emit("submit");
  elements["review-model-id"].value = modelId.toUpperCase();
  elements["review-model-id"].emit("input");
  assert.equal(elements["review-model"].disabled, false);
  await elements["review-model"].emit("click");
  assert.equal(calls[1].url, "/v1/process-model/review");
  assert.deepEqual(JSON.parse(calls[1].options.body), {
    sessionId: JSON.parse(calls[0].options.body).sessionId, repositoryId: repo, modelId,
  });
  assert.equal(calls[1].options.headers["X-JAIne-Copilot-PAT"], undefined);
  assert.equal(elements["review-result"].textContent, "<img>synthetic finding");
  assert.equal(elements["review-result"].children.length, 0);
});

test("model review rejects failed and mismatched responses without exposing errors", async () => {
  for (const mode of ["http", "identity", "tools"]) {
    const {elements} = setup(async (url, options) => {
      const body = JSON.parse(options.body);
      if (url === "/v1/chat") return jsonResponse({sessionId: body.sessionId, reply: "session"});
      if (mode === "http") throw new Error("synthetic-secret-error");
      return jsonResponse({
        ...body, modelId: mode === "identity" ? randomUUID() : body.modelId,
        reply: "must not appear",
        toolsUsed: mode === "tools" ? ["review_process_model"] : ["describe_process", "review_process_model"],
      });
    });
    elements.message.value = "start";
    await elements["chat-form"].emit("submit");
    elements["review-model-id"].value = randomUUID();
    elements["review-model-id"].emit("input");
    await elements["review-model"].emit("click");
    assert.equal(elements["review-result"].textContent, "");
    assert.match(elements["review-status"].textContent, /kunde inte/);
    assert.doesNotMatch(elements["review-status"].textContent, /synthetic-secret-error/);
  }
});

test("changed session, repository, token or model aborts and discards a late review", async () => {
  for (const change of ["new-session", "repository", "token", "review-model-id"]) {
    let resolveReview;
    let reviewSignal;
    const {elements} = setup(async (url, options) => {
      const body = JSON.parse(options.body);
      if (url === "/v1/chat") return jsonResponse({sessionId: body.sessionId, reply: "session"});
      reviewSignal = options.signal;
      return new Promise(resolve => {
        resolveReview = () => resolve(jsonResponse({
          ...body, reply: "stale result", toolsUsed: ["describe_process", "review_process_model"],
        }));
      });
    });
    elements.message.value = "start";
    await elements["chat-form"].emit("submit");
    elements["review-model-id"].value = randomUUID();
    elements["review-model-id"].emit("input");
    const running = elements["review-model"].emit("click");
    assert.ok(resolveReview);
    if (change === "new-session") elements[change].emit("click");
    else {
      elements[change].value = change === "token" ? "another-token" : randomUUID();
      elements[change].emit("input");
    }
    assert.equal(reviewSignal.aborted, true);
    resolveReview();
    await running;
    assert.equal(elements["review-result"].textContent, "");
    assert.doesNotMatch(elements["review-status"].textContent, /Granskning klar/);
  }
});

test("Copilot sessions use the same model review", async () => {
  const calls = [];
  const sessionId = randomUUID();
  const {elements} = setup(async (url, options) => {
    calls.push({url, options});
    if (url === "/v1/sessions") return jsonResponse({sessionId, provider: "copilot-chat-only", model: "synthetic"});
    return jsonResponse({...JSON.parse(options.body), reply: "Finding", toolsUsed: ["describe_process", "review_process_model"]});
  });
  await elements["new-copilot"].emit("click");
  elements["review-model-id"].value = randomUUID();
  elements["review-model-id"].emit("input");
  assert.equal(elements["review-model"].disabled, false);
  await elements["review-model"].emit("click");
  assert.equal(calls[1].url, "/v1/process-model/review");
  assert.equal(JSON.parse(calls[1].options.body).sessionId, sessionId);
  assert.equal(elements["review-result"].textContent, "Finding");
});

function chooseFile(elements, bytes) {
  const data = Uint8Array.from(bytes);
  elements["source-file"].files = [{ size: data.length, arrayBuffer: async () => data.buffer }];
  elements["source-file"].emit("change");
}

test("import explicitly sends exact UTF-8 bytes and verifies the returned identity", async () => {
  const bytes = Buffer.from("\ufeffsynthetic å\0");
  let puts = 0;
  const { elements, requests } = await sourceFixture(({ url, options }) => {
    if (options.method !== "PUT") return;
    puts++;
    assert.deepEqual(Buffer.from(options.body), bytes);
    assert.equal(options.headers["Content-Type"], "text/plain; charset=utf-8");
    const id = url.split("/").at(-1);
    return jsonResponse(sourceRecord(bytes.toString("utf8"), { source_id: id }));
  });
  chooseFile(elements, bytes);
  assert.equal(puts, 0);
  await elements["import-source"].emit("click");
  assert.equal(puts, 1);
  assert.match(elements["import-status"].textContent, /importerades lokalt/);
  assert.equal(requests.at(-2).url.startsWith("/v1/session/project?"), true);
  assert.equal(requests.at(-1).options.method, "PUT");
  assert.equal(elements.conversation.children.length, 2);
});

test("import rejects invalid and oversized files without sending", async () => {
  for (const [bytes, error] of [[Buffer.from([0xc3, 0x28]), /giltig UTF-8/],
    [Buffer.alloc(4 * 1024 * 1024 + 1), /större än 4 MiB/]]) {
    const { elements, requests } = await sourceFixture(() => {});
    chooseFile(elements, bytes);
    await elements["import-source"].emit("click");
    assert.match(elements["import-status"].textContent, error);
    assert.equal(requests.some(r => r.options.method === "PUT"), false);
  }
});

test("import accepts an empty file and rejects mismatched success data", async () => {
  for (const mismatch of [false, true]) {
    const { elements } = await sourceFixture(({ url, options }) => {
      if (options.method !== "PUT") return;
      return jsonResponse(sourceRecord("", {
        source_id: url.split("/").at(-1),
        sha256: mismatch ? "0".repeat(64) : createHash("sha256").update("").digest("hex"),
      }));
    });
    chooseFile(elements, Buffer.alloc(0));
    await elements["import-source"].emit("click");
    assert.match(elements["import-status"].textContent, mismatch ? /utfall är okänt/ : /importerades lokalt/);
  }
});

test("import accepts exactly 4 MiB and retains identity and bytes after uncertain outcomes", async () => {
  const bytes = Buffer.alloc(4 * 1024 * 1024, 97);
  const puts = [];
  const { elements } = await sourceFixture(({ url, options }) => {
    if (options.method !== "PUT") return;
    puts.push({ url, bytes: Buffer.from(options.body) });
    if (puts.length === 1) throw new Error("lost response");
    return jsonResponse(sourceRecord(bytes.toString(), { source_id: url.split("/").at(-1) }));
  });
  chooseFile(elements, bytes);
  await elements["import-source"].emit("click");
  assert.match(elements["import-status"].textContent, /utfall är okänt/);
  await elements["import-source"].emit("click");
  assert.equal(puts.length, 2);
  assert.equal(puts[0].url, puts[1].url);
  assert.deepEqual(puts[0].bytes, puts[1].bytes);
  assert.match(elements["import-status"].textContent, /importerades lokalt/);
});

test("import reports a full project quota as a definite non-write", async () => {
  const { elements } = await sourceFixture(({ options }) => {
    if (options.method === "PUT") return { ok: false, status: 507 };
  });
  chooseFile(elements, Buffer.from("source"));
  await elements["import-source"].emit("click");
  assert.match(elements["import-status"].textContent, /lagringsutrymme är fullt/);
  assert.match(elements["import-status"].textContent, /Inget innehåll sparades/);
  assert.doesNotMatch(elements["import-status"].textContent, /Utfallet kan vara okänt/);
});

test("invalid import response and context changes never claim success or retry automatically", async () => {
  for (const change of ["invalid", "token", "repository", "session", "file"]) {
    let resolve;
    let putUrl;
    const { elements, requests } = await sourceFixture(({ url, options }) => {
      if (options.method !== "PUT") return;
      putUrl = url;
      return new Promise(r => { resolve = r; });
    });
    chooseFile(elements, Buffer.from("synthetic"));
    const importing = elements["import-source"].emit("click");
    while (!resolve) await new Promise(r => setImmediate(r));
    if (change === "token" || change === "repository") elements[change].emit("input");
    if (change === "session") elements["new-session"].emit("click");
    if (change === "file") chooseFile(elements, Buffer.from("other"));
    resolve(jsonResponse(sourceRecord("synthetic", {
      source_id: change === "invalid" ? sourceId(1) : putUrl.split("/").at(-1),
    })));
    await importing;
    assert.match(elements["import-status"].textContent, /utfall är okänt/);
    assert.equal(requests.filter(r => r.options.method === "PUT").length, 1);
    if (change !== "invalid") assert.equal(elements["import-source"].disabled, true);
    await elements["abandon-source-import"].emit("click");
    assert.match(elements["import-status"].textContent, /övergavs/);
  }
});

test("import requires confirmation and a freshly verified session project", async () => {
  let binding = sourceProject;
  const { elements, context, requests, session } = await sourceFixture(({ url, session }) =>
    url.startsWith("/v1/session/project?") ? jsonResponse({ sessionId: session, projectId: binding }) : undefined);
  chooseFile(elements, Buffer.from("synthetic"));
  context.window.confirm = () => false;
  await elements["import-source"].emit("click");
  assert.equal(requests.some(r => r.options.method === "PUT"), false);
  context.window.confirm = () => true;
  binding = sourceId(2);
  await elements["import-source"].emit("click");
  assert.equal(requests.some(r => r.options.method === "PUT"), false);
  assert.match(elements["import-status"].textContent, /före överföring/);
  assert.ok(session);
});

test("changed context during file read or project preflight never starts a PUT", async () => {
  for (const stage of ["file", "project"]) {
    let resolve;
    let verifying = false;
    const { elements, requests, session } = await sourceFixture(({ url }) => {
      if (verifying && url.startsWith("/v1/session/project?")) return new Promise(r => { resolve = r; });
    });
    chooseFile(elements, Buffer.from("synthetic"));
    if (stage === "file") {
      elements["source-file"].files[0].arrayBuffer = () => new Promise(r => { resolve = r; });
    } else verifying = true;
    const importing = elements["import-source"].emit("click");
    while (!resolve) await new Promise(r => setImmediate(r));
    if (stage === "file") chooseFile(elements, Buffer.from("other"));
    else elements.repository.emit("input");
    resolve(stage === "file" ? Uint8Array.from(Buffer.from("synthetic")).buffer
      : jsonResponse({ sessionId: session, projectId: sourceProject }));
    await importing;
    assert.equal(requests.some(r => r.options.method === "PUT"), false);
  }
});

test("Copilot cannot import and a project reload invalidates an uncertain retry", async () => {
  const { elements, requests } = await sourceFixture(({ url, options }) => {
    if (options.method === "PUT") throw new Error("lost");
    if (url === "/v1/sessions") return jsonResponse({
      sessionId: sourceId(3), provider: "copilot-chat-only", model: "synthetic",
    });
    if (url === "/v1/copilot/sessions/clear") return jsonResponse({ cleared: true });
  });
  chooseFile(elements, Buffer.from("synthetic"));
  await elements["import-source"].emit("click");
  await elements["load-projects"].emit("click");
  assert.equal(elements["import-source"].disabled, true);
  await elements["import-source"].emit("click");
  assert.equal(requests.filter(r => r.options.method === "PUT").length, 1);
  await elements["new-copilot"].emit("click");
  assert.equal(elements["clear-copilot"].disabled, false);
  assert.deepEqual(JSON.parse(requests.at(-1).options.body), { repositoryId: repo, model: "synthetic", authMode: "server", provider: "copilot-chat-only" });
  assert.equal(elements["import-source"].disabled, true);
  await elements["import-source"].emit("click");
  assert.equal(requests.filter(r => r.options.method === "PUT").length, 1);
  await elements["clear-copilot"].emit("click");
  assert.equal(elements["clear-copilot"].disabled, true);
  assert.match(elements["import-status"].textContent, /utfall är okänt/);
  assert.match(elements.status.textContent, /avslutad/);
  assert.deepEqual(JSON.parse(requests.at(-1).options.body), { sessionId: sourceId(3), repositoryId: repo });
  assert.equal(requests.filter(r => r.options.method === "PUT").length, 1);
});

test("PAT Copilot keeps uncertain imported content separate from credentials and chat", async () => {
  const { elements, requests } = await sourceFixture(({ url, options }) => {
    if (options.method === "PUT") throw new Error("lost");
    if (url === "/v1/sessions") return jsonResponse({
      sessionId: sourceId(3), provider: "copilot-chat-only", model: "synthetic",
    });
    if (url === "/v1/copilot/sessions/clear") return jsonResponse({ cleared: true });
  });
  chooseFile(elements, Buffer.from("fixture-source-content"));
  await elements["import-source"].emit("click");
  const sourcePut = requests.find(r => r.options.method === "PUT");
  assert.equal(sourcePut.options.headers["X-JAIne-Copilot-PAT"], undefined);
  assert.match(elements["import-status"].textContent, /utfall är okänt/);
  elements["copilot-auth"].value = "pat";
  elements["copilot-pat"].value = "fixture-pat-a";
  await elements["new-copilot"].emit("click");
  const created = requests.at(-1);
  assert.equal(created.options.headers["X-JAIne-Copilot-PAT"], "fixture-pat-a");
  assert.deepEqual(JSON.parse(created.options.body), { repositoryId: repo, model: "synthetic", authMode: "pat", provider: "copilot-chat-only" });
  assert.equal(created.options.body.includes("fixture-source-content"), false);
  assert.equal(elements["import-source"].disabled, true);
  const count = requests.length;
  await elements["import-source"].emit("click");
  assert.equal(requests.length, count);
  elements.message.value = "fixture-chat";
  await elements["chat-form"].emit("submit");
  const chat = requests.at(-1);
  assert.equal(chat.options.headers["X-JAIne-Copilot-PAT"], "fixture-pat-a");
  assert.deepEqual(JSON.parse(chat.options.body), {
    sessionId: sourceId(3), message: "fixture-chat", context: { repositoryId: repo }, expectedProvider: "copilot-chat-only",
  });
  assert.equal(chat.options.body.includes("fixture-source-content"), false);
  await elements["clear-copilot"].emit("click");
  assert.equal(requests.at(-1).options.headers["X-JAIne-Copilot-PAT"], undefined);
  assert.match(elements["import-status"].textContent, /utfall är okänt/);
  assert.equal(requests.filter(r => r.options.method === "PUT").length, 1);
});

test("reloading a project clears a selected file before a new import", async () => {
  const { elements, requests } = await sourceFixture(() => {});
  chooseFile(elements, Buffer.from("synthetic"));
  await elements["load-projects"].emit("click");
  assert.equal(elements["source-file"].files.length, 0);
  assert.equal(elements["import-source"].disabled, true);
  await elements["import-source"].emit("click");
  assert.equal(requests.some(r => r.options.method === "PUT"), false);
});

const sourceProject = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
const sourceId = n => `00000000-0000-0000-0000-${n.toString(16).padStart(12, "0")}`;
function sourceRecord(text, overrides = {}) {
  return { version: 1, project_id: sourceProject, source_id: sourceId(1),
    sha256: createHash("sha256").update(text).digest("hex"), text, ...overrides };
}
async function sourceFixture(handler) {
  let session;
  const requests = [];
  const fixture = setup(async (url, options) => {
    requests.push({ url, options });
    if (url === "/v1/chat") {
      session = JSON.parse(options.body).sessionId;
      const result = await handler({ url, options, session });
      if (result !== undefined) return result;
      return jsonResponse({ sessionId: session, reply: "Svar", error: null });
    }
    if (url.startsWith("/v1/project-pages?")) return jsonResponse({
      projects: [{ version: 1, id: sourceProject, definition: { name: "Synthetic", description: "" } }],
      nextCursor: null,
    });
    const result = await handler({ url, options, session });
    if (result !== undefined) return result;
    if (url.startsWith("/v1/session/project?")) return jsonResponse({ sessionId: session, projectId: sourceProject });
    if (url.includes("/sources?")) return jsonResponse({ sources: [sourceId(1), sourceId(2)], next_cursor: null });
    throw new Error("unexpected request");
  });
  fixture.elements.message.value = "synthetic";
  await fixture.elements["chat-form"].emit("submit");
  await fixture.elements["load-projects"].emit("click");
  return { ...fixture, requests, session };
}

test("source browsing is explicit, project-verified, and renders only validated text", async () => {
  const text = "<img onerror=alert(1)> å";
  const { elements, requests } = await sourceFixture(({ url }) =>
    url.endsWith(`/sources/${sourceId(1)}`) ? jsonResponse(sourceRecord(text)) : undefined);
  assert.equal(requests.some(r => r.url.includes("/sources")), false);
  await elements["load-sources"].emit("click");
  elements.sources.value = sourceId(1);
  await elements["view-source"].emit("click");
  assert.equal(elements["source-content"].textContent, text);
  assert.equal(elements.conversation.children.length, 2);
  assert.equal(requests.at(-2).url.startsWith("/v1/session/project?"), true);
  assert.equal(requests.at(-1).url, `/v1/projects/${sourceProject}/sources/${sourceId(1)}`);
  assert.ok(requests.every(r => !r.options.method || r.options.method === "POST" && r.url === "/v1/chat"));
  elements.sources.value = sourceId(2);
  elements.sources.emit("change");
  assert.equal(elements["source-content"].textContent, "");
});

test("a selected source is sent only after explicit one-turn consent", async () => {
  const { elements, requests } = await sourceFixture(({ url }) =>
    url.endsWith(`/sources/${sourceId(1)}`) ? jsonResponse(sourceRecord("synthetic private source")) : undefined);
  await elements["load-sources"].emit("click");
  assert.equal(elements["include-source"].disabled, true);
  elements.sources.value = sourceId(1);
  elements.sources.emit("change");
  assert.equal(elements["include-source"].disabled, false);
  assert.equal(elements["include-source"].checked, false);
  await elements["view-source"].emit("click");
  assert.equal(requests.some(r => r.url === "/v1/chat" && r.options.body.includes("synthetic private source")), false);

  elements["include-source"].checked = true;
  elements.message.value = "Use this source";
  await elements["chat-form"].emit("submit");
  const selectedChat = requests.filter(r => r.url === "/v1/chat").at(-1);
  assert.deepEqual(JSON.parse(selectedChat.options.body).projectSource, {
    projectId: sourceProject,
    sourceId: sourceId(1),
  });
  assert.equal(selectedChat.options.body.includes("synthetic private source"), false);
  assert.equal(elements["include-source"].checked, false);

  elements.message.value = "Follow up without source";
  await elements["chat-form"].emit("submit");
  const ordinaryChat = requests.filter(r => r.url === "/v1/chat").at(-1);
  assert.equal(Object.hasOwn(JSON.parse(ordinaryChat.options.body), "projectSource"), false);
});

test("grounded Copilot can use an explicitly selected project source", async () => {
  const session = randomUUID();
  const requests = [];
  const { elements } = setup(async (url, options) => {
    requests.push({ url, options });
    if (url === "/v1/sessions") return jsonResponse({
      sessionId: session, provider: "copilot-2c8-grounded", model: "synthetic",
    });
    if (url.startsWith("/v1/project-pages?")) return jsonResponse({
      projects: [{ version: 1, id: sourceProject, definition: { name: "Synthetic", description: "" } }],
      nextCursor: null,
    });
    if (url.startsWith("/v1/session/project?")) return jsonResponse({sessionId: session, projectId: sourceProject});
    if (url.includes("/sources?")) return jsonResponse({sources: [sourceId(1)], next_cursor: null});
    if (url === "/v1/chat") return jsonResponse({sessionId: session, reply: "Svar", error: null});
    throw new Error("unexpected request");
  });
  elements["copilot-mode"].value = "copilot-2c8-grounded";
  await elements["new-copilot"].emit("click");
  await elements["load-projects"].emit("click");
  await elements["load-sources"].emit("click");
  elements.sources.value = sourceId(1);
  elements.sources.emit("change");
  assert.equal(elements["include-source"].disabled, false);
  elements["include-source"].checked = true;
  elements.message.value = "Use source";
  await elements["chat-form"].emit("submit");
  const body = JSON.parse(requests.find(r => r.url === "/v1/chat").options.body);
  assert.equal(body.expectedProvider, "copilot-2c8-grounded");
  assert.deepEqual(body.projectSource, {projectId: sourceProject, sourceId: sourceId(1)});
});

test("source turn errors consume consent and report actionable failures", async () => {
  for (const [status, message] of [
    [400, /källvalet och providern/],
    [404, /källan kunde inte hittas/],
    [409, /sessionskontexten/],
    [503, /Utfallet kan vara okänt/],
  ]) {
    const { elements, requests } = await sourceFixture(({ url, options }) => {
      if (url === "/v1/chat" && JSON.parse(options.body).projectSource)
        return { ok: false, status };
    });
    await elements["load-sources"].emit("click");
    elements.sources.value = sourceId(1);
    elements.sources.emit("change");
    elements["include-source"].checked = true;
    elements.message.value = "Use source";
    await elements["chat-form"].emit("submit");
    assert.match(elements.status.textContent, message);
    assert.equal(elements["include-source"].checked, false);
    elements.message.value = "Retry without consent";
    await elements["chat-form"].emit("submit");
    const retry = requests.filter(r => r.url === "/v1/chat").at(-1);
    assert.equal(Object.hasOwn(JSON.parse(retry.options.body), "projectSource"), false);
  }
});

test("late source-aware chat replies are discarded after source selection changes", async () => {
  let resolve;
  let chatSession;
  const { elements } = await sourceFixture(({ url, options }) => {
    if (url === "/v1/chat" && JSON.parse(options.body).message === "Source-aware request") {
      chatSession = JSON.parse(options.body).sessionId;
      return new Promise(r => { resolve = r; });
    }
  });
  await elements["load-sources"].emit("click");
  elements.sources.value = sourceId(1);
  elements.sources.emit("change");
  elements["include-source"].checked = true;
  elements.message.value = "Source-aware request";
  const request = elements["chat-form"].emit("submit");
  assert.equal(elements["include-source"].checked, false);
  elements.sources.value = sourceId(2);
  elements.sources.emit("change");
  resolve(jsonResponse({ sessionId: chatSession, reply: "late source answer", error: null }));
  await request;
  assert.equal(elements.conversation.children.some(turn => turn.textContent.includes("late source answer")), false);
});

test("a known source ID can be read directly without listing, using the same validation", async () => {
  const id = sourceId(5001);
  const text = "<b>synthetic</b>";
  const { elements, requests } = await sourceFixture(({ url }) =>
    url.endsWith(`/sources/${id}`) ? jsonResponse(sourceRecord(text, { source_id: id })) : undefined);
  for (const invalid of ["../sources", sourceId(10).toUpperCase(), `${id}?other=1`, ""]) {
    elements["source-id"].value = invalid;
    elements["source-id"].emit("input");
    assert.equal(elements["view-source-id"].disabled, true);
    await elements["view-source-id"].emit("click");
  }
  assert.equal(requests.some(r => r.url.includes("/sources")), false);
  elements["source-id"].value = id;
  elements["source-id"].emit("input");
  assert.equal(elements["view-source-id"].disabled, false);
  await elements["view-source-id"].emit("click");
  assert.equal(requests.at(-2).url.startsWith("/v1/session/project?"), true);
  assert.equal(requests.at(-1).url, `/v1/projects/${sourceProject}/sources/${id}`);
  assert.equal(elements["source-content"].textContent, text);
  assert.equal(elements.conversation.children.length, 2);
  assert.equal(requests.some(r => r.url.includes("/sources?")), false);
  elements["source-id"].value = sourceId(3);
  elements["source-id"].emit("input");
  assert.equal(elements["source-content"].textContent, "");
});

test("direct source lookup fails closed for changed binding, missing data and bad digest", async () => {
  for (const failure of ["binding", "missing", "digest"]) {
    let active = false;
    const id = sourceId(5001);
    const { elements, requests } = await sourceFixture(({ url, session }) => {
      if (active && failure === "binding" && url.startsWith("/v1/session/project?"))
        return jsonResponse({ sessionId: session, projectId: null });
      if (url.endsWith(`/sources/${id}`)) return failure === "missing"
        ? { ok: false, status: 404 }
        : jsonResponse(sourceRecord("synthetic", { source_id: id, sha256: "0".repeat(64) }));
    });
    active = true;
    elements["source-id"].value = id;
    elements["source-id"].emit("input");
    await elements["view-source-id"].emit("click");
    assert.equal(elements["source-content"].textContent, "");
    assert.match(elements["source-status"].textContent, /kunde inte läsas/);
    assert.ok(elements["source-status"].textContent.includes(id));
    if (failure === "binding") assert.equal(requests.some(r => r.url.endsWith(`/sources/${id}`)), false);
  }
});

test("an uncertain import can be inspected by ID without listing or another write", async () => {
  let storedId;
  const { elements, requests } = await sourceFixture(({ url, options }) => {
    if (options.method === "PUT") {
      storedId = url.split("/").at(-1);
      throw new Error("synthetic lost response");
    }
    if (storedId && url.endsWith(`/sources/${storedId}`))
      return jsonResponse(sourceRecord("synthetic", { source_id: storedId }));
  });
  chooseFile(elements, Buffer.from("synthetic"));
  await elements["import-source"].emit("click");
  assert.match(elements["import-status"].textContent, /utfall är okänt/);
  elements["source-id"].value = storedId;
  elements["source-id"].emit("input");
  await elements["view-source-id"].emit("click");
  assert.equal(elements["source-content"].textContent, "synthetic");
  assert.match(elements["import-status"].textContent, /utfall är okänt/);
  assert.equal(requests.filter(r => r.options.method === "PUT").length, 1);
  assert.equal(requests.some(r => r.url.includes("/sources?")), false);
});

test("direct lookup discards late results after ID or session context changes", async () => {
  for (const change of ["id", "token", "session"]) {
    let resolve;
    const id = sourceId(5001);
    const { elements } = await sourceFixture(({ url }) =>
      url.endsWith(`/sources/${id}`) ? new Promise(r => { resolve = r; }) : undefined);
    elements["source-id"].value = id;
    elements["source-id"].emit("input");
    const pending = elements["view-source-id"].emit("click");
    while (!resolve) await Promise.resolve();
    if (change === "id") {
      elements["source-id"].value = sourceId(2);
      elements["source-id"].emit("input");
    } else if (change === "token") elements.token.emit("input");
    else elements["new-session"].emit("click");
    resolve(jsonResponse(sourceRecord("synthetic", { source_id: id })));
    await pending;
    assert.equal(elements["source-content"].textContent, "");
    if (change !== "id") assert.equal(elements["source-id"].value, "");
  }
});

test("source pages validate ordering, identity, cursor and size", async () => {
  for (const page of [
    { sources: ["AAAAAAAA-AAAA-AAAA-AAAA-AAAAAAAAAAAA"], next_cursor: null },
    { sources: [sourceId(2), sourceId(1)], next_cursor: null },
    { sources: [sourceId(1), sourceId(1)], next_cursor: null },
    { sources: [sourceId(1)], next_cursor: sourceId(1) },
    { sources: Array(101).fill(sourceId(1)), next_cursor: null },
    { sources: [], next_cursor: null, extra: true },
    { sources: [], next_cursor: null, padding: "x".repeat(16384) },
  ]) {
    const { elements } = await sourceFixture(({ url }) => url.includes("/sources?") ? jsonResponse(page) : undefined);
    await elements["load-sources"].emit("click");
    assert.equal(elements.sources.children.length, 0);
    assert.equal(elements["more-sources"].disabled, true);
    assert.match(elements["source-status"].textContent, /kunde inte hämtas/);
  }
});

test("source pagination validates cursors and stops at 5000", async () => {
  let pages = 0;
  const { elements } = await sourceFixture(({ url }) => {
    if (!url.includes("/sources?")) return;
    const query = new URLSearchParams(url.split("?")[1]);
    assert.equal(query.get("limit"), "100");
    assert.equal(query.get("after"), pages ? sourceId(pages * 100) : null);
    const ids = Array.from({ length: 100 }, (_, i) => sourceId(pages * 100 + i + 1));
    pages++;
    return jsonResponse({ sources: ids, next_cursor: ids.at(-1) });
  });
  await elements["load-sources"].emit("click");
  for (let i = 1; i < 50; i++) await elements["more-sources"].emit("click");
  assert.equal(elements.sources.children.length, 5001);
  assert.equal(elements["more-sources"].disabled, true);
  await elements["more-sources"].emit("click");
  assert.equal(pages, 50);
  assert.match(elements["source-status"].textContent, /5 000/);
});

test("source reads enforce identities, digest, valid UTF-8 and exact byte limit", async () => {
  const valid = "😀".repeat(262144);
  for (const [record, accepted] of [
    [sourceRecord("\ufeffsynthetic"), true],
    [sourceRecord(valid), true],
    [sourceRecord("\0".repeat(4 * 1024 * 1024)), true],
    [sourceRecord("\0".repeat(4 * 1024 * 1024) + "x"), false],
    [sourceRecord("\ud800"), false],
    [sourceRecord("synthetic", { project_id: sourceId(2) }), false],
    [sourceRecord("synthetic", { source_id: sourceId(2) }), false],
    [sourceRecord("synthetic", { sha256: "0".repeat(64) }), false],
    [sourceRecord("synthetic", { extra: true }), false],
  ]) {
    const { elements } = await sourceFixture(({ url }) =>
      url.endsWith(`/sources/${sourceId(1)}`) ? jsonResponse(record) : undefined);
    await elements["load-sources"].emit("click");
    elements.sources.value = sourceId(1);
    await elements["view-source"].emit("click");
    assert.equal(elements["source-content"].textContent, accepted ? record.text : "");
    if (!accepted) assert.match(elements["source-status"].textContent, /kunde inte läsas/);
  }
});

test("late source pages do not repopulate a changed context", async () => {
  for (const change of ["token", "repository", "session", "source"]) {
    let resolve;
    const { elements } = await sourceFixture(({ url }) =>
      url.includes("/sources?") ? new Promise(r => { resolve = r; }) : undefined);
    const loading = elements["load-sources"].emit("click");
    while (!resolve) await Promise.resolve();
    if (change === "token" || change === "repository") elements[change].emit("input");
    if (change === "session") elements["new-session"].emit("click");
    if (change === "source") elements.sources.emit("change");
    resolve(jsonResponse({ sources: [sourceId(1)], next_cursor: null }));
    await loading;
    assert.equal(elements.sources.children.length, 0);
    assert.equal(elements["source-content"].textContent, "");
  }
});

test("source browsing stops before content on changed project binding", async () => {
  let checks = 0;
  const { elements, requests, session } = await sourceFixture(({ url, session }) => {
    if (url.startsWith("/v1/session/project?") && ++checks === 3) {
      return jsonResponse({ sessionId: session, projectId: null });
    }
  });
  await elements["load-sources"].emit("click");
  elements.sources.value = sourceId(1);
  await elements["view-source"].emit("click");
  assert.equal(requests.some(r => r.url.endsWith(`/sources/${sourceId(1)}`)), false);
  assert.equal(elements.sources.children.length, 0);
  assert.match(elements["source-status"].textContent, /kunde inte läsas/);
  assert.ok(session);
});

test("late source verification and reads are discarded on context or selection changes", async () => {
  for (const stage of ["verification", "read", "digest"]) {
    for (const change of ["token", "repository", "session", "source"]) {
      let resolve;
      let suspended = false;
      let active = false;
      const { elements, requests, context, session } = await sourceFixture(({ url }) => {
        if (active && ((stage === "verification" && url.startsWith("/v1/session/project?")) ||
            (stage === "read" && url.endsWith(`/sources/${sourceId(1)}`)))) {
          suspended = true;
          return new Promise(r => { resolve = r; });
        }
        if (url.endsWith(`/sources/${sourceId(1)}`)) return jsonResponse(sourceRecord("private"));
      });
      await elements["load-sources"].emit("click");
      elements.sources.value = sourceId(1);
      if (stage === "digest") context.crypto.subtle = { digest: () => {
        suspended = true;
        return new Promise(r => { resolve = r; });
      } };
      active = true;
      const waiting = elements["view-source"].emit("click");
      while (!suspended) await new Promise(r => setTimeout(r, 0));
      if (change === "token" || change === "repository") elements[change].emit("input");
      if (change === "session") elements["new-session"].emit("click");
      if (change === "source") {
        elements.sources.value = sourceId(2);
        elements.sources.emit("change");
      }
      const contentRequests = requests.filter(r => r.url.endsWith(`/sources/${sourceId(1)}`)).length;
      if (stage === "verification") resolve(jsonResponse({ sessionId: session, projectId: sourceProject }));
      if (stage === "read") resolve(jsonResponse(sourceRecord("private")));
      if (stage === "digest") resolve(await webcrypto.subtle.digest("SHA-256", new TextEncoder().encode("private")));
      await waiting;
      assert.equal(elements["source-content"].textContent, "");
      if (stage === "verification") assert.equal(contentRequests, 0);
    }
  }
});

test("Copilot opt-in starts a fresh separate session before sending", async () => {
  const requests = [];
  const id = randomUUID();
  const { elements } = setup(async (url, options) => {
    requests.push({ url, body: JSON.parse(options.body) });
    if (url === "/v1/sessions") return jsonResponse({ sessionId: id, provider: "copilot-chat-only", model: "synthetic" });
    return jsonResponse({ sessionId: id, reply: "synthetic answer", error: null });
  });
  elements["artifact-content"].textContent = "old project content";
  elements.revisions.appendChild(new Element());
  await elements["new-copilot"].emit("click");
  assert.equal(requests[0].url, "/v1/sessions");
  assert.deepEqual(requests[0].body, { repositoryId: repo, model: "synthetic", authMode: "server", provider: "copilot-chat-only" });
  assert.equal(requests.length, 1);
  assert.match(elements.status.textContent, /Lokal Copilot-session skapad/);
  assert.match(elements.status.textContent, /Modellen finns i providerns aktuella modellkatalog/);
  assert.equal(elements["load-models"].disabled, false);
  assert.equal(elements["load-projects"].disabled, true);
  assert.equal(elements["load-artifacts"].disabled, true);
  assert.equal(elements["load-sources"].disabled, true);
  elements["source-id"].value = sourceId(1);
  elements["source-id"].emit("input");
  assert.equal(elements["view-source-id"].disabled, true);
  await elements["view-source-id"].emit("click");
  assert.equal(requests.some(r => r.url.includes("/sources")), false);
  assert.equal(elements["load-revisions"].disabled, true);
  assert.equal(elements.revisions.children.length, 0);
  assert.equal(elements["artifact-content"].textContent, "");
  elements.message.value = "new prompt";
  await elements["chat-form"].emit("submit");
  assert.equal(requests[1].url, "/v1/chat");
  assert.equal(requests[1].body.sessionId, id);
  assert.equal(elements.conversation.children[1].textContent, "JAIne: synthetic answer");
  assert.equal(elements["load-projects"].disabled, true);
  assert.equal(elements["load-artifacts"].disabled, true);
  assert.equal(elements["load-sources"].disabled, true);
});

test("switching from populated project sources and artifacts to Copilot clears and isolates them", async () => {
  const copilotId = randomUUID();
  const revision = randomUUID();
  const { elements, requests } = await sourceFixture(({ url }) => {
    if (url.includes("/artifact-pages?")) return jsonResponse({
      artifacts: [{ name: "state", revision }], next_cursor: null,
    });
    if (url.endsWith(`/artifacts/state/revisions/${revision}`)) {
      return jsonResponse({ version: 1, project_id: sourceProject, name: "state", revision, text: "artifact private" });
    }
    if (url.endsWith(`/sources/${sourceId(1)}`)) return jsonResponse(sourceRecord("source private"));
    if (url === "/v1/sessions") {
      return jsonResponse({ sessionId: copilotId, provider: "copilot-chat-only", model: "synthetic" });
    }
  });
  await elements["load-sources"].emit("click");
  elements.sources.value = sourceId(1);
  await elements["view-source"].emit("click");
  await elements["load-artifacts"].emit("click");
  elements.artifacts.value = "state";
  await elements["view-artifact"].emit("click");
  assert.equal(elements["source-content"].textContent, "source private");
  assert.equal(elements["artifact-content"].textContent, "artifact private");
  assert.equal(elements.projects.children.length, 1);
  elements["include-source"].checked = true;
  await elements["new-copilot"].emit("click");
  assert.equal(elements["include-source"].checked, false);
  for (const id of ["sources", "artifacts", "revisions", "projects"]) assert.equal(elements[id].children.length, 0);
  for (const id of ["source-content", "artifact-content", "source-status", "artifact-status"]) {
    assert.equal(elements[id].textContent, "");
  }
  for (const id of ["load-sources", "more-sources", "view-source", "sources", "load-projects",
    "select-project", "load-artifacts", "view-artifact", "load-revisions", "view-revision"]) {
    assert.equal(elements[id].disabled, true);
  }
  assert.match(elements["current-project"].textContent, /okänt/);
  const count = requests.length;
  for (const id of ["load-sources", "more-sources", "view-source", "load-projects", "select-project",
    "load-artifacts", "more-artifacts", "view-artifact", "load-revisions", "more-revisions", "view-revision"]) {
    await elements[id].emit("click");
  }
  assert.equal(requests.length, count);
  assert.deepEqual(JSON.parse(requests.at(-1).options.body), { repositoryId: repo, model: "synthetic", authMode: "server", provider: "copilot-chat-only" });
  elements.message.value = "synthetic message";
  await elements["chat-form"].emit("submit");
  assert.deepEqual(JSON.parse(requests.at(-1).options.body), {
    sessionId: copilotId, message: "synthetic message", context: { repositoryId: repo }, expectedProvider: "copilot-chat-only",
  });
  assert.equal(elements["load-sources"].disabled, true);
  assert.equal(elements["load-artifacts"].disabled, true);
  assert.equal(elements["load-projects"].disabled, true);
});

test("late source work cannot cross a reset into a Copilot session", async () => {
  for (const stage of ["verification", "page", "read", "digest"]) {
    let active = false;
    let resolve;
    const copilotId = randomUUID();
    const { elements, requests, context, session } = await sourceFixture(({ url }) => {
      if (url === "/v1/sessions") return jsonResponse({
        sessionId: copilotId, provider: "copilot-chat-only", model: "synthetic",
      });
      if (active && ((stage === "verification" && url.startsWith("/v1/session/project?")) ||
          (stage === "page" && url.includes("/sources?")) ||
          (stage === "read" && url.endsWith(`/sources/${sourceId(1)}`)))) {
        return new Promise(r => { resolve = r; });
      }
      if (url.endsWith(`/sources/${sourceId(1)}`)) return jsonResponse(sourceRecord("source private"));
    });
    if (stage !== "page") {
      await elements["load-sources"].emit("click");
      elements.sources.value = sourceId(1);
    }
    if (stage === "digest") context.crypto.subtle = { digest: () => new Promise(r => { resolve = r; }) };
    active = true;
    const waiting = elements[stage === "page" ? "load-sources" : "view-source"].emit("click");
    while (!resolve) await new Promise(r => setTimeout(r, 0));
    const prior = requests.length;
    await elements["new-copilot"].emit("click");
    assert.equal(requests.length, prior);
    elements["new-session"].emit("click");
    await elements["new-copilot"].emit("click");
    const count = requests.length;
    if (stage === "verification") resolve(jsonResponse({ sessionId: session, projectId: sourceProject }));
    if (stage === "page") resolve(jsonResponse({ sources: [sourceId(1)], next_cursor: null }));
    if (stage === "read") resolve(jsonResponse(sourceRecord("source private")));
    if (stage === "digest") resolve(await webcrypto.subtle.digest("SHA-256", new TextEncoder().encode("source private")));
    await waiting;
    assert.equal(requests.length, count);
    assert.equal(elements.sources.children.length, 0);
    assert.equal(elements["source-content"].textContent, "");
    assert.equal(elements["source-status"].textContent, "");
    assert.equal(elements["load-sources"].disabled, true);
    assert.match(elements["current-model"].textContent, /Copilot/);
  }
});

test("Copilot model is explicit and clearing ends only the current session", async () => {
  const calls = [];
  const id = randomUUID();
  const { elements } = setup(async (url, options) => {
    calls.push({ url, body: JSON.parse(options.body) });
    if (url === "/v1/sessions") return jsonResponse({ sessionId: id, provider: "copilot-chat-only", model: "synthetic" });
    return jsonResponse({ cleared: true });
  });
  elements["copilot-model"].value = " invalid ";
  await elements["new-copilot"].emit("click");
  assert.equal(calls.length, 0);
  elements["copilot-model"].value = "synthetic";
  await elements["new-copilot"].emit("click");
  elements["copilot-model"].value = "other";
  await elements["clear-copilot"].emit("click");
  assert.deepEqual(calls[1], { url: "/v1/copilot/sessions/clear", body: { sessionId: id, repositoryId: repo } });
  assert.equal(elements["clear-copilot"].disabled, true);
  assert.match(elements.status.textContent, /Serverns token påverkas inte/);
});

test("Copilot rejects a mismatched model response", async () => {
  const { elements } = setup(async () => jsonResponse({ sessionId: randomUUID(), provider: "copilot-chat-only", model: "other" }));
  await elements["new-copilot"].emit("click");
  assert.match(elements.status.textContent, /lokala Copilot-sessionen kunde inte skapas/);
  assert.equal(elements["clear-copilot"].disabled, true);
});

test("PAT is opt-in, kept per session, and never sent on unrelated requests", async () => {
  const calls = [];
  const id = randomUUID();
  const { elements } = setup(async (url, options) => {
    calls.push({ url, options });
    if (url === "/v1/sessions") return jsonResponse({ sessionId: id, provider: "copilot-chat-only", model: "synthetic" });
    if (url === "/v1/copilot/sessions/clear") return jsonResponse({ cleared: true });
    return jsonResponse({ sessionId: id, reply: "synthetic answer", error: null });
  });
  elements["copilot-auth"].value = "pat";
  elements["copilot-pat"].value = "fixture-pat-a";
  await elements["new-copilot"].emit("click");
  assert.equal(elements["copilot-pat"].value, "");
  assert.equal(calls[0].options.headers["X-JAIne-Copilot-PAT"], "fixture-pat-a");
  assert.equal(calls[0].options.body.includes("fixture-pat-a"), false);
  elements.message.value = "fixture-pat-a";
  await elements["chat-form"].emit("submit");
  assert.equal(calls.length, 1);
  assert.match(elements.status.textContent, /skickades inte/);
  elements["copilot-pat"].value = "fixture-pat-b";
  elements.message.value = "synthetic prompt";
  await elements["chat-form"].emit("submit");
  assert.equal(calls[1].options.headers["X-JAIne-Copilot-PAT"], "fixture-pat-a");
  await elements["clear-copilot"].emit("click");
  assert.equal(elements["copilot-pat"].value, "");
  assert.equal(calls[2].options.headers["X-JAIne-Copilot-PAT"], undefined);
  elements.message.value = "local prompt";
  await elements["chat-form"].emit("submit");
  assert.equal(calls[3].options.headers["X-JAIne-Copilot-PAT"], undefined);
});

test("PAT selection rejects wrong credentials without requests", async () => {
  const calls = [];
  const { elements } = setup(async (url, options) => { calls.push({ url, options }); });
  for (const [mode, pat] of [["pat", ""], ["pat", "secret"], ["pat", "bad token"], ["pat", "synthetic"], ["server", "fixture-pat-a"]]) {
    elements["copilot-auth"].value = mode;
    elements["copilot-pat"].value = pat;
    await elements["new-copilot"].emit("click");
    assert.equal(elements["copilot-pat"].value, "");
  }
  elements["copilot-auth"].value = "pat";
  elements["copilot-model"].value = "prefix-fixture-pat-a";
  elements["copilot-pat"].value = "fixture-pat-a";
  await elements["new-copilot"].emit("click");
  assert.equal(calls.length, 0);
});

test("local project creation stays separate from a Copilot conversation", async () => {
  const calls = [];
  const sessionId = randomUUID();
  const projectId = randomUUID();
  const { elements } = setup(async (url, options) => {
    calls.push({ url, body: options.body ? JSON.parse(options.body) : null });
    if (url === "/v1/capabilities") return jsonResponse({ version: 1, projectCreation: { idempotencyKey: true } });
    if (url === "/v1/projects") return {
      ...jsonResponse({ version: 1, id: projectId, definition: { name: "private project", description: "" } }), status: 201,
    };
    if (url === "/v1/sessions") return jsonResponse({ sessionId, provider: "copilot-chat-only", model: "synthetic" });
    return jsonResponse({ sessionId, reply: "synthetic answer", error: null });
  });
  elements["project-name"].value = "private project";
  await elements["create-project"].emit("click");
  await elements["new-copilot"].emit("click");
  elements.message.value = "hello";
  await elements["chat-form"].emit("submit");
  assert.deepEqual(calls.map(call => call.url), ["/v1/capabilities", "/v1/projects", "/v1/sessions", "/v1/chat"]);
  assert.deepEqual(calls[2].body, { repositoryId: repo, model: "synthetic", authMode: "server", provider: "copilot-chat-only" });
  assert.deepEqual(calls[3].body, { sessionId, message: "hello", context: { repositoryId: repo }, expectedProvider: "copilot-chat-only" });
  assert.equal(elements["load-projects"].disabled, true);
  assert.equal(elements["select-project"].disabled, true);
});

test("project creation is explicit, capability-gated and independent of a session", async () => {
  const calls = [];
  const projectId = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
  const { elements } = setup(async (url, options) => {
    calls.push({ url, options });
    if (url === "/v1/capabilities") return jsonResponse({ version: 1, projectCreation: { idempotencyKey: true } });
    return { ...jsonResponse({ version: 1, id: projectId, definition: { name: "<projekt>", description: "" } }), status: 201 };
  });
  elements.repository.value = "";
  elements["project-name"].value = "<projekt>";
  assert.equal(calls.length, 0);
  await elements["create-project"].emit("click");
  assert.deepEqual(calls.map(call => call.url), ["/v1/capabilities", "/v1/projects"]);
  assert.equal(calls[1].options.headers.Authorization, "Bearer secret");
  assert.match(calls[1].options.headers["Idempotency-Key"], /^[0-9a-f-]{36}$/);
  assert.deepEqual(JSON.parse(calls[1].options.body), { name: "<projekt>", description: "" });
  assert.match(elements["creation-status"].textContent, /<projekt>/);
  assert.match(elements["creation-status"].textContent, /Ingen session/);
});

test("IMS project library reads paginated run history without an active chat", async () => {
  const projectId = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
  const planSourceId = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
  const runs = Array.from({ length: 101 }, (_, index) => {
    const id = (index + 1).toString(16).padStart(8, "0");
    return {
      id: `${id}-0000-0000-0000-${id}0000`,
      projectId,
      createdAtMs: (index + 1) * 1000,
      planSourceId,
      revision: 1,
      sourceCount: 2,
      baselineSha256: "a".repeat(64),
      targetRepositoryId: null,
      phase: "g0",
      status: "in_progress",
    };
  });
  const calls = [];
  const latestRun = {
    version: 1,
    revision: 1,
    id: runs[100].id,
    projectId,
    createdAtMs: runs[100].createdAtMs,
    plan: { sourceId: planSourceId, sha256: "b".repeat(64) },
    sourceBaseline: [{ sourceId: "cccccccc-cccc-cccc-cccc-cccccccccccc", sha256: "c".repeat(64) },
      { sourceId: "dddddddd-dddd-dddd-dddd-dddddddddddd", sha256: "d".repeat(64) }],
    baselineSha256: "a".repeat(64),
    targetRepositoryId: null,
    phase: "g0",
    status: "in_progress",
    gateEvidence: [],
    decisions: [],
    generatedModels: [],
  };
  const { elements } = setup(async url => {
    calls.push(url);
    if (url === "/v1/project-pages?limit=10") {
      return jsonResponse({
        projects: [{ version: 1, id: projectId, definition: { name: "IMS-plan", description: "" } }],
        nextCursor: null,
      });
    }
    if (url === `/v1/projects/${projectId}/ims/runs?limit=100`) {
      return jsonResponse({ runs: runs.slice(0, 100), nextCursor: runs[99].id });
    }
    if (url === `/v1/projects/${projectId}/ims/runs?limit=100&after=${runs[99].id}`) {
      return jsonResponse({ runs: runs.slice(100), nextCursor: null });
    }
    if (url === `/v1/projects/${projectId}/sources?limit=100`) {
      return jsonResponse({ sources: [], next_cursor: null });
    }
    if (url === `/v1/projects/${projectId}/ims/runs/${runs[100].id}`) {
      return jsonResponse(latestRun);
    }
    throw new Error(`unexpected request: ${url}`);
  });
  elements.repository.value = "";
  await elements["load-ims-projects"].emit("click");
  assert.equal(elements["ims-project-list"].children.length, 1);
  const projectCard = elements["ims-project-list"].children[0];
  await projectCard.children[2].emit("click");
  assert.equal(calls.length, 5);
  assert.equal(elements["ims-runs"].children.length, 101);
  assert.match(elements["ims-project-summary"].textContent, /Senaste fas: G0/);
  assert.match(elements["ims-project-summary"].textContent, /Pågår/);
  assert.match(elements["ims-project-next"].textContent, /2 källor/);
  assert.match(elements["ims-runs"].children[0].children[0].children[0].textContent, /Senaste körning/);
  assert.match(elements["ims-runs"].children[0].children[0].children[4].textContent, new RegExp(runs[100].id));
  assert.ok(calls.every(url => !url.includes("/session/") && !url.includes("/chat")));
});

test("IMS rerun selects a historical baseline, compares sources and creates a gated fork", async () => {
  const projectId = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
  const planSourceId = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
  const sourceRunId = "cccccccc-cccc-cccc-cccc-cccccccccccc";
  const evidenceRevision = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";
  const supplementalSourceId = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
  const sourceText = "# Filled IMS plan\n";
  const sourceHash = createHash("sha256").update(sourceText).digest("hex");
  const supplementalText = "# Supplemental source\n";
  const supplementalHash = createHash("sha256").update(supplementalText).digest("hex");
  const sourceRun = {
    version: 1, revision: 1, id: sourceRunId, projectId, createdAtMs: 1,
    plan: { sourceId: planSourceId, sha256: sourceHash },
    sourceBaseline: [{ sourceId: supplementalSourceId, sha256: supplementalHash }],
    baselineSha256: "e".repeat(64), targetRepositoryId: repo, phase: "g1", status: "complete",
    gateEvidence: [{ gate: "g0", artifactName: "G0-CONSULTANT.md", artifactRevision: evidenceRevision }],
    decisions: [{
      id: "ffffffff-ffff-4fff-8fff-ffffffffffff", gate: "g0", actor: "consultant",
      outcome: "accepted", decidedAtMs: 1,
    }],
    generatedModels: [], inheritedRunIds: [],
  };
  const calls = [];
  let rerunRecord = null;
  const fetch = async (url, options = {}) => {
    calls.push({url, options});
    if (url === "/v1/project-pages?limit=10") {
      return jsonResponse({
        projects: [{ version: 1, id: projectId, definition: { name: "IMS test", description: "" } }],
        nextCursor: null,
      });
    }
    if (url === `/v1/projects/${projectId}/ims/runs?limit=100`) {
      const run = rerunRecord || sourceRun;
      return jsonResponse({ runs: [{
        id: run.id, projectId, revision: run.revision, createdAtMs: run.createdAtMs,
        planSourceId, sourceCount: run.sourceBaseline.length, baselineSha256: run.baselineSha256,
        targetRepositoryId: run.targetRepositoryId, phase: run.phase, status: run.status,
      }], nextCursor: null });
    }
    if (url === `/v1/projects/${projectId}/sources?limit=100`) {
      return jsonResponse({ sources: [planSourceId, supplementalSourceId], next_cursor: null });
    }
    if ([planSourceId, supplementalSourceId].some(id => url === `/v1/projects/${projectId}/sources/${id}`)) {
      const sourceId = url.split("/").at(-1);
      const text = sourceId === planSourceId ? sourceText : supplementalText;
      const sha256 = sourceId === planSourceId ? sourceHash : supplementalHash;
      return jsonResponse({
        version: 1, project_id: projectId, source_id: sourceId, sha256, text,
      });
    }
    if (url === `/v1/projects/${projectId}/ims/runs/${sourceRunId}`) {
      return jsonResponse(sourceRun);
    }
    if (url === `/v1/projects/${projectId}/ims/runs` && options.method === "POST") {
      const payload = JSON.parse(options.body);
      assert.equal(payload.planSourceId, planSourceId);
      assert.deepEqual(payload.sourceIds, [supplementalSourceId]);
      assert.equal(payload.targetRepositoryId, repo);
      assert.equal(payload.sourceRunId, sourceRunId);
      assert.equal(payload.startPhase, "g1");
      assert.match(payload.rerunReview.sourceChanges, /Baslinje: exakt match/);
      assert.equal(payload.rerunReview.expectedChanges, "Keep the approved model unchanged.");
      assert.equal(payload.rerunReview.observedCurrentState, "Readback matches the approved model.");
      rerunRecord = {
        version: 1, revision: 1, id: payload.runId, projectId, createdAtMs: 2,
        plan: sourceRun.plan, sourceBaseline: sourceRun.sourceBaseline,
        baselineSha256: sourceRun.baselineSha256,
        targetRepositoryId: repo, phase: "g1", status: "in_progress",
        gateEvidence: sourceRun.gateEvidence, decisions: sourceRun.decisions,
        generatedModels: [], forkedFromRunId: sourceRunId, inheritedRunIds: [sourceRunId],
        rerunReview: payload.rerunReview,
      };
      return jsonResponse(rerunRecord);
    }
    if (rerunRecord && url === `/v1/projects/${projectId}/ims/runs/${rerunRecord.id}`) {
      return jsonResponse(rerunRecord);
    }
    throw new Error(`unexpected request: ${url}`);
  };
  const { elements } = setup(fetch);
  elements.repository.value = repo;
  await elements["load-ims-projects"].emit("click");
  await elements["ims-project-list"].children[0].children[2].emit("click");
  const sourceCard = elements["ims-runs"].children[0].children[0];
  await sourceCard.children[5].emit("click");
  const supplementalChoice = elements["ims-source-choices"].children[1].children[0];
  supplementalChoice.checked = true;
  supplementalChoice.emit("change");
  elements["ims-plan-source"].value = planSourceId;
  await elements["ims-rerun-compare"].emit("click");
  assert.match(elements["ims-rerun-source-diff"].textContent, /Baslinje: exakt match/,
    elements["ims-rerun-status"].textContent);
  assert.ok(elements["ims-rerun-phase"].children.some(option => option.value === "g1"));
  elements["ims-rerun-confirm"].checked = true;
  elements["ims-rerun-confirm"].emit("change");
  elements["ims-plan-source"].value = supplementalSourceId;
  elements["ims-plan-source"].emit("change");
  assert.equal(elements["ims-rerun-confirm"].checked, false);
  assert.equal(elements["ims-create-rerun"].disabled, true);
  elements["ims-plan-source"].value = planSourceId;
  elements["ims-plan-source"].emit("change");
  await elements["ims-rerun-compare"].emit("click");
  elements["ims-rerun-confirm"].checked = true;
  elements["ims-rerun-confirm"].emit("change");
  supplementalChoice.checked = false;
  supplementalChoice.emit("change");
  assert.equal(elements["ims-rerun-confirm"].checked, false);
  await elements["ims-rerun-compare"].emit("click");
  assert.match(elements["ims-rerun-source-diff"].textContent, /Startfas begränsad till G0/);
  assert.equal(elements["ims-rerun-phase"].children.some(option => option.value === "g1"), false);
  supplementalChoice.checked = true;
  supplementalChoice.emit("change");
  await elements["ims-rerun-compare"].emit("click");
  elements["ims-rerun-confirm"].checked = true;
  elements["ims-rerun-confirm"].emit("change");
  elements["ims-target-repository"].value = "99999999-9999-4999-8999-999999999999";
  elements["ims-target-repository"].emit("input");
  assert.equal(elements["ims-rerun-confirm"].checked, false);
  elements["ims-target-repository"].value = repo;
  elements["ims-target-repository"].emit("input");
  await elements["ims-rerun-compare"].emit("click");
  elements["ims-rerun-phase"].value = "g1";
  elements["ims-rerun-phase"].emit("change");
  elements["ims-rerun-expected"].value = "Keep the approved model unchanged.";
  elements["ims-rerun-expected"].emit("input");
  elements["ims-rerun-current"].value = "Readback matches the approved model.";
  elements["ims-rerun-current"].emit("input");
  elements["ims-rerun-confirm"].checked = true;
  elements["ims-rerun-confirm"].emit("change");
  assert.equal(elements["ims-create-rerun"].disabled, false);
  assert.equal(elements["ims-create-rerun"].disabled, false);
  await elements["ims-create-rerun"].emit("click");
  assert.ok(calls.some(call => call.url === `/v1/projects/${projectId}/ims/runs` && call.options.method === "POST"),
    `${elements["ims-rerun-status"].textContent} ${elements["ims-workflow-status"].textContent}`);
  assert.ok(rerunRecord, JSON.stringify(calls.map(call => [call.url, call.options.method])));
  assert.equal(rerunRecord.forkedFromRunId, sourceRunId);
  assert.equal(rerunRecord.phase, "g1");
  assert.equal(elements["ims-rerun-status"].textContent, "");
  assert.ok(calls.every(call => !call.url.includes("/modelm8/") && !call.url.includes("/chat")));
});

test("IMS workspace imports a plan and starts G0 without opening a chat", async () => {
  const projectId = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
  const sourceText = "# Filled IMS plan\nOrganization: Example\n";
  const sourceBytes = new TextEncoder().encode(sourceText);
  const sourceHash = createHash("sha256").update(sourceBytes).digest("hex");
  const calls = [];
  let runRecord = null;
  let sourceId = null;
  const fetch = async (url, options = {}) => {
    calls.push({url, options});
    if (url === "/v1/project-pages?limit=10") {
      return jsonResponse({
        projects: [{ version: 1, id: projectId, definition: { name: "IMS-plan", description: "" } }],
        nextCursor: null,
      });
    }
    if (url.startsWith(`/v1/projects/${projectId}/ims/runs?`)) {
      const runs = runRecord ? [{
        id: runRecord.id, projectId, revision: runRecord.revision, createdAtMs: runRecord.createdAtMs,
        planSourceId: runRecord.plan.sourceId, sourceCount: runRecord.sourceBaseline.length,
        baselineSha256: runRecord.baselineSha256, targetRepositoryId: runRecord.targetRepositoryId,
        phase: runRecord.phase, status: runRecord.status,
      }] : [];
      return jsonResponse({ runs, nextCursor: null });
    }
    if (url === `/v1/projects/${projectId}/sources?limit=100`) {
      return jsonResponse({ sources: sourceId ? [sourceId] : [], next_cursor: null });
    }
    if (url.startsWith(`/v1/projects/${projectId}/sources/`) && options.method === "PUT") {
      sourceId = url.split("/").at(-1);
      assert.equal(new TextDecoder().decode(options.body), sourceText);
      return jsonResponse({ version: 1, project_id: projectId, source_id: sourceId, sha256: sourceHash, text: sourceText });
    }
    if (sourceId && url === `/v1/projects/${projectId}/sources/${sourceId}`) {
      return jsonResponse({ version: 1, project_id: projectId, source_id: sourceId, sha256: sourceHash, text: sourceText });
    }
    if (url === `/v1/projects/${projectId}/ims/runs` && options.method === "POST") {
      const payload = JSON.parse(options.body);
      assert.deepEqual(payload, {
        runId: payload.runId, planSourceId: sourceId, sourceIds: [], targetRepositoryId: null,
      });
      runRecord = {
        version: 1, revision: 1, id: payload.runId, projectId, createdAtMs: 1,
        plan: { sourceId, sha256: sourceHash }, sourceBaseline: [], baselineSha256: "c".repeat(64),
        targetRepositoryId: null, phase: "g0", status: "in_progress", gateEvidence: [],
        decisions: [], generatedModels: [],
      };
      return jsonResponse(runRecord);
    }
    if (runRecord && url === `/v1/projects/${projectId}/ims/runs/${runRecord.id}`) {
      return jsonResponse(runRecord);
    }
    throw new Error(`unexpected request: ${url}`);
  };
  const { elements } = setup(fetch);
  elements.repository.value = "";
  await elements["load-ims-projects"].emit("click");
  await elements["ims-project-list"].children[0].children[2].emit("click");
  elements["ims-source-file"].files = [{
    name: "filled-plan.md", size: sourceBytes.length, arrayBuffer: async () => sourceBytes.buffer,
  }];
  await elements["ims-source-file"].emit("change");
  await elements["ims-import-source"].emit("click");
  assert.match(elements["ims-source-status"].textContent, /filled-plan\.md importerad/);
  elements["ims-plan-source"].value = sourceId;
  await elements["ims-create-run"].emit("click");
  assert.equal(runRecord.phase, "g0");
  assert.equal(elements["ims-g0-stage"].hidden, false);
  assert.match(elements["ims-workflow-status"].textContent, /G0 pågår/);
  assert.ok(calls.every(call => !call.url.includes("/session/") && !call.url.includes("/chat")));
});

test("IMS source import resumes an uncertain write with the same ID and bytes", async () => {
  const projectId = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
  const sourceText = "# Plan\nOrganization: Example\n";
  const sourceBytes = new TextEncoder().encode(sourceText);
  const sourceHash = createHash("sha256").update(sourceBytes).digest("hex");
  const writes = [];
  let sourceId = null;
  const { elements } = setup(async (url, options = {}) => {
    if (url === "/v1/project-pages?limit=10") {
      return jsonResponse({
        projects: [{ version: 1, id: projectId, definition: { name: "IMS-plan", description: "" } }],
        nextCursor: null,
      });
    }
    if (url.startsWith(`/v1/projects/${projectId}/ims/runs?`)) {
      return jsonResponse({ runs: [], nextCursor: null });
    }
    if (url === `/v1/projects/${projectId}/sources?limit=100`) {
      return jsonResponse({ sources: sourceId ? [sourceId] : [], next_cursor: null });
    }
    if (url.startsWith(`/v1/projects/${projectId}/sources/`) && options.method === "PUT") {
      sourceId = url.split("/").at(-1);
      writes.push({ id: sourceId, bytes: new Uint8Array(options.body) });
      if (writes.length === 1) throw new Error("connection lost after dispatch");
      return jsonResponse({
        version: 1, project_id: projectId, source_id: sourceId, sha256: sourceHash, text: sourceText,
      });
    }
    throw new Error(`unexpected request: ${url}`);
  });
  elements.repository.value = "";
  await elements["load-ims-projects"].emit("click");
  await elements["ims-project-list"].children[0].children[2].emit("click");
  elements["ims-source-file"].files = [{
    name: "plan.md", size: sourceBytes.length, arrayBuffer: async () => sourceBytes.buffer,
  }];
  await elements["ims-source-file"].emit("change");
  await elements["ims-import-source"].emit("click");
  assert.match(elements["ims-source-status"].textContent, /utfall är okänt/);
  await elements["ims-import-source"].emit("click");
  assert.equal(writes.length, 2);
  assert.equal(writes[1].id, writes[0].id);
  assert.deepEqual(writes[1].bytes, writes[0].bytes);
  assert.equal(elements["ims-source-choices"].children.length, 1);
  assert.match(elements["ims-source-status"].textContent, /plan\.md importerad/);
});

test("IMS workspace rejects an unfilled plan before creating a run", async () => {
  const projectId = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
  const sourceId = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
  const sourceText = "# Plan {{ORG_NAME}}\n";
  const sourceBytes = new TextEncoder().encode(sourceText);
  const sourceHash = createHash("sha256").update(sourceBytes).digest("hex");
  const calls = [];
  const { elements } = setup(async (url, options = {}) => {
    calls.push({url, options});
    if (url === "/v1/project-pages?limit=10") {
      return jsonResponse({
        projects: [{ version: 1, id: projectId, definition: { name: "IMS-plan", description: "" } }],
        nextCursor: null,
      });
    }
    if (url.startsWith(`/v1/projects/${projectId}/ims/runs?`)) {
      return jsonResponse({ runs: [], nextCursor: null });
    }
    if (url === `/v1/projects/${projectId}/sources?limit=100`) {
      return jsonResponse({ sources: [sourceId], next_cursor: null });
    }
    if (url === `/v1/projects/${projectId}/sources/${sourceId}`) {
      return jsonResponse({ version: 1, project_id: projectId, source_id: sourceId, sha256: sourceHash, text: sourceText });
    }
    throw new Error(`unexpected request: ${url}`);
  });
  elements.repository.value = "";
  await elements["load-ims-projects"].emit("click");
  await elements["ims-project-list"].children[0].children[2].emit("click");
  elements["ims-plan-source"].value = sourceId;
  await elements["ims-create-run"].emit("click");
  assert.match(elements["ims-workflow-status"].textContent, /mallplatshållare/);
  assert.equal(calls.some(call => call.url === `/v1/projects/${projectId}/ims/runs` && call.options.method === "POST"), false);
});

test("G0-G3 evidence persists, rejection resumes correction, and approval unlocks expansion", async () => {
  const projectId = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
  const planSourceId = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
  const runId = "cccccccc-cccc-cccc-cccc-cccccccccccc";
  const artifactRevisions = new Map();
  const calls = [];
  let runRecord = {
    version: 1, revision: 1, id: runId, projectId, createdAtMs: 1,
    plan: { sourceId: planSourceId, sha256: "a".repeat(64) }, sourceBaseline: [],
    baselineSha256: "b".repeat(64), targetRepositoryId: null, phase: "g0", status: "in_progress",
    gateEvidence: [], decisions: [], generatedModels: [],
  };
  const fetch = async (url, options = {}) => {
    calls.push({url, options});
    if (url === "/v1/project-pages?limit=10") {
      return jsonResponse({
        projects: [{ version: 1, id: projectId, definition: { name: "IMS-plan", description: "" } }],
        nextCursor: null,
      });
    }
    if (url.startsWith(`/v1/projects/${projectId}/ims/runs?`)) {
      return jsonResponse({ runs: [{
        id: runId, projectId, revision: runRecord.revision, createdAtMs: 1, planSourceId,
        sourceCount: 0, baselineSha256: runRecord.baselineSha256, targetRepositoryId: null,
        phase: runRecord.phase, status: runRecord.status,
      }], nextCursor: null });
    }
    if (url === `/v1/projects/${projectId}/sources?limit=100`) {
      return jsonResponse({ sources: [planSourceId], next_cursor: null });
    }
    if (url === `/v1/projects/${projectId}/ims/runs/${runId}` && options.method !== "PATCH") {
      return jsonResponse(runRecord);
    }
    const artifactPath = `/v1/projects/${projectId}/artifacts/`;
    if (url.startsWith(artifactPath)) {
      const rest = url.slice(artifactPath.length);
      const [name, revisions, revision] = rest.split("/");
      if (options.method === "PUT") {
        const body = JSON.parse(options.body);
        const artifact = {
          version: 1, project_id: projectId, name, revision: randomUUID(), text: body.text,
        };
        artifactRevisions.set(`${name}:${artifact.revision}`, artifact);
        return jsonResponse(artifact);
      }
      if (revisions === "revisions") {
        const artifact = artifactRevisions.get(`${name}:${revision}`);
        return artifact ? jsonResponse(artifact) : { ...jsonResponse({}), ok: false, status: 404 };
      }
      const latest = [...artifactRevisions.values()].filter(item => item.name === name).at(-1);
      return latest ? jsonResponse(latest) : { ...jsonResponse({}), ok: false, status: 404 };
    }
    if (url === `/v1/projects/${projectId}/ims/runs/${runId}` && options.method === "PATCH") {
      const body = JSON.parse(options.body);
      assert.equal(body.expectedRevision, runRecord.revision);
      runRecord = {
        ...runRecord,
        revision: runRecord.revision + 1,
        phase: body.phase, status: body.status, targetRepositoryId: body.targetRepositoryId,
        gateEvidence: body.gateEvidence, decisions: body.decisions,
        g2Setup: body.g2Setup, pilotEvidence: body.pilotEvidence,
        generatedModels: body.generatedModels,
      };
      return jsonResponse(runRecord);
    }
    throw new Error(`unexpected request: ${url}`);
  };
  const { elements } = setup(fetch);
  elements.repository.value = "";
  await elements["load-ims-projects"].emit("click");
  await elements["ims-project-list"].children[0].children[2].emit("click");
  await new Promise(resolve => setImmediate(resolve));
  elements["ims-g0-parameters"].checked = true;
  elements["ims-g0-extract"].checked = true;
  elements["ims-g0-methodology"].checked = true;
  elements["ims-g0-repositories"].checked = true;
  elements["ims-g0-notes"].value = "Plan and source inventory reviewed.";
  await elements["ims-submit-g0"].emit("click");
  assert.equal(runRecord.phase, "g1");
  assert.equal(runRecord.gateEvidence[0].artifactName, "STATE.md");
  assert.equal(runRecord.decisions[0].outcome, "accepted");
  assert.equal(elements["ims-g1-stage"].hidden, false);
  assert.match(elements["ims-g1-design"].value, /## SOURCE-MAP\.md/);

  await elements["ims-save-g1"].emit("click");
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(runRecord.phase, "g1");
  assert.equal(runRecord.status, "waiting_for_user");
  assert.equal(runRecord.gateEvidence.some(item => item.artifactName === "G1-DESIGN.md"), true);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(elements["ims-approve-g1"].disabled, false);
  await elements["ims-approve-g1"].emit("click");
  assert.equal(runRecord.phase, "handoff");
  assert.equal(runRecord.decisions.at(-1).gate, "g1");
  assert.equal(runRecord.decisions.at(-1).actor, "business_specialist");
  assert.equal(runRecord.decisions.at(-1).outcome, "accepted");
  assert.equal(calls.some(call => call.url.includes("/chat")), false);

  const targetRepositoryId = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";
  elements["ims-g2-target-repository"].value = targetRepositoryId;
  elements["ims-g2-target-repository"].emit("input");
  elements["ims-g2-repository-confirmed"].checked = true;
  elements["ims-g2-repository-confirmed"].emit("change");
  elements["ims-g2-empty-confirmed"].checked = true;
  elements["ims-g2-empty-confirmed"].emit("change");
  elements["ims-g2-languages"].value = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
  elements["ims-g2-languages"].emit("input");
  elements["ims-g2-root-key"].value = "jaine-g2";
  elements["ims-g2-root-key"].emit("input");
  elements["ims-g2-root-value"].value = "https://example.test/docs/";
  elements["ims-g2-root-value"].emit("input");
  elements["ims-g2-root-key"].value = ".invalid";
  elements["ims-g2-root-key"].emit("input");
  assert.equal(elements["ims-start-g2"].disabled, true);
  elements["ims-g2-root-key"].value = "jaine-g2";
  elements["ims-g2-root-key"].emit("input");
  assert.equal(elements["ims-start-g2"].disabled, false);
  await elements["ims-start-g2"].emit("click");
  assert.equal(runRecord.phase, "g2");
  assert.equal(runRecord.targetRepositoryId, targetRepositoryId);
  assert.equal(elements["ims-g2-stage"].hidden, false);
  assert.equal(elements["ims-g2-active-controls"].hidden, false);

  await elements["ims-save-g2"].emit("click");
  assert.equal(runRecord.phase, "g2");
  assert.equal(runRecord.gateEvidence.some(item =>
    item.gate === "g2" && item.artifactName === "G2-REPOSITORY.json"), true);
  assert.equal(elements["ims-approve-g2"].disabled, true);

  elements["ims-g2-smoke-symbol"].value = "ffffffff-ffff-4fff-8fff-ffffffffffff";
  elements["ims-g2-smoke-symbol"].emit("input");
  elements["ims-g2-scope-locked"].checked = true;
  elements["ims-g2-scope-locked"].emit("change");
  elements["ims-g2-smoke-linked"].checked = true;
  elements["ims-g2-smoke-linked"].emit("change");
  elements["ims-g2-all-languages"].checked = true;
  elements["ims-g2-all-languages"].emit("change");
  elements["ims-g2-fixture-removed"].checked = true;
  elements["ims-g2-fixture-removed"].emit("change");
  assert.equal(elements["ims-approve-g2"].disabled, false);
  await elements["ims-approve-g2"].emit("click");
  assert.equal(runRecord.phase, "pilot");
  assert.equal(runRecord.decisions.at(-1).gate, "g2");
  assert.equal(runRecord.decisions.at(-1).actor, "consultant");
  assert.equal(runRecord.g2Setup.allLanguagesVerified, true);
  const g2Artifact = [...artifactRevisions.values()].find(item => item.name === "G2-REPOSITORY.json");
  assert.equal(JSON.parse(g2Artifact.text).setup.writeScopeRepositoryId, targetRepositoryId);
  assert.equal(elements["ims-pilot-stage"].hidden, false);
  const detailModelId = "11111111-1111-4111-8111-111111111111";
  elements["ims-pilot-area"].value = "Core operations";
  elements["ims-pilot-area"].emit("input");
  await elements["ims-save-pilot"].emit("click");
  assert.deepEqual(runRecord.pilotEvidence.detailModelIds, []);
  assert.equal(runRecord.status, "in_progress");
  elements["ims-pilot-details"].value = detailModelId;
  elements["ims-pilot-details"].emit("input");
  for (const id of [
    "ims-pilot-models-reviewed", "ims-pilot-findings-resolved",
    "ims-pilot-breakdowns-linked", "ims-pilot-translations",
    "ims-pilot-documents", "ims-pilot-handoffs",
  ]) {
    elements[id].checked = true;
    elements[id].emit("change");
  }
  assert.equal(elements["ims-submit-pilot"].disabled, false);
  await elements["ims-submit-pilot"].emit("click");
  assert.equal(runRecord.phase, "pilot");
  assert.equal(runRecord.status, "waiting_for_user");
  assert.equal(runRecord.gateEvidence.at(-1).gate, "g3");
  assert.equal(elements["ims-reject-pilot"].disabled, true);

  elements["ims-pilot-client-reviewed"].checked = true;
  elements["ims-pilot-client-reviewed"].emit("change");
  elements["ims-pilot-review-notes"].value = "Correct the support handoff.";
  elements["ims-pilot-review-notes"].emit("input");
  assert.equal(elements["ims-reject-pilot"].disabled, false);
  await elements["ims-reject-pilot"].emit("click");
  assert.equal(runRecord.phase, "pilot");
  assert.equal(runRecord.status, "needs_correction");
  assert.equal(runRecord.decisions.at(-1).outcome, "rejected");
  assert.equal(elements["ims-resume-pilot"].disabled, false);
  await elements["ims-resume-pilot"].emit("click");
  assert.equal(runRecord.status, "in_progress");

  elements["ims-pilot-review-notes"].value = "Support handoff corrected.";
  elements["ims-pilot-review-notes"].emit("input");
  elements["ims-pilot-source-fidelity"].checked = true;
  elements["ims-pilot-source-fidelity"].emit("change");
  await elements["ims-submit-pilot"].emit("click");
  assert.equal(runRecord.status, "waiting_for_user");
  assert.equal(elements["ims-approve-pilot"].disabled, false);
  await elements["ims-approve-pilot"].emit("click");
  assert.equal(runRecord.phase, "expansion");
  assert.equal(runRecord.status, "in_progress");
  assert.equal(runRecord.decisions.at(-1).gate, "g3");
  assert.equal(runRecord.decisions.at(-1).outcome, "accepted");
});

test("IMS later-stage prompts require the verified project-bound chat", async () => {
  const projectId = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
  const planSourceId = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
  const runId = "cccccccc-cccc-cccc-cccc-cccccccccccc";
  const targetRepositoryId = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";
  const sessionId = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
  const run = {
    version: 1, revision: 1, id: runId, projectId, createdAtMs: 1,
    plan: { sourceId: planSourceId, sha256: "a".repeat(64) }, sourceBaseline: [],
    baselineSha256: "b".repeat(64), targetRepositoryId, phase: "expansion", status: "in_progress",
    gateEvidence: [], decisions: [], generatedModels: [],
  };
  const fetch = async url => {
    if (url.startsWith("/v1/session/repository-history?")) {
      return jsonResponse({ sessionId, repositoryId: targetRepositoryId, turns: [] });
    }
    if (url.startsWith("/v1/session/model?")) {
      return jsonResponse({ sessionId, provider: "ollama", model: "test-model" });
    }
    if (url.startsWith("/v1/session/approval?")) return jsonResponse({ sessionId, active: false });
    if (url.startsWith("/v1/session/project?")) return jsonResponse({ sessionId, projectId });
    if (url === "/v1/project-pages?limit=10") {
      return jsonResponse({
        projects: [{ version: 1, id: projectId, definition: { name: "IMS test", description: "" } }],
        nextCursor: null,
      });
    }
    if (url === `/v1/projects/${projectId}/ims/runs?limit=100`) {
      return jsonResponse({ runs: [{
        id: runId, projectId, revision: 1, createdAtMs: 1, planSourceId,
        sourceCount: 0, baselineSha256: run.baselineSha256, targetRepositoryId,
        phase: run.phase, status: run.status,
      }], nextCursor: null });
    }
    if (url === `/v1/projects/${projectId}/sources?limit=100`) {
      return jsonResponse({ sources: [planSourceId], next_cursor: null });
    }
    if (url === `/v1/projects/${projectId}/ims/runs/${runId}`) return jsonResponse(run);
    throw new Error(`unexpected request: ${url}`);
  };
  const fragment = "#" + encodeURIComponent(JSON.stringify({
    token: "secret", sessionId, repositoryId: targetRepositoryId, provider: "ollama",
  }));
  const { elements } = setup(fetch, fragment);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(elements["ims-expansion-prompt"].disabled, true);

  await elements["load-projects"].emit("click");
  await elements["load-ims-projects"].emit("click");
  await elements["ims-project-list"].children[0].children[2].emit("click");
  await new Promise(resolve => setImmediate(resolve));
  elements["ims-expansion-area-name"].value = "Support";
  elements["ims-expansion-area-name"].emit("input");
  assert.equal(elements["ims-expansion-prompt"].disabled, false);
  await elements["ims-expansion-prompt"].emit("click");
  assert.match(elements.message.value, /Continue IMS expansion for area "Support"/);
  assert.match(elements.message.value, /review_process_model/);
  assert.match(elements.message.value, /Do not mark an area complete unless all four results were observed/);
  assert.match(elements["ims-expansion-status"].textContent, /skicka manuellt/);
});

test("missing capability and invalid names never send a project", async () => {
  const calls = [];
  const { elements } = setup(async url => {
    calls.push(url);
    return jsonResponse({ version: 1, projectCreation: { idempotencyKey: false } });
  });
  for (const name of [" ", "å".repeat(129), "\ud800"]) {
    elements["project-name"].value = name;
    await elements["create-project"].emit("click");
    assert.match(elements["creation-status"].textContent, /Projektnamnet/);
  }
  assert.deepEqual(calls, []);
  elements["project-name"].value = "test";
  await elements["create-project"].emit("click");
  assert.deepEqual(calls, ["/v1/capabilities"]);
  assert.match(elements["creation-status"].textContent, /inget projekt skickades/i);
});

test("uncertain project outcomes retry only with the same key and payload", async () => {
  const posts = [];
  let preflights = 0;
  const { elements } = setup(async (url, options) => {
    if (url === "/v1/capabilities") {
      preflights++;
      if (preflights === 2) throw new Error("secret");
      return jsonResponse({ version: 1, projectCreation: { idempotencyKey: true } });
    }
    posts.push(options);
    if (posts.length === 1) throw new Error("lost");
    return { ...jsonResponse({ version: 1, id: "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa",
      definition: { name: "test", description: "" } }), status: 201 };
  });
  elements["project-name"].value = "test";
  await elements["create-project"].emit("click");
  assert.match(elements["creation-status"].textContent, /okänt/);
  await elements["create-project"].emit("click");
  assert.equal(posts.length, 1);
  assert.match(elements["creation-status"].textContent, /okänt/);
  await elements["create-project"].emit("click");
  assert.equal(posts.length, 2);
  assert.equal(posts[0].headers["Idempotency-Key"], posts[1].headers["Idempotency-Key"]);
  assert.equal(posts[0].body, posts[1].body);
  assert.match(elements["creation-status"].textContent, /skapat/);
});

test("stale preflight cannot send with a new token or repository", async () => {
  let resolve;
  const calls = [];
  const { elements } = setup((url, options) => {
    calls.push({ url, options });
    return new Promise(r => { resolve = r; });
  });
  elements["project-name"].value = "test";
  const wait = elements["create-project"].emit("click");
  elements.token.value = "new-secret";
  elements.token.emit("input");
  resolve(jsonResponse({ version: 1, projectCreation: { idempotencyKey: true } }));
  await wait;
  assert.equal(calls.length, 1);
  assert.equal(calls[0].options.signal.aborted, true);
  assert.equal(elements["creation-status"].textContent, "");
});

test("late project success is hidden after context changes and retried with the same key", async () => {
  let resolve;
  const calls = [];
  let posts = 0;
  const { elements } = setup(async (url, options) => {
    calls.push({ url, options });
    if (url === "/v1/capabilities") return jsonResponse({ version: 1, projectCreation: { idempotencyKey: true } });
    posts++;
    if (posts > 1) return {
      ...jsonResponse({ version: 1, id: "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa",
        definition: { name: "old", description: "" } }), status: 201,
    };
    return new Promise(r => { resolve = r; });
  });
  elements["project-name"].value = "old";
  const wait = elements["create-project"].emit("click");
  while (!resolve) await Promise.resolve();
  elements.repository.value = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
  elements.repository.emit("input");
  resolve({ ...jsonResponse({ version: 1, id: "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa",
    definition: { name: "old", description: "" } }), status: 201 });
  await wait;
  assert.match(elements["creation-status"].textContent, /okänt/);
  assert.doesNotMatch(elements["creation-status"].textContent, /old/);
  await elements["create-project"].emit("click");
  assert.equal(posts, 2);
  assert.match(elements["creation-status"].textContent, /skapat/);
  assert.equal(elements["ims-project-list"].children.length, 1);
  assert.equal(calls[1].options.headers["Idempotency-Key"], calls[3].options.headers["Idempotency-Key"]);
});

test("invalid success or error after an uncertain attempt cannot discard its key", async () => {
  let posts = 0;
  const keys = [];
  const { elements } = setup(async (url, options) => {
    if (url === "/v1/capabilities") return jsonResponse({ version: 1, projectCreation: { idempotencyKey: true } });
    keys.push(options.headers["Idempotency-Key"]);
    posts++;
    if (posts === 1) return { ...jsonResponse({ version: 1, id: "bad" }), status: 201 };
    return { ok: false, status: 409 };
  });
  elements["project-name"].value = "test";
  await elements["create-project"].emit("click");
  await elements["create-project"].emit("click");
  assert.equal(keys[0], keys[1]);
  assert.match(elements["creation-status"].textContent, /tidigare utfall.*okänt/);
  assert.equal(elements["abandon-project"].disabled, false);
});

test("a project creation can be resumed with its same key after a chat starts", async () => {
  const calls = [];
  const projectKeys = [];
  const { elements } = setup(async (url, options) => {
    calls.push(url);
    if (url === "/v1/capabilities") return jsonResponse({ version: 1, projectCreation: { idempotencyKey: true } });
    if (url === "/v1/projects") {
      projectKeys.push(options.headers["Idempotency-Key"]);
      throw new Error("lost");
    }
    const body = JSON.parse(options.body);
    return jsonResponse({ sessionId: body.sessionId, reply: "Svar", error: null });
  });
  elements["project-name"].value = "test";
  await elements["create-project"].emit("click");
  elements.message.value = "Hej";
  await elements["chat-form"].emit("submit");
  assert.equal(elements["create-project"].disabled, false);
  await elements["create-project"].emit("click");
  assert.deepEqual(projectKeys[0], projectKeys[1]);
  assert.deepEqual(calls, [
    "/v1/capabilities", "/v1/projects", "/v1/chat", "/v1/capabilities", "/v1/projects",
  ]);
});

test("chat sends only to the same-origin agent and renders untrusted text as text", async () => {
  let request;
  const { elements } = setup(async (url, options) => {
    request = { url, options, body: JSON.parse(options.body) };
    return jsonResponse({ sessionId: request.body.sessionId, reply: "<img src=x onerror=alert(1)>", error: null });
  });
  elements.message.value = "Hej";
  await elements["chat-form"].emit("submit");
  assert.equal(request.url, "/v1/chat");
  assert.equal(request.options.mode, "same-origin");
  assert.equal(request.options.redirect, "error");
  assert.equal(request.options.credentials, "omit");
  assert.equal(request.options.headers.Authorization, "Bearer secret");
  assert.equal(request.body.context.repositoryId, repo);
  assert.equal(elements.conversation.children[1].textContent, "JAIne: <img src=x onerror=alert(1)>");
  assert.equal(elements.status.textContent, "");
});

test("successful chat displays the agent's tool names in order without another request", async () => {
  let calls = 0;
  const { elements } = setup(async (url, options) => {
    calls++;
    const body = JSON.parse(options.body);
    return jsonResponse({ sessionId: body.sessionId, reply: "Svar", error: null,
      toolsUsed: ["find_models", "describe_process", "find_models"] });
  });
  elements.message.value = "Hej";
  await elements["chat-form"].emit("submit");
  assert.equal(calls, 1);
  assert.deepEqual(elements.conversation.children.map(e => e.textContent),
    ["Du: Hej", "JAIne: Svar", "Agenten rapporterar verktyg: find_models, describe_process, find_models"]);
  elements["new-session"].emit("click");
  assert.equal(elements.conversation.children.length, 0);
});

test("empty, absent, malformed or sensitive tool metadata never becomes a misleading list", async () => {
  for (const [toolsUsed, expected] of [
    [undefined, null], [[], null], [null, "Verktygsinformationen kunde inte visas."],
    [["<img src=x>"], "Verktygsinformationen kunde inte visas."],
    [["find_models", 7], "Verktygsinformationen kunde inte visas."],
    [[`prefix_secret_suffix`], "Verktygsinformationen kunde inte visas."],
    [Array(101).fill("find_models"), "Verktygsinformationen kunde inte visas."],
    [["x".repeat(129)], "Verktygsinformationen kunde inte visas."],
  ]) {
    const { elements } = setup(async (url, options) => {
      const body = JSON.parse(options.body);
      return jsonResponse({ sessionId: body.sessionId, reply: "Svar", error: null, toolsUsed });
    });
    elements.message.value = "Hej";
    await elements["chat-form"].emit("submit");
    const turns = elements.conversation.children.map(e => e.textContent);
    assert.equal(turns[1], "JAIne: Svar");
    assert.equal(turns.length, expected ? 3 : 2);
    if (expected) assert.equal(turns[2], `Agenten: ${expected}`);
    assert.equal(elements.status.textContent, "");
  }
});

test("chat hides PAT-bearing tool metadata and never displays tool names from failed responses", async () => {
  const id = randomUUID();
  let failed = false;
  const { elements } = setup(async (url, options) => {
    if (url === "/v1/sessions") {
      return jsonResponse({ sessionId: id, provider: "copilot-chat-only", model: "synthetic" });
    }
    if (failed) return { ...jsonResponse({ toolsUsed: ["failed_tool"] }), ok: false, status: 503 };
    return jsonResponse({ sessionId: id, reply: "Svar", error: null, toolsUsed: ["fixture-pat-a"] });
  });
  elements["copilot-auth"].value = "pat";
  elements["copilot-pat"].value = "fixture-pat-a";
  await elements["new-copilot"].emit("click");
  elements.message.value = "Hej";
  await elements["chat-form"].emit("submit");
  assert.equal(elements.conversation.children[2].textContent, "Agenten: Verktygsinformationen kunde inte visas.");
  failed = true;
  elements.message.value = "Igen";
  await elements["chat-form"].emit("submit");
  assert.equal(elements.conversation.children.some(e => e.textContent.includes("failed_tool")), false);
  assert.equal(elements.conversation.children.some(e => e.textContent.includes("fixture-pat-a")), false);
});

test("context changes discard pending responses and start a different session", async () => {
  const requests = [];
  const stopped = [];
  let resolveFirst;
  const { elements } = setup((url, options) => {
    const body = JSON.parse(options.body);
    if (url === "/v1/chat/stop") {
      stopped.push(body);
      return Promise.resolve({ ok: true, status: 202 });
    }
    requests.push({ body, signal: options.signal });
    if (requests.length === 1) return new Promise(resolve => { resolveFirst = resolve; });
    return Promise.resolve(jsonResponse({ sessionId: body.sessionId, reply: "new", error: null }));
  });
  elements.message.value = "old";
  const first = elements["chat-form"].emit("submit");
  elements.repository.value = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
  elements.repository.emit("input");
  assert.equal(requests[0].signal.aborted, true);
  assert.deepEqual(stopped, [{ sessionId: requests[0].body.sessionId }]);
  elements.message.value = "new";
  await elements["chat-form"].emit("submit");
  resolveFirst(jsonResponse({ sessionId: requests[0].body.sessionId, reply: "old response", error: null,
    toolsUsed: ["old_tool"] }));
  await first;
  assert.notEqual(requests[0].body.sessionId, requests[1].body.sessionId);
  assert.deepEqual(elements.conversation.children.map(e => e.textContent), ["Du: new", "JAIne: new"]);
});

test("invalid context and failed responses never expose raw errors", async () => {
  let calls = 0;
  const { elements, context } = setup(async () => { calls++; throw new Error("secret transport detail"); });
  elements.message.value = "Hej";
  context.location.hostname = "attacker.example";
  await elements["chat-form"].emit("submit");
  assert.equal(calls, 0);
  context.location.hostname = "127.0.0.1";
  elements.repository.value = "invalid";
  await elements["chat-form"].emit("submit");
  assert.equal(calls, 0);
  elements.repository.value = repo;
  await elements["chat-form"].emit("submit");
  assert.equal(calls, 1);
  assert.match(elements.status.textContent, /utfallet kan vara okänt/i);
  assert.doesNotMatch(elements.status.textContent, /secret/);
});

test("rejected authentication and oversized responses fail explicitly", async () => {
  let response = { ok: false, status: 401 };
  const { elements } = setup(async () => response);
  elements.message.value = "Hej";
  await elements["chat-form"].emit("submit");
  assert.equal(elements.status.textContent, "Agenten avvisade token.");
  response = {
    ok: true,
    body: {
      getReader: () => ({
        async read() { return { done: false, value: new Uint8Array(1024 * 1024 + 1) }; },
        releaseLock() {},
      }),
    },
  };
  elements.message.value = "Hej igen";
  await elements["chat-form"].emit("submit");
  assert.match(elements.status.textContent, /utfallet kan vara okänt/i);
});

test("pagehide clears credentials and conversation", async () => {
  const { elements, context } = setup(async (url, options) => {
    const body = JSON.parse(options.body);
    return jsonResponse({ sessionId: body.sessionId, reply: "Svar", error: null });
  });
  elements.message.value = "Hej";
  await elements["chat-form"].emit("submit");
  context.window.emit("pagehide");
  assert.equal(elements.token.value, "");
  assert.equal(elements.repository.value, "");
  assert.equal(elements.conversation.children.length, 0);
});

test("an uncertain response keeps the session identity until explicitly reset", async () => {
  const sessions = [];
  const { elements } = setup(async (url, options) => {
    const body = JSON.parse(options.body);
    sessions.push(body.sessionId);
    if (sessions.length === 1) throw new Error("lost response");
    return jsonResponse({ sessionId: body.sessionId, reply: "Svar", error: null });
  });
  elements.message.value = "Första";
  await elements["chat-form"].emit("submit");
  elements.message.value = "Nästa";
  await elements["chat-form"].emit("submit");
  assert.equal(sessions[0], sessions[1]);
  elements["new-session"].emit("click");
  elements.message.value = "Ny";
  await elements["chat-form"].emit("submit");
  assert.notEqual(sessions[1], sessions[2]);
});

test("session model can be read independently when the provider list is unavailable", async () => {
  let session;
  const calls = [];
  const { elements } = setup(async (url, options) => {
    calls.push({url, options});
    if (url === "/v1/chat") {
      session = JSON.parse(options.body).sessionId;
      return jsonResponse({sessionId: session, reply: "Svar", error: null});
    }
    if (url === "/v1/providers/ollama/models") return {ok: false, status: 503};
    if (url.startsWith("/v1/session/model?")) {
      return jsonResponse({sessionId: session, provider: "ollama", model: "<synthetic>"});
    }
    throw new Error("unexpected request");
  });
  elements.message.value = "Hej";
  await elements["chat-form"].emit("submit");
  await elements["load-models"].emit("click");
  assert.equal(elements["current-model"].textContent, "Aktuell modell: okänd");
  assert.equal(elements["read-model"].disabled, false);
  await elements["read-model"].emit("click");
  assert.equal(elements["current-model"].textContent, "Aktuell modell: <synthetic>");
  assert.equal(elements["model-status"].textContent, "");
  assert.deepEqual(calls.map(call => call.url), [
    "/v1/chat", "/v1/providers/ollama/models", `/v1/session/model?sessionId=${session}`,
  ]);
  assert.equal(calls[2].options.headers.Authorization, "Bearer secret");
  assert.equal(calls[2].options.headers["X-JAIne-Copilot-PAT"], undefined);
  assert.equal(calls[2].options.method, undefined);
});

test("session model read handles no selection, invalid responses and timeouts", async () => {
  let session;
  let result = () => jsonResponse({sessionId: session, provider: null, model: null});
  const { elements, context } = setup(async (url, options) => {
    if (url === "/v1/chat") {
      session = JSON.parse(options.body).sessionId;
      return jsonResponse({sessionId: session, reply: "Svar", error: null});
    }
    return result();
  });
  elements.token.emit("input");
  assert.equal(elements["read-model"].disabled, true);
  elements.message.value = "Hej";
  await elements["chat-form"].emit("submit");
  await elements["read-model"].emit("click");
  assert.equal(elements["current-model"].textContent, "Aktuell modell: inget sessionsval");
  result = () => jsonResponse({sessionId: "wrong", provider: "ollama", model: "synthetic"});
  await elements["read-model"].emit("click");
  assert.equal(elements["current-model"].textContent, "Aktuell modell: okänd");
  assert.match(elements["model-status"].textContent, /kunde inte läsas/);
  result = () => ({ok: false, status: 401});
  await elements["read-model"].emit("click");
  assert.equal(elements["current-model"].textContent, "Aktuell modell: okänd");
  result = () => jsonResponse({sessionId: session, provider: "ollama", model: "late"});
  context.setTimeout = callback => { callback(); return 1; };
  context.clearTimeout = () => {};
  await elements["read-model"].emit("click");
  assert.equal(elements["current-model"].textContent, "Aktuell modell: okänd");
  assert.equal(elements["read-model"].disabled, false);
});

test("late session model reads cannot cross context changes or unblock newer work", async () => {
  for (const change of ["token", "repository", "new-session"]) {
    let resolveModel;
    let resolveChat;
    let signal;
    let chats = 0;
    const { elements } = setup((url, options) => {
      if (url === "/v1/chat") {
        const body = JSON.parse(options.body);
        if (++chats === 1) return Promise.resolve(jsonResponse({sessionId: body.sessionId, reply: "Svar"}));
        return new Promise(resolve => { resolveChat = () => resolve(jsonResponse({sessionId: body.sessionId, reply: "Nytt"})); });
      }
      signal = options.signal;
      return new Promise(resolve => { resolveModel = resolve; });
    });
    elements.message.value = "Hej";
    await elements["chat-form"].emit("submit");
    const read = elements["read-model"].emit("click");
    if (change === "new-session") elements["new-session"].emit("click");
    else {
      elements[change].value = change === "token" ? "other" : "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
      elements[change].emit("input");
    }
    assert.equal(signal.aborted, true);
    elements.message.value = "Nytt";
    const chat = elements["chat-form"].emit("submit");
    resolveModel(jsonResponse({sessionId: "old", provider: "ollama", model: "stale"}));
    await read;
    assert.equal(elements["current-model"].textContent, "Aktuell modell: okänd");
    assert.equal(elements.send.disabled, true);
    resolveChat();
    await chat;
    assert.equal(elements.send.disabled, false);
  }
});

test("Copilot sessions use the provider model APIs and retain PAT isolation", async () => {
  const id = randomUUID();
  const calls = [];
  const {elements} = setup(async (url, options) => {
    calls.push({url, options});
    if (url.endsWith("/models")) return jsonResponse({models: [{id: "other"}]});
    if (url === "/v1/session/model") return jsonResponse({ok: true});
    return jsonResponse({sessionId: id, provider: "copilot-chat-only", model: "synthetic"});
  });
  elements["copilot-auth"].value = "pat";
  elements["copilot-pat"].value = "synthetic-pat";
  await elements["new-copilot"].emit("click");
  assert.equal(elements["read-model"].disabled, false);
  await elements["read-model"].emit("click");
  assert.equal(elements["current-model"].textContent, "Aktuell modell: synthetic");
  await elements["load-models"].emit("click");
  assert.equal(calls[2].url, "/v1/providers/copilot-chat-only/models");
  assert.equal(calls[2].options.method, "POST");
  assert.equal(calls[2].options.headers["X-JAIne-Copilot-PAT"], "synthetic-pat");
  elements.models.value = "other";
  await elements["select-model"].emit("click");
  assert.equal(JSON.parse(calls[4].options.body).provider, "copilot-chat-only");
  assert.equal(calls[4].options.headers["X-JAIne-Copilot-PAT"], "synthetic-pat");
  assert.equal(calls[5].options.headers["X-JAIne-Copilot-PAT"], undefined);
});

test("model selection uses the agent and reads back after an uncertain outcome", async () => {
  let session;
  const requests = [];
  const { elements } = setup(async (url, options) => {
    requests.push({ url, options });
    if (url === "/v1/chat") {
      session = JSON.parse(options.body).sessionId;
      return jsonResponse({ sessionId: session, reply: "Svar", error: null });
    }
    if (url === "/v1/providers/ollama/models") {
      return jsonResponse({ models: [{id: "<script>bad</script>"}, {id: "test-model"}] });
    }
    if (url === "/v1/session/model") throw new Error("response lost");
    if (url.startsWith("/v1/session/model?")) {
      return jsonResponse({ sessionId: session, provider: "ollama", model: "test-model" });
    }
    throw new Error("unexpected request");
  });
  elements.message.value = "Hej";
  await elements["chat-form"].emit("submit");
  assert.equal(elements["load-models"].disabled, false);
  await elements["load-models"].emit("click");
  assert.equal(elements.models.children[0].textContent, "<script>bad</script>");
  elements.models.value = "test-model";
  await elements["select-model"].emit("click");
  assert.equal(elements["current-model"].textContent, "Aktuell modell: test-model");
  assert.match(elements["model-status"].textContent, /utfall var osäkert/i);
  const post = requests.find(request => request.url === "/v1/session/model");
  assert.equal(JSON.parse(post.options.body).provider, "ollama");
  assert.equal(requests.filter(request => request.url.startsWith("/v1/session/model?")).length, 2);
  elements.repository.emit("input");
  assert.equal(elements["load-models"].disabled, true);
  assert.equal(elements.models.children.length, 0);
});

test("model responses from an old repository cannot update the new context", async () => {
  let resolveProviders;
  let staleRequests = 0;
  const { elements } = setup((url, options) => {
    if (url === "/v1/chat") {
      const body = JSON.parse(options.body);
      return Promise.resolve(jsonResponse({ sessionId: body.sessionId, reply: "Svar", error: null }));
    }
    if (url === "/v1/providers/ollama/models") return new Promise(resolve => { resolveProviders = resolve; });
    staleRequests++;
    throw new Error("unexpected request");
  });
  elements.message.value = "Hej";
  await elements["chat-form"].emit("submit");
  const loading = elements["load-models"].emit("click");
  elements.repository.value = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
  elements.repository.emit("input");
  resolveProviders(jsonResponse({ models: [{id: "old-model"}] }));
  await loading;
  assert.equal(elements.models.children.length, 0);
  assert.equal(elements["current-model"].textContent, "Aktuell modell: okänd");
  assert.equal(staleRequests, 0);
});

test("session discovery and repository-verified history remain separate from chat", async () => {
  const id = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
  const { elements } = setup(async url => {
    if (url.startsWith("/v1/session/repository-sessions?")) {
      return jsonResponse({ repositoryId: repo, sessionIds: [id], nextCursor: null });
    }
    if (url.startsWith("/v1/session/repository-history-pages?")) {
      return jsonResponse({ repositoryId: repo, sessionId: id, turns: [{ role: "assistant", content: "<img onerror=alert(1)>" }], nextCursor: null });
    }
    throw new Error("unexpected request");
  });
  elements.repository.emit("input");
  await elements["load-sessions"].emit("click");
  elements.sessions.value = id;
  await elements["view-history"].emit("click");
  assert.equal(elements.history.children[0].textContent, "JAIne: <img onerror=alert(1)>");
  assert.equal(elements.conversation.children.length, 0);
  elements.token.emit("input");
  assert.equal(elements.history.children.length, 0);
  assert.equal(elements.sessions.children.length, 0);
});

test("session discovery rejects responses from another repository", async () => {
  const { elements } = setup(async () => jsonResponse({
    repositoryId: "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb",
    sessionIds: ["aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa"],
    nextCursor: null,
  }));
  elements.repository.emit("input");
  await elements["load-sessions"].emit("click");
  assert.equal(elements.sessions.children.length, 0);
  assert.match(elements["history-status"].textContent, /kunde inte hämtas/i);
});

test("session discovery advances only validated cursors", async () => {
  const ids = Array.from({ length: 101 }, (_, index) =>
    `00000000-0000-0000-0000-${(index + 1).toString(16).padStart(12, "0")}`);
  const paths = [];
  const { elements } = setup(async url => {
    paths.push(url);
    if (paths.length === 1) return jsonResponse({ repositoryId: repo, sessionIds: ids.slice(0, 100), nextCursor: ids[99] });
    return jsonResponse({ repositoryId: repo, sessionIds: [ids[100]], nextCursor: null });
  });
  elements.repository.emit("input");
  await elements["load-sessions"].emit("click");
  const firstQuery = new URLSearchParams(paths[0].split("?")[1]);
  assert.deepEqual([...firstQuery.keys()], ["repositoryId"]);
  assert.equal(firstQuery.get("repositoryId"), repo);
  assert.equal(elements["more-sessions"].disabled, false);
  await elements["more-sessions"].emit("click");
  assert.match(paths[1], new RegExp(`after=${ids[99]}`));
  assert.equal(elements.sessions.children.length, 101);
  assert.equal(elements["more-sessions"].disabled, true);
});

test("manual history lookup verifies the repository without opening a session", async () => {
  const paths = [];
  const id = "legacy/session";
  const { elements } = setup(async url => {
    paths.push(url);
    return jsonResponse({ repositoryId: repo, sessionId: id, turns: [{ role: "user", content: "tidigare" }], nextCursor: null });
  });
  elements.repository.emit("input");
  elements["history-id"].value = id;
  elements["history-id"].emit("input");
  assert.equal(elements["view-history"].disabled, false);
  await elements["view-history"].emit("click");
  const query = new URLSearchParams(paths[0].split("?")[1]);
  assert.equal(query.get("sessionId"), id);
  assert.equal(query.get("repositoryId"), repo);
  assert.equal(elements.history.children[0].textContent, "Du: tidigare");
  assert.equal(elements.conversation.children.length, 0);
  elements.token.emit("input");
  assert.equal(elements["history-id"].value, "");
});

test("invalid cursors and late history responses are rejected", async () => {
  let resolveHistory;
  let requests = 0;
  const { elements } = setup(url => {
    requests++;
    if (url.startsWith("/v1/session/repository-sessions?")) {
      return Promise.resolve(jsonResponse({ repositoryId: repo, sessionIds: [], nextCursor: "invalid" }));
    }
    return new Promise(resolve => { resolveHistory = resolve; });
  });
  elements.repository.emit("input");
  await elements["load-sessions"].emit("click");
  assert.match(elements["history-status"].textContent, /kunde inte hämtas/i);
  assert.equal(elements["more-sessions"].disabled, true);
  elements["history-id"].value = "session";
  const loading = elements["view-history"].emit("click");
  assert.equal(elements["history-id"].disabled, true);
  elements.repository.value = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
  elements.repository.emit("input");
  resolveHistory(jsonResponse({ repositoryId: repo, sessionId: "session", turns: [{ role: "user", content: "old" }], nextCursor: null }));
  await loading;
  assert.equal(requests, 2);
  assert.equal(elements.history.children.length, 0);
  assert.equal(elements["history-id"].disabled, false);
});

test("history rejects mismatched identity and oversized turns", async () => {
  let response = { repositoryId: "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb", sessionId: "session", turns: [], nextCursor: null };
  const { elements } = setup(async () => jsonResponse(response));
  elements.repository.emit("input");
  elements["history-id"].value = "session";
  await elements["view-history"].emit("click");
  assert.match(elements["history-status"].textContent, /kunde inte hämtas/i);
  response = { repositoryId: repo, sessionId: "session", turns: [{ role: "user", content: "x".repeat(6001) }], nextCursor: null };
  await elements["view-history"].emit("click");
  assert.match(elements["history-status"].textContent, /kunde inte hämtas/i);
  assert.equal(elements.history.children.length, 0);
});

const historyGeneration = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
function historyPage(id, start, count, nextCursor, overrides = {}) {
  return {
    sessionId: id, repositoryId: repo,
    turns: Array.from({ length: count }, (_, i) => ({ role: i % 2 ? "assistant" : "user", content: `turn ${start + i}` })),
    nextCursor, ...overrides,
  };
}

test("paged history is explicit, repository-verified, bounded and separate from chat", async () => {
  const calls = [];
  const id = "synthetic/session";
  const cursor = `${historyGeneration}:16`;
  const { elements } = setup(async (url, options) => {
    calls.push({ url, options });
    const query = new URLSearchParams(url.split("?")[1]);
    assert.equal(query.get("sessionId"), id);
    assert.equal(query.get("repositoryId"), repo);
    if (!query.has("after")) return jsonResponse(historyPage(id, 0, 16, cursor));
    assert.equal(query.get("after"), cursor);
    return jsonResponse(historyPage(id, 16, 2, null));
  });
  elements.repository.emit("input");
  elements["history-id"].value = id;
  elements["history-id"].emit("input");
  assert.equal(calls.length, 0);
  await elements["view-history"].emit("click");
  assert.equal(elements.history.children.length, 16);
  assert.equal(elements["more-history"].disabled, false);
  assert.equal(calls.length, 1);
  assert.match(elements["history-status"].textContent, /inte en gemensam ögonblicksbild/i);
  await elements["more-history"].emit("click");
  assert.equal(elements.history.children.length, 18);
  assert.equal(elements.history.children[16].textContent, "Du: turn 16");
  assert.equal(elements["more-history"].disabled, true);
  assert.equal(elements.conversation.children.length, 0);
  assert.equal(calls.length, 2);
  assert.ok(calls.every(call => call.url.startsWith("/v1/session/repository-history-pages?") &&
    !call.options.method && !call.options.body && call.options.cache === "no-store"));
});

test("legacy fallback is limited to the first 404 and stays repository verified", async () => {
  for (const status of [404, 401, 500]) {
    const calls = [];
    const { elements } = setup(async url => {
      calls.push(url);
      if (url.startsWith("/v1/session/repository-history-pages?")) return { ok: false, status };
      return jsonResponse({ sessionId: "session", repositoryId: repo, turns: [{ role: "user", content: "old" }] });
    });
    elements.repository.emit("input");
    elements["history-id"].value = "session";
    await elements["view-history"].emit("click");
    if (status === 404) {
      assert.equal(calls.length, 2);
      assert.ok(calls[1].startsWith("/v1/session/repository-history?"));
      assert.equal(new URLSearchParams(calls[1].split("?")[1]).get("repositoryId"), repo);
      assert.equal(elements.history.children[0].textContent, "Du: old");
      assert.match(elements["history-status"].textContent, /äldre historik-api/i);
    } else {
      assert.equal(calls.length, 1);
      assert.match(elements["history-status"].textContent, /kunde inte hämtas/i);
    }
    assert.equal(elements["more-history"].disabled, true);
  }
  const { elements } = setup(async () => ({ ok: false, status: 404 }));
  elements.repository.emit("input");
  elements["history-id"].value = "missing";
  await elements["view-history"].emit("click");
  assert.match(elements["history-status"].textContent, /saknas.*förfallit.*repo/i);
});

test("invalid cursors and identity fail closed without appending or fallback", async () => {
  const id = "session";
  const cursor = `${historyGeneration}:16`;
  for (const next of ["bad", `${historyGeneration}:016`, `${historyGeneration}:17`,
    `${historyGeneration.toUpperCase()}:16`, 16]) {
    const { elements } = setup(async () => jsonResponse(historyPage(id, 0, 16, next)));
    elements.repository.emit("input");
    elements["history-id"].value = id;
    await elements["view-history"].emit("click");
    assert.equal(elements.history.children.length, 0);
    assert.equal(elements["more-history"].disabled, true);
    assert.match(elements["history-status"].textContent, /kunde inte hämtas/i);
  }
  for (const wrong of [
    { nextCursor: `${historyGeneration}:16` },
    { nextCursor: `bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb:32` },
    { sessionId: "other", nextCursor: null },
    { repositoryId: "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb", nextCursor: null },
    { turns: [], nextCursor: null },
  ]) {
    let calls = 0;
    const { elements } = setup(async () => {
      calls++;
      return jsonResponse(calls === 1 ? historyPage(id, 0, 16, cursor)
        : historyPage(id, 16, 16, null, wrong));
    });
    elements.repository.emit("input");
    elements["history-id"].value = id;
    await elements["view-history"].emit("click");
    await elements["more-history"].emit("click");
    assert.equal(calls, 2);
    assert.equal(elements.history.children.length, 0);
    assert.equal(elements["more-history"].disabled, true);
    assert.match(elements["history-status"].textContent, /kunde inte hämtas/i);
  }
});

test("expired page cursors and missing sessions stop without legacy fallback", async () => {
  for (const status of [400, 404]) {
    const calls = [];
    const { elements } = setup(async url => {
      calls.push(url);
      return calls.length === 1 ? jsonResponse(historyPage("session", 0, 16, `${historyGeneration}:16`))
        : { ok: false, status };
    });
    elements.repository.emit("input");
    elements["history-id"].value = "session";
    await elements["view-history"].emit("click");
    await elements["more-history"].emit("click");
    assert.equal(calls.length, 2);
    assert.equal(elements.history.children.length, 0);
    assert.equal(elements["more-history"].disabled, true);
    assert.match(elements["history-status"].textContent, /förfallit.*börja om/i);
  }
});

test("history pagination rejects late pages after context or selection changes", async () => {
  for (const change of ["repo", "token", "new-session", "history-id", "selected-session", "pagehide"]) {
    let resolvePage;
    let calls = 0;
    const { elements, context } = setup(url => {
      calls++;
      if (calls === 1) return Promise.resolve(jsonResponse(historyPage("session", 0, 16, `${historyGeneration}:16`)));
      return new Promise(resolve => { resolvePage = resolve; });
    });
    elements.repository.emit("input");
    elements["history-id"].value = "session";
    await elements["view-history"].emit("click");
    const loading = elements["more-history"].emit("click");
    if (change === "repo") { elements.repository.value = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb"; elements.repository.emit("input"); }
    if (change === "token") { elements.token.value = "other-token"; elements.token.emit("input"); }
    if (change === "new-session") elements["new-session"].emit("click");
    if (change === "history-id") { elements["history-id"].value = "other"; elements["history-id"].emit("input"); }
    if (change === "selected-session") { elements.sessions.value = "other"; elements.sessions.emit("change"); }
    if (change === "pagehide") context.window.emit("pagehide");
    resolvePage(jsonResponse(historyPage("session", 16, 2, null)));
    await loading;
    assert.equal(calls, 2, change);
    assert.equal(elements.history.children.length, 0, change);
    assert.equal(elements["more-history"].disabled, true, change);
    assert.equal(elements["history-status"].textContent, "", change);
  }
});

test("stale first-page 404 cannot trigger a fallback in a new context", async () => {
  let resolveResponse;
  const calls = [];
  const { elements } = setup(url => {
    calls.push(url);
    return new Promise(resolve => { resolveResponse = resolve; });
  });
  elements.repository.emit("input");
  elements["history-id"].value = "session";
  const loading = elements["view-history"].emit("click");
  elements.token.value = "other-token";
  elements.token.emit("input");
  resolveResponse({ ok: false, status: 404 });
  await loading;
  assert.equal(calls.length, 1);
  assert.equal(elements.history.children.length, 0);
  assert.equal(elements["history-status"].textContent, "");
});

test("a stale history page cannot unblock or overwrite a newer selection", async () => {
  let resolveOld, resolveNew;
  let calls = 0;
  const { elements } = setup(() => {
    calls++;
    if (calls === 1) return Promise.resolve(jsonResponse(historyPage("session", 0, 16, `${historyGeneration}:16`)));
    if (calls === 2) return new Promise(resolve => { resolveOld = resolve; });
    return new Promise(resolve => { resolveNew = resolve; });
  });
  elements.repository.emit("input");
  elements["history-id"].value = "session";
  await elements["view-history"].emit("click");
  const old = elements["more-history"].emit("click");
  elements["history-id"].value = "other";
  elements["history-id"].emit("input");
  const newer = elements["view-history"].emit("click");
  resolveOld(jsonResponse(historyPage("session", 16, 1, null)));
  await old;
  assert.equal(elements["view-history"].disabled, true);
  assert.match(elements["history-status"].textContent, /hämtar/i);
  assert.equal(elements.history.children.length, 0);
  resolveNew(jsonResponse(historyPage("other", 0, 1, null)));
  await newer;
  assert.equal(elements.history.children[0].textContent, "Du: turn 0");
  assert.equal(elements["view-history"].disabled, false);
});

test("a late history response body is discarded after a repository change", async () => {
  let releaseBody, notifyRead;
  const reading = new Promise(resolve => { notifyRead = resolve; });
  let calls = 0;
  const { elements } = setup(async () => {
    calls++;
    if (calls === 1) return jsonResponse(historyPage("session", 0, 16, `${historyGeneration}:16`));
    let delivered = false;
    return {
      ok: true, status: 200,
      body: { getReader: () => ({
        async read() {
          if (delivered) return { done: true };
          delivered = true;
          notifyRead();
          return new Promise(resolve => { releaseBody = resolve; });
        },
        releaseLock() {},
      }) },
    };
  });
  elements.repository.emit("input");
  elements["history-id"].value = "session";
  await elements["view-history"].emit("click");
  const loading = elements["more-history"].emit("click");
  await reading;
  elements.repository.value = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
  elements.repository.emit("input");
  releaseBody({ done: false, value: new TextEncoder().encode(JSON.stringify(historyPage("session", 16, 1, null))) });
  await loading;
  assert.equal(elements.history.children.length, 0);
  assert.equal(elements["history-status"].textContent, "");
  assert.equal(elements["more-history"].disabled, true);
});

test("starting a new chat clears previously displayed history without sending it", async () => {
  const calls = [];
  const { elements } = setup(async (url, options) => {
    calls.push({ url, options });
    if (url === "/v1/chat") {
      const body = JSON.parse(options.body);
      assert.equal(body.message, "new message");
      assert.equal(JSON.stringify(body).includes("turn 0"), false);
      return jsonResponse({ sessionId: body.sessionId, reply: "answer", error: null });
    }
    return jsonResponse(historyPage("session", 0, 16, `${historyGeneration}:16`));
  });
  elements.repository.emit("input");
  elements["history-id"].value = "session";
  await elements["view-history"].emit("click");
  elements.message.value = "new message";
  await elements["chat-form"].emit("submit");
  assert.equal(elements.history.children.length, 0);
  assert.equal(elements["more-history"].disabled, true);
  assert.equal(calls.length, 2);
});

test("history display stops at 256 turns even if an agent offers more", async () => {
  let count = 0;
  const { elements } = setup(async () => {
    const start = count;
    count += 16;
    return jsonResponse(historyPage("session", start, 16, `${historyGeneration}:${count}`));
  });
  elements.repository.emit("input");
  elements["history-id"].value = "session";
  await elements["view-history"].emit("click");
  for (let i = 0; i < 15; i++) await elements["more-history"].emit("click");
  assert.equal(elements.history.children.length, 256);
  assert.equal(elements["more-history"].disabled, true);
  assert.match(elements["history-status"].textContent, /begränsad till 256/i);
  await elements["more-history"].emit("click");
  assert.equal(count, 256);
});

test("project selection reads back an uncertain binding and renders names as text", async () => {
  const projectId = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
  let session;
  let bound = null;
  const paths = [];
  const { elements } = setup(async (url, options) => {
    paths.push(url);
    if (url === "/v1/chat") {
      session = JSON.parse(options.body).sessionId;
      return jsonResponse({ sessionId: session, reply: "Svar", error: null });
    }
    if (url.startsWith("/v1/project-pages?")) return jsonResponse({
      projects: [{ version: 1, id: projectId, definition: { name: "<img onerror=alert(1)>", description: "" } }],
      nextCursor: null,
    });
    if (url === "/v1/session/project") {
      const request = JSON.parse(options.body);
      assert.equal(request.sessionId, session);
      assert.equal(request.projectId, projectId);
      bound = projectId;
      throw new Error("response lost");
    }
    if (url.startsWith("/v1/session/project?")) return jsonResponse({ sessionId: session, projectId: bound });
    throw new Error("unexpected request");
  });
  elements.message.value = "Hej";
  await elements["chat-form"].emit("submit");
  await elements["load-projects"].emit("click");
  assert.equal(elements.projects.children[0].textContent, `<img onerror=alert(1)> (${projectId})`);
  assert.equal(new URLSearchParams(paths[1].split("?")[1]).get("limit"), "10");
  elements.projects.value = projectId;
  await elements["select-project"].emit("click");
  assert.equal(elements["current-project"].textContent, `Aktuellt projekt: ${projectId}`);
  assert.match(elements["project-status"].textContent, /utfall var osäkert/i);
  assert.equal(elements["select-project"].disabled, true);
  elements.repository.emit("input");
  assert.equal(elements.projects.children.length, 0);
  assert.equal(elements["current-project"].textContent, "Aktuellt projekt: okänt");
});

test("late project pages cannot request an old session using a changed token", async () => {
  let resolvePage;
  let extraRequests = 0;
  const { elements } = setup((url, options) => {
    if (url === "/v1/chat") {
      const sessionId = JSON.parse(options.body).sessionId;
      return Promise.resolve(jsonResponse({ sessionId, reply: "Svar", error: null }));
    }
    if (url.startsWith("/v1/project-pages?")) return new Promise(resolve => { resolvePage = resolve; });
    extraRequests++;
    throw new Error("unexpected request");
  });
  elements.message.value = "Hej";
  await elements["chat-form"].emit("submit");
  const loading = elements["load-projects"].emit("click");
  elements.token.value = "new-secret";
  elements.token.emit("input");
  resolvePage(jsonResponse({ projects: [], nextCursor: null }));
  await loading;
  assert.equal(extraRequests, 0);
  assert.equal(elements.projects.children.length, 0);
});

test("project pages reject invalid cursors without offering a next page", async () => {
  const { elements } = setup(async (url, options) => {
    if (url === "/v1/chat") {
      const sessionId = JSON.parse(options.body).sessionId;
      return jsonResponse({ sessionId, reply: "Svar", error: null });
    }
    return jsonResponse({ projects: [], nextCursor: "invalid" });
  });
  elements.message.value = "Hej";
  await elements["chat-form"].emit("submit");
  await elements["load-projects"].emit("click");
  assert.match(elements["project-status"].textContent, /kunde inte hämtas/i);
  assert.equal(elements["more-projects"].disabled, true);
});

test("a successful project post does not claim success if readback differs", async () => {
  const projectId = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
  let session;
  const { elements } = setup(async (url, options) => {
    if (url === "/v1/chat") {
      session = JSON.parse(options.body).sessionId;
      return jsonResponse({ sessionId: session, reply: "Svar", error: null });
    }
    if (url.startsWith("/v1/project-pages?")) return jsonResponse({
      projects: [{ version: 1, id: projectId, definition: { name: "Synthetic", description: "" } }],
      nextCursor: null,
    });
    if (url === "/v1/session/project") return jsonResponse({});
    return jsonResponse({ sessionId: session, projectId: null });
  });
  elements.message.value = "Hej";
  await elements["chat-form"].emit("submit");
  await elements["load-projects"].emit("click");
  elements.projects.value = projectId;
  await elements["select-project"].emit("click");
  assert.match(elements["project-status"].textContent, /inte bekräftas/i);
});

test("project discovery stops at 5000 entries and advances the returned cursor", async () => {
  let session;
  let pages = 0;
  const projectId = index => `00000000-0000-0000-0000-${index.toString(16).padStart(12, "0")}`;
  const { elements } = setup(async (url, options) => {
    if (url === "/v1/chat") {
      session = JSON.parse(options.body).sessionId;
      return jsonResponse({ sessionId: session, reply: "Svar", error: null });
    }
    if (url.startsWith("/v1/session/project?")) return jsonResponse({ sessionId: session, projectId: null });
    const query = new URLSearchParams(url.split("?")[1]);
    assert.equal(query.get("after"), pages === 0 ? null : projectId(pages * 10));
    const list = Array.from({ length: 10 }, (_, index) => ({
      version: 1,
      id: projectId(pages * 10 + index + 1),
      definition: { name: "Synthetic", description: "" },
    }));
    pages++;
    return jsonResponse({ projects: list, nextCursor: list[9].id });
  });
  elements.message.value = "Hej";
  await elements["chat-form"].emit("submit");
  await elements["load-projects"].emit("click");
  for (let page = 1; page < 500; page++) await elements["more-projects"].emit("click");
  assert.equal(pages, 500);
  assert.equal(elements.projects.children.length, 5000);
  assert.equal(elements["more-projects"].disabled, true);
  assert.match(elements["project-status"].textContent, /5 000/);
  await elements["more-projects"].emit("click");
  assert.equal(pages, 500);
});

function artifactRecord(name, revision, text, overrides = {}) {
  return { version: 1, project_id: sourceProject, name, revision, text, ...overrides };
}
function setDraft(elements, text) {
  elements["artifact-draft"].value = text;
  elements["artifact-draft"].emit("input");
}

test("manual artifact editing opens current head and explicitly saves its exact revision and text", async () => {
  const first = randomUUID(), next = randomUUID();
  const { elements, requests } = await sourceFixture(({ url, options }) => {
    if (url.includes("/artifact-pages?")) return jsonResponse({
      artifacts: [{ name: "STATE.md", revision: randomUUID() }], next_cursor: null,
    });
    if (url.endsWith("/artifacts/STATE.md")) {
      if (options.method === "PUT") return jsonResponse(artifactRecord("STATE.md", next, "<edited> å"));
      return jsonResponse(artifactRecord("STATE.md", first, "head"));
    }
  });
  await elements["load-artifacts"].emit("click");
  elements.artifacts.value = "STATE.md";
  await elements["artifact-edit-selected"].emit("click");
  assert.equal(elements["artifact-draft"].value, "head");
  setDraft(elements, "<edited> å");
  await elements["artifact-save"].emit("click");
  const write = requests.find(r => r.options.method === "PUT");
  assert.deepEqual(JSON.parse(write.options.body), { revision: first, text: "<edited> å" });
  assert.equal(write.url, `/v1/projects/${sourceProject}/artifacts/STATE.md`);
  assert.equal(write.options.headers["X-JAIne-Copilot-PAT"], undefined);
  assert.match(elements["artifact-edit-status"].textContent, new RegExp(next));
  assert.equal(elements["artifact-draft"].value, "<edited> å");
  assert.equal(elements.conversation.children.length, 2);
});

test("new artifacts, name and UTF-8 limits require explicit valid local writes", async () => {
  const next = randomUUID();
  const { elements, requests, context } = await sourceFixture(({ url, options }) => {
    if (options.method === "PUT") return jsonResponse(artifactRecord("GAPS.md", next, JSON.parse(options.body).text));
  });
  for (const name of ["../state", "", "a".repeat(65), "é"]) {
    elements["artifact-edit-name"].value = name;
    elements["artifact-edit-name"].emit("input");
    await elements["artifact-edit-new"].emit("click");
    assert.equal(elements["artifact-save"].disabled, true);
  }
  elements["artifact-edit-name"].value = "GAPS.md";
  elements["artifact-edit-name"].emit("input");
  await elements["artifact-edit-new"].emit("click");
  for (const text of ["😀".repeat(131073), "\ud800"]) {
    setDraft(elements, text);
    await elements["artifact-save"].emit("click");
    assert.match(elements["artifact-edit-status"].textContent, /512 KiB/);
  }
  setDraft(elements, "😀".repeat(131072));
  context.window.confirm = () => false;
  await elements["artifact-save"].emit("click");
  assert.equal(requests.filter(r => r.options.method === "PUT").length, 0);
  context.window.confirm = () => true;
  await elements["artifact-save"].emit("click");
  const put = requests.filter(r => r.options.method === "PUT");
  assert.equal(put.length, 1);
  assert.equal(JSON.parse(put[0].options.body).revision, "new");
  assert.equal(elements["artifact-draft"].value.length, 262144);
});

test("artifact quota failures keep the draft and report that nothing was saved", async () => {
  const { elements, requests, context } = await sourceFixture(({ options }) => {
    if (options.method === "PUT") return { ok: false, status: 507 };
  });
  elements["artifact-edit-name"].value = "GAPS.md";
  elements["artifact-edit-name"].emit("input");
  await elements["artifact-edit-new"].emit("click");
  setDraft(elements, "Local gaps");
  context.window.confirm = () => true;
  await elements["artifact-save"].emit("click");
  assert.equal(requests.filter(r => r.options.method === "PUT").length, 1);
  assert.equal(elements["artifact-draft"].value, "Local gaps");
  assert.match(elements["artifact-edit-status"].textContent, /lagringsutrymme är fullt/);
  assert.match(elements["artifact-edit-status"].textContent, /utkastet är inte sparat/);
});

test("conflict and unknown save outcomes preserve drafts, block retries and require manual reconciliation", async () => {
  for (const outcome of ["conflict", "lost", "invalid"]) {
    const first = randomUUID(), current = randomUUID(), next = randomUUID();
    let writes = 0, reads = 0;
    const { elements, requests, context } = await sourceFixture(({ url, options }) => {
      if (!url.endsWith("/artifacts/state")) return;
      if (options.method === "PUT") {
        if (++writes === 1) {
          if (outcome === "conflict") return { ok: false, status: 409 };
          if (outcome === "lost") throw new Error("lost synthetic response");
          return jsonResponse(artifactRecord("state", first, "edited"));
        }
        return jsonResponse(artifactRecord("state", next, "edited"));
      }
      return jsonResponse(artifactRecord("state", ++reads === 1 ? first : current, reads === 1 ? "base" : "other"));
    });
    elements["artifact-edit-name"].value = "state";
    await elements["artifact-edit-open"].emit("click");
    setDraft(elements, "edited");
    await elements["artifact-save"].emit("click");
    assert.equal(elements["artifact-draft"].value, "edited");
    assert.equal(elements["artifact-save"].disabled, true);
    assert.match(elements["artifact-edit-status"].textContent, outcome === "conflict" ? /konflikt/i : /okänt/);
    await elements["artifact-save"].emit("click");
    assert.equal(writes, 1);
    await elements["artifact-reconcile"].emit("click");
    assert.match(elements["artifact-comparison"].textContent, /other/);
    assert.equal(elements["artifact-draft"].value, "edited");
    context.window.confirm = () => false;
    elements["artifact-accept-head"].emit("click");
    assert.equal(elements["artifact-save"].disabled, true);
    context.window.confirm = () => true;
    elements["artifact-accept-head"].emit("click");
    assert.equal(writes, 1);
    await elements["artifact-save"].emit("click");
    assert.equal(writes, 2);
    const put = requests.filter(r => r.options.method === "PUT");
    assert.deepEqual(JSON.parse(put[1].options.body), { revision: current, text: "edited" });
  }
});

test("reconciliation 404 remains ambiguous and only permits an explicitly confirmed new CAS", async () => {
  const { elements, requests } = await sourceFixture(({ url, options }) => {
    if (options.method === "PUT") return { ok: false, status: 409 };
    if (url.endsWith("/artifacts/new-name")) return { ok: false, status: 404 };
  });
  elements["artifact-edit-name"].value = "new-name";
  elements["artifact-edit-new"].emit("click");
  setDraft(elements, "draft");
  await elements["artifact-save"].emit("click");
  await elements["artifact-reconcile"].emit("click");
  assert.match(elements["artifact-comparison"].textContent, /projektet eller artefakten saknas/);
  elements["artifact-accept-head"].emit("click");
  assert.equal(requests.filter(r => r.options.method === "PUT").length, 1);
  await elements["artifact-save"].emit("click");
  assert.equal(JSON.parse(requests.filter(r => r.options.method === "PUT")[1].options.body).revision, "new");
});

test("manual edits reject changed project and malformed heads without writing", async () => {
  for (const mode of ["binding", "wrong", "oversize", "missing"]) {
    let active = false;
    const { elements, requests } = await sourceFixture(({ url, session }) => {
      if (active && mode === "binding" && url.startsWith("/v1/session/project?"))
        return jsonResponse({ sessionId: session, projectId: null });
      if (url.endsWith("/artifacts/state")) {
        if (mode === "missing") return { ok: false, status: 404 };
        return jsonResponse(artifactRecord("state", randomUUID(),
          mode === "oversize" ? "x".repeat(512 * 1024 + 1) : "x",
          mode === "wrong" ? { project_id: sourceId(1) } : {}));
      }
    });
    active = true;
    elements["artifact-edit-name"].value = "state";
    await elements["artifact-edit-open"].emit("click");
    assert.equal(elements["artifact-save"].disabled, true);
    assert.match(elements["artifact-edit-status"].textContent, /kunde inte läsas/);
    assert.equal(requests.some(r => r.options.method === "PUT"), false);
    if (mode === "binding") assert.equal(requests.some(r => r.url.endsWith("/artifacts/state")), false);
  }
});

test("late artifact opens and writes cannot cross context and retain a quarantined draft", async () => {
  for (const stage of ["open", "preflight", "write"]) {
    for (const change of ["token", "repository", "session"]) {
      let active = false, resolve, signal;
      const first = randomUUID();
      const { elements, requests, context, session } = await sourceFixture(({ url, options }) => {
        if (active && ((stage === "preflight" && url.startsWith("/v1/session/project?")) ||
            (stage === "open" && url.endsWith("/artifacts/state") && !options.method) ||
            (stage === "write" && options.method === "PUT"))) {
          signal = options.signal;
          return new Promise(r => { resolve = r; });
        }
        if (url.endsWith("/artifacts/state")) return jsonResponse(artifactRecord("state", first, "base"));
      });
      elements["artifact-edit-name"].value = "state";
      if (stage !== "open") {
        await elements["artifact-edit-open"].emit("click");
        setDraft(elements, "private draft");
      }
      active = true;
      const waiting = stage === "open" ? elements["artifact-edit-open"].emit("click") : elements["artifact-save"].emit("click");
      while (!resolve) await Promise.resolve();
      if (change === "token" || change === "repository") elements[change].emit("input");
      if (change === "session") elements["new-session"].emit("click");
      assert.equal(signal.aborted, true);
      if (stage === "preflight") resolve(jsonResponse({ sessionId: session, projectId: sourceProject }));
      else resolve(jsonResponse(artifactRecord("state", randomUUID(), stage === "write" ? "private draft" : "base")));
      await waiting;
      assert.equal(elements["artifact-draft"].value, "");
      assert.equal(elements["artifact-save"].disabled, true);
      if (stage === "preflight") assert.equal(requests.some(r => r.options.method === "PUT"), false);
      if (stage !== "open") {
        context.window.confirm = () => false;
        elements["artifact-show-draft"].emit("click");
        assert.equal(elements["artifact-draft"].value, "");
        context.window.confirm = () => true;
        elements["artifact-show-draft"].emit("click");
        assert.equal(elements["artifact-draft"].value, "private draft");
        assert.equal(elements["artifact-draft"].readOnly, true);
      }
    }
  }
});

test("changed project suspends the draft before sending a write", async () => {
  let binding = sourceProject;
  const { elements, requests } = await sourceFixture(({ url, session }) => {
    if (url.startsWith("/v1/session/project?")) return jsonResponse({ sessionId: session, projectId: binding });
  });
  elements["artifact-edit-name"].value = "state";
  elements["artifact-edit-new"].emit("click");
  setDraft(elements, "kept");
  binding = sourceId(2);
  await elements["artifact-save"].emit("click");
  assert.equal(requests.some(r => r.options.method === "PUT"), false);
  assert.equal(elements["artifact-draft"].value, "");
  assert.equal(elements["artifact-save"].disabled, true);
  elements["artifact-show-draft"].emit("click");
  assert.equal(elements["artifact-draft"].value, "kept");
});

test("textarea newline normalization is disclosed before saving", async () => {
  const { elements, context } = await sourceFixture(({ url, options }) => {
    if (url.endsWith("/artifacts/state")) {
      return jsonResponse(artifactRecord("state", randomUUID(), options.method === "PUT" ? "a\nb" : "a\r\nb"));
    }
  });
  let value = "";
  Object.defineProperty(elements["artifact-draft"], "value", {
    get() { return value; },
    set(text) { value = text.replace(/\r\n?/g, "\n"); },
  });
  elements["artifact-edit-name"].value = "state";
  await elements["artifact-edit-open"].emit("click");
  assert.equal(elements["artifact-draft"].value, "a\nb");
  assert.match(elements["artifact-edit-status"].textContent, /normaliserade radslut/);
  let confirmation;
  context.window.confirm = text => { confirmation = text; return false; };
  await elements["artifact-save"].emit("click");
  assert.match(confirmation, /Radsluten normaliserades/);
});

test("timeout after dispatch remains uncertain even if a success arrives late", async () => {
  let resolve, timer;
  const { elements, context, requests } = await sourceFixture(({ options }) => {
    if (options.method === "PUT") return new Promise(r => { resolve = r; });
  });
  context.setTimeout = callback => { timer = callback; return 1; };
  context.clearTimeout = () => {};
  elements["artifact-edit-name"].value = "state";
  elements["artifact-edit-new"].emit("click");
  setDraft(elements, "synthetic");
  const saving = elements["artifact-save"].emit("click");
  while (!resolve) await Promise.resolve();
  timer();
  resolve(jsonResponse(artifactRecord("state", randomUUID(), "synthetic")));
  await saving;
  assert.equal(elements["artifact-save"].disabled, true);
  assert.equal(elements["artifact-draft"].value, "synthetic");
  assert.match(elements["artifact-edit-status"].textContent, /okänt/);
  await elements["artifact-save"].emit("click");
  assert.equal(requests.filter(r => r.options.method === "PUT").length, 1);
});

test("late reconciliation is discarded and cannot unblock a newer request", async () => {
  let resolveHead, resolveChat;
  const { elements, context } = await sourceFixture(({ url, options }) => {
    if (options.method === "PUT") return { ok: false, status: 503 };
    if (url.endsWith("/artifacts/state")) return new Promise(r => { resolveHead = r; });
  });
  elements["artifact-edit-name"].value = "state";
  elements["artifact-edit-new"].emit("click");
  setDraft(elements, "draft");
  await elements["artifact-save"].emit("click");
  const reconciling = elements["artifact-reconcile"].emit("click");
  while (!resolveHead) await Promise.resolve();
  elements["new-session"].emit("click");
  const originalFetch = context.fetch;
  context.fetch = (url, options) => {
    if (url === "/v1/chat") return new Promise(r => { resolveChat = r; });
    return originalFetch(url, options);
  };
  elements.message.value = "synthetic next turn";
  const chatting = elements["chat-form"].emit("submit");
  resolveHead(jsonResponse(artifactRecord("state", randomUUID(), "old head")));
  await reconciling;
  assert.equal(elements["artifact-comparison"].textContent, "");
  assert.equal(elements["artifact-accept-head"].disabled, true);
  assert.equal(elements.send.disabled, true);
  resolveChat({ ok: false, status: 503 });
  await chatting;
  assert.equal(elements.send.disabled, false);
});

test("pagehide clears even quarantined artifact drafts", async () => {
  const { elements, context } = await sourceFixture(() => {});
  elements["artifact-edit-name"].value = "state";
  elements["artifact-edit-new"].emit("click");
  setDraft(elements, "synthetic private draft");
  elements.token.emit("input");
  context.window.emit("pagehide");
  assert.equal(elements["artifact-draft"].value, "");
  assert.equal(elements["artifact-show-draft"].disabled, true);
  elements["artifact-show-draft"].emit("click");
  assert.equal(elements["artifact-draft"].value, "");
});

test("Copilot session cannot expose or send a quarantined project draft", async () => {
  const copilotId = randomUUID();
  const { elements, requests } = await sourceFixture(({ url }) =>
    url === "/v1/sessions"
      ? jsonResponse({ sessionId: copilotId, provider: "copilot-chat-only", model: "synthetic" })
      : undefined);
  elements["artifact-edit-name"].value = "state";
  elements["artifact-edit-new"].emit("click");
  setDraft(elements, "synthetic private draft");
  await elements["new-copilot"].emit("click");
  assert.equal(elements["artifact-draft"].value, "");
  assert.equal(elements["artifact-save"].disabled, true);
  assert.equal(elements["artifact-show-draft"].disabled, true);
  elements["artifact-show-draft"].emit("click");
  await elements["artifact-save"].emit("click");
  assert.equal(elements["artifact-draft"].value, "");
  assert.equal(requests.some(r => r.options.method === "PUT"), false);
  assert.equal(requests.at(-1).options.body.includes("synthetic private draft"), false);
});

test("artifact reader verifies project binding and renders the listed revision as text", async () => {
  const projectId = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
  const revision = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
  let session;
  const requests = [];
  const { elements } = setup(async (url, options) => {
    requests.push(url);
    if (url === "/v1/chat") {
      session = JSON.parse(options.body).sessionId;
      return jsonResponse({ sessionId: session, reply: "Svar", error: null });
    }
    if (url.startsWith("/v1/project-pages?")) return jsonResponse({
      projects: [{ version: 1, id: projectId, definition: { name: "Synthetic", description: "" } }],
      nextCursor: null,
    });
    if (url.startsWith("/v1/session/project?")) return jsonResponse({ sessionId: session, projectId });
    if (url.includes("/artifact-pages?")) return jsonResponse({
      artifacts: [{ name: "state", revision }], next_cursor: null,
    });
    if (url.endsWith(`/artifacts/state/revisions/${revision}`)) return jsonResponse({
      version: 1, project_id: projectId, name: "state", revision, text: "<img onerror=alert(1)>",
    });
    throw new Error("unexpected request");
  });
  elements.message.value = "Hej";
  await elements["chat-form"].emit("submit");
  await elements["load-projects"].emit("click");
  await elements["load-artifacts"].emit("click");
  elements.artifacts.value = "state";
  await elements["view-artifact"].emit("click");
  assert.equal(elements["artifact-content"].textContent, "<img onerror=alert(1)>");
  assert.equal(elements.conversation.children.length, 2);
  assert.equal(requests.filter(url => url.startsWith("/v1/session/project?")).length, 3);
  elements.artifacts.emit("change");
  assert.equal(elements["artifact-content"].textContent, "");
  assert.equal(elements["artifact-status"].textContent, "");
  elements.repository.emit("input");
  assert.equal(elements["artifact-content"].textContent, "");
  assert.equal(elements.artifacts.children.length, 0);
});

test("artifact reader rejects changed bindings before accessing project content", async () => {
  const projectId = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
  let session;
  let binding = projectId;
  let artifactRequests = 0;
  const { elements } = setup(async (url, options) => {
    if (url === "/v1/chat") {
      session = JSON.parse(options.body).sessionId;
      return jsonResponse({ sessionId: session, reply: "Svar", error: null });
    }
    if (url.startsWith("/v1/project-pages?")) return jsonResponse({
      projects: [{ version: 1, id: projectId, definition: { name: "Synthetic", description: "" } }],
      nextCursor: null,
    });
    if (url.startsWith("/v1/session/project?")) return jsonResponse({ sessionId: session, projectId: binding });
    artifactRequests++;
    throw new Error("unexpected request");
  });
  elements.message.value = "Hej";
  await elements["chat-form"].emit("submit");
  await elements["load-projects"].emit("click");
  binding = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
  await elements["load-artifacts"].emit("click");
  assert.equal(artifactRequests, 0);
  assert.match(elements["artifact-status"].textContent, /kunde inte hämtas/i);
});

test("artifact reader rejects mismatched revision data", async () => {
  const projectId = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
  const revision = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
  let session;
  const { elements } = setup(async (url, options) => {
    if (url === "/v1/chat") {
      session = JSON.parse(options.body).sessionId;
      return jsonResponse({ sessionId: session, reply: "Svar", error: null });
    }
    if (url.startsWith("/v1/project-pages?")) return jsonResponse({
      projects: [{ version: 1, id: projectId, definition: { name: "Synthetic", description: "" } }],
      nextCursor: null,
    });
    if (url.startsWith("/v1/session/project?")) return jsonResponse({ sessionId: session, projectId });
    if (url.includes("/artifact-pages?")) return jsonResponse({
      artifacts: [{ name: "state", revision }], next_cursor: null,
    });
    return jsonResponse({ version: 1, project_id: projectId, name: "other", revision, text: "private" });
  });
  elements.message.value = "Hej";
  await elements["chat-form"].emit("submit");
  await elements["load-projects"].emit("click");
  await elements["load-artifacts"].emit("click");
  elements.artifacts.value = "state";
  await elements["view-artifact"].emit("click");
  assert.equal(elements["artifact-content"].textContent, "");
  assert.match(elements["artifact-status"].textContent, /kunde inte läsas/i);
});

test("artifact reader limits displayed text to 512 KiB of UTF-8", async () => {
  const projectId = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
  const revision = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
  let session;
  let text = "😀".repeat(131072);
  const { elements } = setup(async (url, options) => {
    if (url === "/v1/chat") {
      session = JSON.parse(options.body).sessionId;
      return jsonResponse({ sessionId: session, reply: "Svar", error: null });
    }
    if (url.startsWith("/v1/project-pages?")) return jsonResponse({
      projects: [{ version: 1, id: projectId, definition: { name: "Synthetic", description: "" } }],
      nextCursor: null,
    });
    if (url.startsWith("/v1/session/project?")) return jsonResponse({ sessionId: session, projectId });
    if (url.includes("/artifact-pages?")) return jsonResponse({
      artifacts: [{ name: "state", revision }], next_cursor: null,
    });
    return jsonResponse({ version: 1, project_id: projectId, name: "state", revision, text });
  });
  elements.message.value = "Hej";
  await elements["chat-form"].emit("submit");
  await elements["load-projects"].emit("click");
  await elements["load-artifacts"].emit("click");
  elements.artifacts.value = "state";
  await elements["view-artifact"].emit("click");
  assert.equal(elements["artifact-content"].textContent, text);
  text += "x";
  await elements["view-artifact"].emit("click");
  assert.equal(elements["artifact-content"].textContent, "");
  assert.match(elements["artifact-status"].textContent, /kunde inte läsas/i);
});

test("late project verification cannot request artifacts with a changed token", async () => {
  const projectId = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
  let session;
  let verificationCount = 0;
  let resolveVerification;
  let artifactRequests = 0;
  const { elements } = setup((url, options) => {
    if (url === "/v1/chat") {
      session = JSON.parse(options.body).sessionId;
      return Promise.resolve(jsonResponse({ sessionId: session, reply: "Svar", error: null }));
    }
    if (url.startsWith("/v1/project-pages?")) return Promise.resolve(jsonResponse({
      projects: [{ version: 1, id: projectId, definition: { name: "Synthetic", description: "" } }],
      nextCursor: null,
    }));
    if (url.startsWith("/v1/session/project?")) {
      verificationCount++;
      if (verificationCount === 1) return Promise.resolve(jsonResponse({ sessionId: session, projectId }));
      return new Promise(resolve => { resolveVerification = resolve; });
    }
    artifactRequests++;
    throw new Error("unexpected request");
  });
  elements.message.value = "Hej";
  await elements["chat-form"].emit("submit");
  await elements["load-projects"].emit("click");
  const loading = elements["load-artifacts"].emit("click");
  elements.token.value = "new-secret";
  elements.token.emit("input");
  resolveVerification(jsonResponse({ sessionId: session, projectId }));
  await loading;
  assert.equal(artifactRequests, 0);
  assert.equal(elements.artifacts.children.length, 0);
});

test("artifact discovery stops at 5000 entries using validated cursors", async () => {
  const projectId = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
  const revision = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
  const name = index => `item${index.toString().padStart(5, "0")}`;
  let session;
  let pages = 0;
  const { elements } = setup(async (url, options) => {
    if (url === "/v1/chat") {
      session = JSON.parse(options.body).sessionId;
      return jsonResponse({ sessionId: session, reply: "Svar", error: null });
    }
    if (url.startsWith("/v1/project-pages?")) return jsonResponse({
      projects: [{ version: 1, id: projectId, definition: { name: "Synthetic", description: "" } }],
      nextCursor: null,
    });
    if (url.startsWith("/v1/session/project?")) return jsonResponse({ sessionId: session, projectId });
    const query = new URLSearchParams(url.split("?")[1]);
    assert.equal(query.get("after"), pages === 0 ? null : name(pages * 50));
    const list = Array.from({ length: 50 }, (_, index) => ({ name: name(pages * 50 + index + 1), revision }));
    pages++;
    return jsonResponse({ artifacts: list, next_cursor: list[49].name });
  });
  elements.message.value = "Hej";
  await elements["chat-form"].emit("submit");
  await elements["load-projects"].emit("click");
  await elements["load-artifacts"].emit("click");
  for (let page = 1; page < 100; page++) await elements["more-artifacts"].emit("click");
  assert.equal(pages, 100);
  assert.equal(elements.artifacts.children.length, 5000);
  assert.equal(elements["more-artifacts"].disabled, true);
  assert.match(elements["artifact-status"].textContent, /5 000/);
  await elements["more-artifacts"].emit("click");
  assert.equal(pages, 100);
});

async function revisionFixture(handler) {
  const projectId = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
  const listed = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
  let session;
  const requests = [];
  const fixture = setup(async (url, options) => {
    requests.push({ url, options });
    if (url === "/v1/chat") {
      session = JSON.parse(options.body).sessionId;
      return jsonResponse({ sessionId: session, reply: "Svar", error: null });
    }
    if (url.startsWith("/v1/project-pages?")) return jsonResponse({
      projects: [{ version: 1, id: projectId, definition: { name: "Synthetic", description: "" } }],
      nextCursor: null,
    });
    if (url.startsWith("/v1/session/project?")) {
      const override = await handler({ url, options, session, projectId, listed });
      return override ?? jsonResponse({ sessionId: session, projectId });
    }
    if (url.includes("/artifact-pages?")) return jsonResponse({
      artifacts: [{ name: "state", revision: listed }, { name: "other", revision: listed }].sort((a, b) => a.name.localeCompare(b.name)),
      next_cursor: null,
    });
    return handler({ url, options, session, projectId, listed });
  });
  const { elements } = fixture;
  elements.message.value = "Hej";
  await elements["chat-form"].emit("submit");
  await elements["load-projects"].emit("click");
  await elements["load-artifacts"].emit("click");
  elements.artifacts.value = "state";
  elements.artifacts.emit("change");
  return { ...fixture, projectId, listed, requests };
}

test("revision history pages and explicitly reads a selected historical identity as text", async () => {
  const older = "cccccccc-cccc-cccc-cccc-cccccccccccc";
  const { elements, projectId, listed, requests } = await revisionFixture(({ url, projectId, listed }) => {
    if (url.includes("/revisions?")) return jsonResponse({ revisions: [listed, older], next_cursor: null });
    if (url.endsWith(`/revisions/${older}`)) return jsonResponse({
      version: 1, project_id: projectId, name: "state", revision: older, text: "<script>old</script>",
    });
  });
  await elements["load-revisions"].emit("click");
  assert.deepEqual(elements.revisions.children.map(e => e.value), [listed, older]);
  assert.equal(elements["more-revisions"].disabled, true);
  elements.revisions.value = older;
  elements.revisions.emit("change");
  await elements["view-revision"].emit("click");
  assert.equal(elements["artifact-content"].textContent, "<script>old</script>");
  assert.match(elements["artifact-status"].textContent, new RegExp(older));
  assert.equal(requests.at(-2).url.startsWith("/v1/session/project?"), true);
  assert.equal(requests.at(-1).url, `/v1/projects/${projectId}/artifacts/state/revisions/${older}`);
  assert.equal(requests.at(-1).options.headers.Authorization, "Bearer secret");
  elements.artifacts.value = "other";
  elements.artifacts.emit("change");
  assert.equal(elements.revisions.children.length, 0);
  assert.equal(elements["artifact-content"].textContent, "");
  const count = requests.length;
  await elements["view-revision"].emit("click");
  assert.equal(requests.length, count);
});

test("revision history validates cursors, duplicates and canonical identities across pages", async () => {
  const revision = index => `00000000-0000-0000-0000-${index.toString(16).padStart(12, "0")}`;
  let page = 0;
  const { elements } = await revisionFixture(({ url }) => {
    if (!url.includes("/revisions?")) return;
    const query = new URLSearchParams(url.split("?")[1]);
    assert.equal(query.get("limit"), "50");
    assert.equal(query.get("before"), page ? revision(50) : null);
    if (page++ === 0) return jsonResponse({
      revisions: Array.from({ length: 50 }, (_, i) => revision(i + 1)), next_cursor: revision(50),
    });
    return jsonResponse({ revisions: [revision(1)], next_cursor: null });
  });
  await elements["load-revisions"].emit("click");
  assert.equal(elements["more-revisions"].disabled, false);
  await elements["more-revisions"].emit("click");
  assert.match(elements["artifact-status"].textContent, /kunde inte hämtas/i);
  assert.equal(elements.revisions.children.length, 0);

  for (const body of [
    { revisions: [], next_cursor: null },
    { revisions: ["BBBBBBBB-BBBB-BBBB-BBBB-BBBBBBBBBBBB"], next_cursor: null },
    { revisions: [revision(1), revision(1)], next_cursor: null },
    { revisions: [revision(1)], next_cursor: revision(1) },
    { revisions: [revision(1)] },
  ]) {
    const fixture = await revisionFixture(({ url }) => url.includes("/revisions?") ? jsonResponse(body) : undefined);
    await fixture.elements["load-revisions"].emit("click");
    assert.match(fixture.elements["artifact-status"].textContent, /kunde inte hämtas/i);
    assert.equal(fixture.elements.revisions.children.length, 0);
  }
});

test("revision history appends an older page and reads its selected revision", async () => {
  const revision = index => `00000000-0000-0000-0000-${index.toString(16).padStart(12, "0")}`;
  let page = 0;
  const { elements } = await revisionFixture(({ url, projectId }) => {
    if (url.startsWith("/v1/session/project?")) return;
    if (url.includes("/revisions?")) {
      const query = new URLSearchParams(url.split("?")[1]);
      assert.equal(query.get("before"), page ? revision(50) : null);
      if (page++ === 0) return jsonResponse({
        revisions: Array.from({ length: 50 }, (_, i) => revision(i + 1)), next_cursor: revision(50),
      });
      return jsonResponse({ revisions: [revision(51)], next_cursor: null });
    }
    return jsonResponse({ version: 1, project_id: projectId, name: "state", revision: revision(51), text: "older" });
  });
  await elements["load-revisions"].emit("click");
  await elements["more-revisions"].emit("click");
  assert.equal(elements.revisions.children.length, 51);
  assert.equal(elements["more-revisions"].disabled, true);
  elements.revisions.value = revision(51);
  await elements["view-revision"].emit("click");
  assert.equal(elements["artifact-content"].textContent, "older");
});

test("revision history stops at 5000 entries with validated before cursors", async () => {
  const revision = index => `00000000-0000-0000-0000-${index.toString(16).padStart(12, "0")}`;
  let page = 0;
  const { elements } = await revisionFixture(({ url }) => {
    if (!url.includes("/revisions?")) return;
    const query = new URLSearchParams(url.split("?")[1]);
    assert.equal(query.get("before"), page ? revision(page * 50) : null);
    const list = Array.from({ length: 50 }, (_, i) => revision(page * 50 + i + 1));
    page++;
    return jsonResponse({ revisions: list, next_cursor: list[49] });
  });
  await elements["load-revisions"].emit("click");
  for (let i = 1; i < 100; i++) await elements["more-revisions"].emit("click");
  assert.equal(elements.revisions.children.length, 5000);
  assert.equal(elements["more-revisions"].disabled, true);
  assert.match(elements["artifact-status"].textContent, /5 000/);
  await elements["more-revisions"].emit("click");
  assert.equal(page, 100);
});

test("revision reads reject wrong identity and changed project binding", async () => {
  for (const mode of ["revision", "name", "project", "binding"]) {
    let checks = 0;
    let contentRequests = 0;
    const { elements, listed } = await revisionFixture(({ url, session, projectId, listed }) => {
      if (url.startsWith("/v1/session/project?")) {
        checks++;
        if (mode === "binding" && checks === 4) return jsonResponse({ sessionId: session, projectId: null });
        return;
      }
      if (url.includes("/revisions?")) return jsonResponse({ revisions: [listed], next_cursor: null });
      contentRequests++;
      return jsonResponse({
        version: 1, project_id: mode === "project" ? "wrong" : projectId,
        name: mode === "name" ? "other" : "state",
        revision: mode === "revision" ? "wrong" : listed, text: "private",
      });
    });
    await elements["load-revisions"].emit("click");
    elements.revisions.value = listed;
    await elements["view-revision"].emit("click");
    assert.equal(elements["artifact-content"].textContent, "");
    assert.match(elements["artifact-status"].textContent, /kunde inte läsas/i);
    assert.equal(contentRequests, mode === "binding" ? 0 : 1);
  }
});

test("late history and revision responses cannot cross token, repo, session or selection changes", async () => {
  for (const change of ["token", "repository", "session", "artifact", "revision"]) {
    let resolveResponse;
    let stage = "history";
    const { elements, listed, requests } = await revisionFixture(({ url, projectId, listed }) => {
      if (url.includes("/revisions?")) {
        if (stage === "history") return new Promise(resolve => { resolveResponse = resolve; });
        return jsonResponse({ revisions: [listed], next_cursor: null });
      }
      if (url.endsWith(`/revisions/${listed}`)) {
        return new Promise(resolve => { resolveResponse = resolve; });
      }
    });

    if (change === "revision") {
      stage = "read";
      await elements["load-revisions"].emit("click");
      elements.revisions.value = listed;
    }
    const loading = elements[change === "revision" ? "view-revision" : "load-revisions"].emit("click");
    while (!resolveResponse) await new Promise(resolve => setImmediate(resolve));
    if (change === "token" || change === "repository") elements[change].emit("input");
    if (change === "session") elements["new-session"].emit("click");
    if (change === "artifact") {
      elements.artifacts.value = "other";
      elements.artifacts.emit("change");
    }
    if (change === "revision") elements.revisions.emit("change");
    const count = requests.length;
    resolveResponse(change === "revision"
      ? jsonResponse({ version: 1, project_id: "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa", name: "state", revision: listed, text: "private" })
      : jsonResponse({ revisions: [listed], next_cursor: null }));
    await loading;
    assert.equal(requests.length, count);
    assert.equal(elements["artifact-content"].textContent, "");
    if (change !== "revision") assert.equal(elements.revisions.children.length, 0);
  }
});

test("late project verification never sends history or revision requests in a changed context", async () => {
  for (const change of ["token", "repository", "session", "artifact", "revision"]) {
    let suspend = false;
    let resolveVerification;
    const { elements, listed, projectId, requests } = await revisionFixture(({ url }) => {
      if (url.startsWith("/v1/session/project?") && suspend) {
        return new Promise(resolve => { resolveVerification = resolve; });
      }
      if (url.includes("/revisions?")) return jsonResponse({ revisions: [listed], next_cursor: null });
    });
    if (change === "revision") {
      await elements["load-revisions"].emit("click");
      elements.revisions.value = listed;
    }
    const sessionId = new URLSearchParams(requests.find(r => r.url.startsWith("/v1/session/project?")).url.split("?")[1]).get("sessionId");
    suspend = true;
    const loading = elements[change === "revision" ? "view-revision" : "load-revisions"].emit("click");
    while (!resolveVerification) await new Promise(resolve => setImmediate(resolve));
    if (change === "token" || change === "repository") elements[change].emit("input");
    if (change === "session") elements["new-session"].emit("click");
    if (change === "artifact") {
      elements.artifacts.value = "other";
      elements.artifacts.emit("change");
    }
    if (change === "revision") elements.revisions.emit("change");
    const count = requests.length;
    resolveVerification(jsonResponse({ sessionId, projectId }));
    await loading;
    assert.equal(requests.length, count);
    assert.equal(elements["artifact-content"].textContent, "");
  }
});

async function approvalChat(approvalResponses) {
  const calls = [];
  const id = "dddddddd-dddd-4ddd-8ddd-dddddddddd01";
  let session = null;
  const { elements } = setup(async (url, options) => {
    calls.push({ url, options });
    if (url === "/v1/chat") {
      session = JSON.parse(options.body).sessionId;
      return jsonResponse({ sessionId: session, reply: "", error: null,
        approval: { id, tool: "delete_model", arguments: { modelId: "<m>" }, destructive: true, expiresInSeconds: 600 } });
    }
    if (url === `/v1/approvals/${id}`) return approvalResponses(session);
    if (url === "/v1/chat/stop") return { ok: true, status: 202 };
    throw new Error("unexpected request");
  });
  elements.message.value = "ta bort";
  const pending = elements["chat-form"].emit("submit");
  await new Promise(resolve => setImmediate(resolve));
  await new Promise(resolve => setImmediate(resolve));
  const card = elements.conversation.children.find(item => item.className === "approval");
  return { elements, calls, card, pending, id, session: () => session };
}

test("the advanced view asks before a change and sends the answer", async () => {
  for (const [button, approve] of [[2, true], [3, false]]) {
    const chat = await approvalChat(session => jsonResponse({ sessionId: session, reply: "Färdigt" }));
    const [summary, details] = chat.card.children;
    assert.match(summary.textContent, /delete_model.*kan inte ångras/);
    assert.equal(details.textContent, JSON.stringify({ modelId: "<m>" }, null, 2));
    assert.equal(chat.calls.length, 1);
    assert.equal(JSON.parse(chat.calls[0].options.body).interactiveApproval, true);
    assert.equal(chat.elements.status.textContent, "Väntar på din bekräftelse.");
    chat.card.children[button].emit("click");
    await chat.pending;
    assert.deepEqual(JSON.parse(chat.calls[1].options.body), { sessionId: chat.session(), approve });
    assert.match(chat.elements.conversation.children.at(-1).textContent, /Färdigt/);
    assert.equal(chat.elements.send.disabled, false);
  }
});

test("the advanced view denies the open question when the session is left", async () => {
  const chat = await approvalChat(session => jsonResponse({ sessionId: session, reply: "Gammalt" }));
  // Leaving the page clears the token before the denial is sent.
  chat.elements.token.value = "";
  chat.elements["new-session"].emit("click");
  await chat.pending;
  assert.deepEqual(chat.calls.map(call => call.url).slice(1),
    ["/v1/chat/stop", `/v1/approvals/${chat.id}`]);
  for (const call of chat.calls.slice(1)) {
    assert.equal(call.options.signal, undefined);
    assert.equal(call.options.keepalive, true);
    assert.equal(call.options.headers.Authorization, "Bearer secret");
  }
  assert.equal(JSON.parse(chat.calls[2].options.body).approve, false);
  assert.equal(chat.elements.conversation.children.some(item => /Gammalt/.test(item.textContent)), false);
});

test("the advanced view reports an expired confirmation", async () => {
  const chat = await approvalChat(() => ({ ok: false, status: 404 }));
  chat.card.children[2].emit("click");
  await chat.pending;
  assert.match(chat.elements.status.textContent, /gått ut/);
  assert.equal(chat.elements.send.disabled, false);
});

test("the advanced view lists decisions and warns when a turn fails after approval", async () => {
  const done = await approvalChat(session => jsonResponse({ sessionId: session, reply: "Färdigt",
    approvals: [{ tool: "delete_model", decision: "approved" }] }));
  done.card.children[2].emit("click");
  await done.pending;
  assert.match(done.elements.conversation.children.at(-1).textContent, /delete_model: godkänt/);
  const failed = await approvalChat(() => ({ ok: false, status: 503 }));
  failed.card.children[2].emit("click");
  await failed.pending;
  assert.match(failed.elements.conversation.children.at(-1).textContent,
    /Kontrollera i 2c8.*delete_model/);
});

test("the advanced view stop button ends the answer and denies the open question", async () => {
  const chat = await approvalChat(session => jsonResponse({ sessionId: session, reply: "Svaret avbröts." }));
  assert.equal(chat.elements["stop-chat"].disabled, false);
  await chat.elements["stop-chat"].emit("click");
  await chat.pending;
  assert.deepEqual(chat.calls.map(call => call.url).slice(1),
    ["/v1/chat/stop", `/v1/approvals/${chat.id}`]);
  assert.deepEqual(JSON.parse(chat.calls[1].options.body), { sessionId: chat.session() });
  assert.equal(JSON.parse(chat.calls[2].options.body).approve, false);
  assert.match(chat.elements.conversation.children.at(-1).textContent, /Svaret avbröts/);
  assert.equal(chat.elements["stop-chat"].disabled, true);
});

test("the advanced view does not show a question that arrives after stop", async () => {
  const calls = [];
  const id = "dddddddd-dddd-4ddd-8ddd-dddddddddd02";
  let release;
  const { elements } = setup((url, options) => {
    calls.push({ url, options });
    if (url === "/v1/chat") return new Promise(resolve => { release = resolve; });
    if (url === "/v1/chat/stop") return Promise.resolve({ ok: true, status: 202 });
    const session = JSON.parse(options.body).sessionId;
    return Promise.resolve(jsonResponse({ sessionId: session, reply: "Svaret avbröts." }));
  });
  elements.message.value = "ändra";
  const pending = elements["chat-form"].emit("submit");
  await elements["stop-chat"].emit("click");
  release(jsonResponse({ sessionId: JSON.parse(calls[0].options.body).sessionId, reply: "",
    error: null, approval: { id, tool: "update_titles", arguments: {}, destructive: false,
      expiresInSeconds: 600 } }));
  await pending;
  assert.equal(elements.conversation.children.some(item => item.className === "approval"), false);
  assert.equal(JSON.parse(calls.at(-1).options.body).approve, false);
});

async function handoffWithApproval(approvalResponse) {
  const id = randomUUID();
  const calls = [];
  const fragment = "#" + encodeURIComponent(JSON.stringify({
    token: "secret", sessionId: id, repositoryId: repo, provider: "ollama",
  }));
  const {elements} = setup(async (url, options) => {
    calls.push({url, options});
    if (url.startsWith("/v1/session/repository-history?")) return jsonResponse({sessionId: id, repositoryId: repo, turns: []});
    if (url.startsWith("/v1/session/model?")) return jsonResponse({sessionId: id, provider: "ollama", model: "m"});
    if (url.startsWith("/v1/session/approval?")) return approvalResponse(id);
    if (url === "/v1/session/approval/revoke") return jsonResponse({revoked: true});
    throw new Error("unexpected request");
  }, fragment);
  for (let turn = 0; turn < 5; turn++) await new Promise(resolve => setImmediate(resolve));
  const revocations = () => calls.filter(call => call.url === "/v1/session/approval/revoke");
  return {elements, id, revocations};
}

test("a handed over session shows its approval and can ask again", async () => {
  const {elements, id, revocations} = await handoffWithApproval(
    session => jsonResponse({sessionId: session, active: true}));
  assert.equal(elements["session-approval"].hidden, false);
  await elements["revoke-approval"].emit("click");
  assert.equal(elements["session-approval"].hidden, true);
  assert.deepEqual(JSON.parse(revocations()[0].options.body), {sessionId: id});
  assert.equal(revocations()[0].options.headers.Authorization, "Bearer secret");
});

test("an unreadable approval state makes the handed over session ask again", async () => {
  const {elements, revocations} = await handoffWithApproval(() => ({ok: false, status: 500}));
  assert.notEqual(elements["session-approval"].hidden, false);
  assert.equal(revocations().length, 1);
  assert.match(elements.status.textContent, /Sessionen är öppen/);
});

async function approvableChat(approvalResponses) {
  const calls = [];
  const id = "dddddddd-dddd-4ddd-8ddd-dddddddddd03";
  let session = null;
  const { elements } = setup(async (url, options) => {
    calls.push({ url, options });
    if (url === "/v1/chat") {
      session = JSON.parse(options.body).sessionId;
      return jsonResponse({ sessionId: session, reply: "", error: null, sessionApproval: false,
        approval: { id, tool: "update_titles", arguments: {}, destructive: false,
          sessionApprovable: true, expiresInSeconds: 600 } });
    }
    if (url === `/v1/approvals/${id}`) return approvalResponses(session);
    if (url === "/v1/session/approval/revoke") return jsonResponse({ revoked: true });
    throw new Error("unexpected request");
  });
  elements.message.value = "byt titel";
  const pending = elements["chat-form"].emit("submit");
  await new Promise(resolve => setImmediate(resolve));
  await new Promise(resolve => setImmediate(resolve));
  const card = elements.conversation.children.find(item => item.className === "approval");
  return { elements, calls, card, pending, id, session: () => session };
}

test("the advanced view can approve the changes of a whole session", async () => {
  const chat = await approvableChat(session => jsonResponse({ sessionId: session, reply: "Färdigt",
    sessionApproval: true, approvals: [{ tool: "update_titles", decision: "approved" },
      { tool: "update_titles", decision: "approved", bySession: true }] }));
  const [summary, , approve, all, deny] = chat.card.children;
  assert.deepEqual([approve.textContent, all.textContent, deny.textContent],
    ["Godkänn", "Godkänn alla ändringar i sessionen", "Neka"]);
  assert.match(summary.textContent, /inte om (några )?fler/);
  all.emit("click");
  await chat.pending;
  assert.deepEqual(JSON.parse(chat.calls[1].options.body),
    { sessionId: chat.session(), approve: true, forSession: true });
  assert.equal(chat.elements["session-approval"].hidden, false);
  assert.match(chat.elements.conversation.children.at(-1).textContent,
    /update_titles: godkänt, update_titles: godkänt automatiskt för sessionen/);
  // A new session starts by asking again, and ends the old approval.
  chat.elements["new-session"].emit("click");
  assert.equal(chat.elements["session-approval"].hidden, true);
  assert.deepEqual(JSON.parse(chat.calls.at(-1).options.body), { sessionId: chat.session() });
  assert.equal(chat.calls.at(-1).url, "/v1/session/approval/revoke");
});

test("the advanced view warns about automatic changes when a turn fails", async () => {
  const chat = await approvableChat(() => ({ ok: false, status: 503 }));
  chat.card.children[3].emit("click");
  await chat.pending;
  assert.match(chat.elements.conversation.children.at(-1).textContent,
    /update_titles.*godkänts för sessionen/);
});

test("leaving before a handed over session is verified ends its approval", async () => {
  const id = randomUUID();
  const calls = [];
  const fragment = "#" + encodeURIComponent(JSON.stringify({
    token: "secret", sessionId: id, repositoryId: repo, provider: "ollama",
  }));
  const {elements} = setup((url, options) => {
    calls.push({url, options});
    if (url === "/v1/session/approval/revoke") return Promise.resolve(jsonResponse({revoked: true}));
    return new Promise((resolve, reject) => {
      options.signal.addEventListener("abort", () => reject(new Error("aborted")));
    });
  }, fragment);
  elements["new-session"].emit("click");
  const revoked = calls.filter(call => call.url === "/v1/session/approval/revoke");
  assert.deepEqual(revoked.map(call => JSON.parse(call.options.body)), [{sessionId: id}]);
  assert.equal(revoked[0].options.headers.Authorization, "Bearer secret");
});

test("the advanced view names automatic changes reported by a failed turn", async () => {
  const chat = await approvableChat(() => ({ ...jsonResponse({ sessionApproval: true,
    approvals: [{ tool: "reuse_symbol", decision: "approved", bySession: true }] }),
    ok: false, status: 503 }));
  chat.card.children[3].emit("click");
  await chat.pending;
  const warning = chat.elements.conversation.children.at(-1).textContent;
  assert.match(warning, /update_titles, reuse_symbol/);
  assert.doesNotMatch(warning, /kan också ha utförts/);
});

test("the advanced view shows progress and ignores unexpected progress data", async () => {
  let answer;
  let report = { running: true, phase: "model", tool: null, seconds: 3, count: 0, steps: [] };
  const calls = [];
  const { elements, intervals } = setup((url, options) => {
    calls.push({ url, options });
    if (url.startsWith("/v1/chat/progress?")) return Promise.resolve(jsonResponse(report));
    return new Promise(resolve => { answer = resolve; });
  });
  elements.message.value = "visa";
  const pending = elements["chat-form"].emit("submit");
  const [poll] = intervals.values();
  await poll();
  assert.equal(elements["chat-progress"].textContent, "Steg 1: väntar på modellen (3 s).");
  assert.equal(calls.at(-1).options.headers.Authorization, "Bearer secret");
  report = { running: true, phase: "tool", tool: "<img>", seconds: 3, count: 1,
    steps: [{ tool: "<script>" }] };
  await poll();
  assert.equal(elements["chat-progress"].textContent, "");
  report = { running: true, phase: null, tool: null, seconds: 0, count: 0, steps: [] };
  await poll();
  assert.equal(elements["chat-progress"].textContent, "Förbereder svaret …");
  report = { running: true, phase: null, tool: null, seconds: 0, count: 22,
    steps: [{ tool: "find_models" }, { tool: "update_titles", failed: true }] };
  await poll();
  assert.equal(elements["chat-progress"].textContent,
    "Anrop: …, find_models, update_titles (misslyckades).");
  const draft = elements["chat-draft"];
  report = { running: true, phase: "model", tool: null, seconds: 2, count: 0, steps: [],
    thinking: true };
  await poll();
  assert.equal(elements["chat-progress"].textContent, "Steg 1: modellen tänker (2 s).");
  assert.equal(draft.hidden, true);
  report = { running: true, phase: "model", tool: null, seconds: 3, count: 0, steps: [],
    draft: "<b>Det finns" };
  await poll();
  assert.equal(elements["chat-progress"].textContent, "Steg 1: skriver svaret (3 s).");
  assert.deepEqual([draft.hidden, draft.textContent], [false, "<b>Det finns"]);
  for (const unusable of [7, "x".repeat(40001)]) {
    report = { ...report, draft: unusable };
    await poll();
    assert.deepEqual([draft.hidden, draft.textContent], [true, ""]);
  }
  report = { ...report, draft: "Det finns två" };
  await poll();
  const session = JSON.parse(calls[0].options.body).sessionId;
  answer(jsonResponse({ sessionId: session, reply: "Klart" }));
  await pending;
  assert.equal(elements["chat-progress"].textContent, "");
  assert.deepEqual([draft.hidden, draft.textContent], [true, ""]);
  assert.equal(intervals.size, 0);
});
