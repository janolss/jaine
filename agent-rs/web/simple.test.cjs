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

function harness(modelReplies) {
  const ids = ["login", "login-status", "base-url", "api-key", "writes", "connect",
    "connect-status", "repository", "model", "start", "session-status", "message",
    "send", "chat-form", "chat-status", "conversation", "models-status", "retry-models",
    "model-details", "model-details-container"];
  const elements = Object.fromEntries(ids.map(id => [id, new Element()]));
  const calls = [];
  const replies = {
    "/simple/login": [{ status: "pending" }, { status: "ready" }],
    "/simple/models": modelReplies,
    "/simple/connect": [{ status: "starting" }],
    "/health": [{ modelm8ProcessConnected: true }],
    "/simple/repositories": [{ repositories: [{ id: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", name: "Testrepo" }] }],
    "/v1/copilot/sessions": [{ sessionId: "session" }],
    "/v1/chat": [{ reply: "Klart", error: null }],
  };
  const context = {
    document: { getElementById: id => elements[id], createElement: () => new Element() },
    location: { hash: "#agent-token", pathname: "/simple/" },
    history: { replaceState() {} },
    Option: class { constructor(text, value) { this.textContent = text; this.value = value; } },
    setTimeout: resolve => resolve(),
    fetch: async (url, options) => {
      calls.push({ url, options });
      const reply = replies[url].shift();
      return { ok: !reply.error, json: async () => reply };
    },
  };
  vm.runInNewContext(fs.readFileSync(path.join(__dirname, "simple.js"), "utf8"), context);
  return { elements, calls };
}

test("login, select an available model and repo, and chat", async () => {
  const { elements, calls } = harness([{ models: [{
    id: "fixture-model-id", name: "Fixture Model", metadata: { billing: { multiplier: 1.5 } }
  }] }]);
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
  const session = JSON.parse(calls.find(call => call.url === "/v1/copilot/sessions").options.body);
  assert.equal(session.model, "fixture-model-id");
  assert.equal(chat.context.repositoryId, elements.repository.value);
  assert.equal(chat.expectedProvider, "copilot-2c8-grounded");
  assert.ok(calls.every(call => call.options.headers.Authorization === "Bearer agent-token"));
});

test("model fetch failure and empty list keep chat disabled and permit retry", async () => {
  const { elements } = harness([
    { error: "Modellerna kunde inte hämtas" },
    { models: [] },
    { models: [{ id: "retry-id", name: "Retry Model", metadata: {} }] },
  ]);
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
  const { elements } = harness([{ models: [
    { id: "first", name: "First", metadata: first },
    { id: "second", name: "Second", metadata: second }
  ] }]);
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
