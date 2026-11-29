const test = require("node:test");
const assert = require("node:assert/strict");
const vm = require("node:vm");
const fs = require("node:fs");
const path = require("node:path");

class Element {
  constructor() {
    this.handlers = {};
    this.value = "";
    this.textContent = "";
    this.disabled = false;
    this.checked = false;
    this.children = [];
    this.selectedOptions = [{ textContent: "Testrepo" }];
  }
  addEventListener(event, handler) { this.handlers[event] = handler; }
  emit(event) { return this.handlers[event]({ preventDefault() {} }); }
  append(...items) { this.children.push(...items); }
  replaceChildren(...items) { this.children = items; }
  add(item) { this.children.push(item); }
  scrollIntoView() {}
  focus() {}
}

function harness(modelReplies, extraReplies = {}) {
  const ids = ["provider", "login", "login-status", "base-url", "api-key", "writes", "connect",
    "connect-status", "repository", "model", "start", "session-status", "message",
    "send", "chat-form", "chat-status", "conversation", "models-status", "retry-models",
    "model-details", "model-details-container", "open-workspace"];
  const elements = Object.fromEntries(ids.map(id => [id, new Element()]));
  const calls = [];
  const replies = {
    "/v1/providers": [{ providers: [{id: "copilot-2c8-grounded", enabled: true, requiresLogin: true}] }],
    "/v1/providers/copilot-2c8-grounded/login": [{ status: "not_started" }, { status: "pending" }, { status: "ready" }],
    "/v1/providers/copilot-2c8-grounded/models": modelReplies,
    "/simple/connect": [{ status: "starting" }],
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
  const context = {
    document: { getElementById: id => elements[id], createElement: () => new Element() },
    location: { hash: "#agent-token", pathname: "/simple/" },
    history: { replaceState() {} },
    Option: class { constructor(text, value) { this.textContent = text; this.value = value; } },
    setTimeout: resolve => resolve(),
    fetch: async (url, options) => {
      calls.push({ url, options });
      const reply = await replies[url].shift();
      return { ok: !reply.error, json: async () => reply };
    },
  };
  vm.runInNewContext(fs.readFileSync(path.join(__dirname, "simple.js"), "utf8"), context);
  return { elements, calls, context, ready: new Promise(resolve => setImmediate(resolve)) };
}

test("write and delete access is off until the user selects it", () => {
  const html = fs.readFileSync(path.join(__dirname, "simple.html"), "utf8");
  const [writes] = html.match(/<input[^>]*id="writes"[^>]*>/);
  assert.doesNotMatch(writes, /\schecked\b/);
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

test("workspace handoff keeps the active provider and session in the local fragment", async () => {
  const { elements, context, ready } = harness([], {
    "/v1/providers": [{ providers: [{id: "ollama", enabled: true, requiresLogin: false}] }],
    "/v1/providers/ollama/models": [{ models: [{ id: "local", name: "Local", metadata: {} }] }],
    "/v1/sessions": [{ sessionId: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", provider: "ollama", model: "local" }],
  });
  await ready;
  elements.repository.value = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
  elements.repository.emit("change");
  await elements.start.emit("click");
  assert.equal(elements["open-workspace"].disabled, false);
  elements["open-workspace"].emit("click");
  assert.ok(context.location.href.startsWith("/ui/#"));
  const handoff = JSON.parse(decodeURIComponent(context.location.href.split("#")[1]));
  assert.deepEqual(handoff, {
    token: "agent-token", sessionId: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
    repositoryId: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb", provider: "ollama",
  });
  elements.repository.emit("change");
  assert.equal(elements["open-workspace"].disabled, true);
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
  assert.equal(elements.writes.disabled, true);
  assert.equal(elements.connect.disabled, true);
  assert.match(elements["connect-status"].textContent, /tillåtna/);
  assert.equal(calls.filter(call => call.url === "/simple/connect").length, 0);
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
  const { elements, context, ready } = harness([], {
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
  assert.equal(elements["open-workspace"].disabled, true);
  elements["open-workspace"].emit("click");
  assert.equal(context.location.href, undefined);
  elements.repository.value = "second";
  elements.repository.emit("change");
  release({ reply: "Gammalt svar", error: null });
  await pending;
  assert.equal(elements.conversation.children.length, 0);
  assert.equal(elements.send.disabled, true);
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
