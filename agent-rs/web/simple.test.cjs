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

test("login, select repo and chat without entering UUIDs", async () => {
  const ids = ["login", "login-status", "base-url", "api-key", "writes", "connect",
    "connect-status", "repository", "model", "start", "session-status", "message",
    "send", "chat-form", "chat-status", "conversation"];
  const elements = Object.fromEntries(ids.map(id => [id, new Element()]));
  const calls = [];
  const replies = {
    "/simple/login": [{ status: "pending" }, { status: "ready" }],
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
      return { ok: true, json: async () => replies[url].shift() };
    },
  };
  vm.runInNewContext(fs.readFileSync(path.join(__dirname, "simple.js"), "utf8"), context);
  elements["base-url"].value = "https://example.test/mt-backend";
  elements["api-key"].value = "test-key";
  elements.writes.checked = true;
  elements.model.value = "gpt-4.1";
  await elements.login.emit("click");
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
  assert.equal(chat.context.repositoryId, elements.repository.value);
  assert.equal(chat.expectedProvider, "copilot-2c8-grounded");
  assert.ok(calls.every(call => call.options.headers.Authorization === "Bearer agent-token"));
});
