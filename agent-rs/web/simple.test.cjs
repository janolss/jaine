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
    this.hidden = false;
    this.checked = false;
    this.files = [];
    this.dataset = {};
    this.style = {};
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
  removeAttribute(name) { if (this.attributes) delete this.attributes[name]; }
  getBoundingClientRect() { return { left: 80, top: 400, bottom: 430, width: 30 }; }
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

function harness(modelReplies, extraReplies = {}, search = "") {
  const html = fs.readFileSync(path.join(__dirname, "simple.html"), "utf8");
  const ids = [...html.matchAll(/\bid="([^"]+)"/g)].map(match => match[1]);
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
      createElementNS: () => new Element(),
      createTextNode: text => ({ textContent: text, nodeText: true }),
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
    location: { hash: "#agent-token", pathname: "/simple/", search },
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
      if (reply === undefined) {
        const queue = replies[url];
        if (!queue?.length) throw new Error(`Unexpected request: ${url}`);
        reply = await queue.shift();
      }
      const ok = !reply.error && !(typeof reply.status === "number" && reply.status >= 400);
      return { ok, status: reply.status || (ok ? 200 : 500), json: async () => reply };
    },
  };
  vm.createContext(context);
  vm.runInContext(fs.readFileSync(path.join(__dirname, "feedback.js"), "utf8"), context);
  vm.runInContext(fs.readFileSync(path.join(__dirname, "simple.js"), "utf8"), context);
  return { elements, calls, context, timers, windowHandlers, intervals,
    dynamicElements,
    ready: new Promise(resolve => setImmediate(resolve)) };
}

test("write and delete access is off until the user selects it", () => {
  const html = fs.readFileSync(path.join(__dirname, "simple.html"), "utf8");
  const [writes] = html.match(/<input[^>]*id="writes"[^>]*>/);
  assert.doesNotMatch(writes, /\schecked\b/);
});

test("projects open the agent-driven IMS view", async () => {
  const project = { id: "p", definition: { name: "Projekt" } };
  const h = harness([], { "/v1/project-pages?limit=100": [{ projects: [project], nextCursor: null }] });
  await h.ready;
  await vm.runInNewContext(`openProject({ id: "p" })`, h.context);
  assert.equal(h.context.location.href, "/simple/ims-run?projectId=p#agent-token");
});

test("creating a project opens the IMS view", async () => {
  const project = { id: "new-project", definition: { name: "Verksamhet" } };
  const h = harness([], {
    "/v1/project-pages?limit=100": [
      { projects: [], nextCursor: null },
      { projects: [project], nextCursor: null }
    ],
    "/v1/projects": [project]
  });
  await h.ready;
  h.elements["project-name"].value = "Verksamhet";
  await h.elements["project-create-form"].emit("submit");
  assert.equal(h.context.location.href, "/simple/ims-run?projectId=new-project#agent-token");
});

test("a reply with lists and bold is shown as lists, and nothing it writes becomes markup", async () => {
  const { elements, ready } = harness([{ models: [{
    id: "fixture-model-id", name: "Fixture Model", metadata: { billing: { multiplier: 1.5 } }
  }] }], {
    "/v1/chat": [{ reply: "Det finns två:\n- **Roll** <b>x</b>\n- `Aktivitet`\n\nKlart.", error: null }]
  });
  await ready;
  elements["base-url"].value = "https://example.test/mt-backend";
  elements["api-key"].value = "test-key";
  await elements.login.emit("click");
  await elements.connect.emit("click");
  elements.repository.value = elements.repository.children[1].value;
  elements.repository.emit("change");
  await elements.start.emit("click");
  elements.message.value = "Lista";
  await elements["chat-form"].emit("submit");
  const body = elements.conversation.children[1].children[1];
  assert.equal(body.className, "rich");
  assert.equal(body.children.length, 3);
  const list = body.children[1];
  assert.equal(list.children.length, 2);
  assert.equal(list.children[0].children[0].textContent, "Roll");
  assert.equal(list.children[0].children[1].textContent, " <b>x</b>");
  assert.equal(list.children[1].children[0].textContent, "Aktivitet");
});

test("a table in a reply is shown as a table, and only web addresses in it become links", async () => {
  const { elements, ready } = harness([{ models: [{
    id: "fixture-model-id", name: "Fixture Model", metadata: { billing: { multiplier: 1.5 } }
  }] }], {
    "/v1/chat": [{ reply: "Två:\n\n| Namn | Länk |\n| --- | --- |\n| A \\| B | [öppna](https://x/a) |\n" +
      "| <i>C</i> | [öppna](javascript:alert) |", error: null }]
  });
  await ready;
  elements["base-url"].value = "https://example.test/mt-backend";
  elements["api-key"].value = "test-key";
  await elements.login.emit("click");
  await elements.connect.emit("click");
  elements.repository.value = elements.repository.children[1].value;
  elements.repository.emit("change");
  await elements.start.emit("click");
  elements.message.value = "Lista";
  await elements["chat-form"].emit("submit");
  const body = elements.conversation.children[1].children[1];
  const [, wrap] = body.children;
  assert.equal(wrap.className, "table-wrap");
  const [head, rows] = wrap.children[0].children;
  assert.equal(head.children[0].children.length, 2);
  assert.equal(rows.children.length, 2);
  assert.equal(rows.children[0].children[0].children[0].textContent, "A | B");
  const link = rows.children[0].children[1].children[0];
  assert.equal(link.href, "https://x/a");
  assert.equal(link.rel, "noopener noreferrer");
  assert.equal(rows.children[1].children[0].children[0].textContent, "<i>C</i>");
  assert.equal(rows.children[1].children[1].children[0].textContent, "[öppna](javascript:alert)");
});

test("a mermaid block is kept whole, with its source there until it is drawn", async () => {
  const { elements, ready } = harness([{ models: [{
    id: "fixture-model-id", name: "Fixture Model", metadata: { billing: { multiplier: 1.5 } }
  }] }], {
    "/v1/chat": [{ reply: "Så här:\n\n```mermaid\nflowchart TD\n- not a list\n```\nKlart.", error: null }]
  });
  await ready;
  elements["base-url"].value = "https://example.test/mt-backend";
  elements["api-key"].value = "test-key";
  await elements.login.emit("click");
  await elements.connect.emit("click");
  elements.repository.value = elements.repository.children[1].value;
  elements.repository.emit("change");
  await elements.start.emit("click");
  elements.message.value = "Rita";
  await elements["chat-form"].emit("submit");
  const body = elements.conversation.children[1].children[1];
  assert.equal(body.children.length, 3);
  const block = body.children[1];
  assert.equal(block.className, "diagram");
  assert.equal(block.children[3].children[0].textContent, "flowchart TD\n- not a list");
});

test("only a flowchart drawn downwards can be turned sideways", async () => {
  const { context, ready } = harness([]);
  await ready;
  const { sideways } = context;
  assert.equal(sideways("flowchart TD\n  A --> B"), "flowchart LR\n  A --> B");
  assert.equal(sideways("%% träd\ngraph TB; A --> B"), "%% träd\ngraph LR; A --> B");
  assert.equal(sideways("graph\n  A --> B"), "graph LR\n  A --> B");
  assert.equal(sideways("flowchart TD\n subgraph S\n  direction TB\n end"),
    "flowchart LR\n subgraph S\n  direction TB\n end");
  for (const other of ["flowchart LR\n A --> B", "graph BT\n A --> B", "sequenceDiagram\n A->>B: graph",
    "mindmap\n  root"]) assert.equal(sideways(other), null, other);
});

test("a long answer is read from the question, past an approval notice", async () => {
  const { context, elements, ready } = harness([]);
  await ready;
  const scrolled = [];
  const create = context.document.createElement;
  context.document.createElement = tag => {
    const element = create(tag);
    element.scrollIntoView = () => scrolled.push(element);
    element.closest = () => ({ clientHeight: 400 });
    element.offsetHeight = 900;
    return element;
  };
  context.showMessage("Du", "Ändra");
  context.showMessage("Bekräftelser", "create_model: godkänt");
  scrolled.length = 0;
  assert.equal(context.showMessage("JAIne", "Klart."), true);
  context.showMessage("Bekräftelser", "create_model: godkänt", false);
  assert.deepEqual(scrolled, [elements.conversation.children[0]]);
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

test("an unlock card names the repository and shows no ids", async () => {
  const id = "cccccccc-cccc-4ccc-8ccc-cccccccccc10";
  const repo = "repo";
  const { elements } = await localChat({
    "/v1/chat": [{ sessionId: "session", reply: "", error: null, approval: { id, tool: "lock_write_repository",
      arguments: { repositoryId: repo }, destructive: true, sessionApprovable: true, expiresInSeconds: 600 } }],
    [`/v1/approvals/${id}`]: [{ reply: "Klart", error: null }],
  });
  const pending = elements["chat-form"].emit("submit");
  await settled();
  const [card] = cards(elements);
  assert.match(card.children[1].textContent, /^Låsa upp repot "Testrepo" för skrivning\./);
  assert.ok(!card.children.some(item => item.tagName === "PRE" || /[0-9a-f]{8}-[0-9a-f]{4}/.test(item.textContent || "")));
  card.children.at(-1).emit("click");
  await pending;
});

test("a card names what the call points at and shows no ids", async () => {
  const id = "cccccccc-cccc-4ccc-8ccc-cccccccccc11";
  const symbol = "dddddddd-dddd-4ddd-8ddd-dddddddddd01";
  const unknown = "dddddddd-dddd-4ddd-8ddd-dddddddddd02";
  const { elements } = await localChat({
    "/v1/chat": [{ sessionId: "session", reply: "", error: null, approval: { id, tool: "delete_symbol",
      arguments: { repositoryId: "repo", symbolIds: [symbol], note: "städa", other: unknown },
      names: { [symbol]: "Kundtjänst" }, destructive: true, sessionApprovable: false, expiresInSeconds: 600 } }],
    [`/v1/approvals/${id}`]: [{ reply: "Klart", error: null }],
  });
  const pending = elements["chat-form"].emit("submit");
  await settled();
  const [card] = cards(elements);
  assert.match(card.children[1].textContent, /^Ta bort symboler: "Kundtjänst" i repot "Testrepo"\./);
  const text = card.children.map(item => item.textContent || "").join(" ");
  assert.ok(!/[0-9a-f]{8}-[0-9a-f]{4}-/.test(text), text);
  assert.match(text, /städa/);
  card.children.at(-1).emit("click");
  await pending;
});

test("a merge card tells which object stays, which is replaced, their types, languages and use", async () => {
  const id = "cccccccc-cccc-4ccc-8ccc-cccccccccc12";
  const keep = "dddddddd-dddd-4ddd-8ddd-dddddddddd11";
  const drop = "dddddddd-dddd-4ddd-8ddd-dddddddddd12";
  const { elements } = await localChat({
    "/v1/chat": [{ sessionId: "session", reply: "", error: null, approval: { id, tool: "merge_duplicate_objects",
      arguments: { repositoryId: "repo", keepSymbolId: keep, duplicateSymbolIds: [drop] },
      names: {
        [keep]: { title: "Grant Thornton", type: "role", titles: { Svenska: "Grant Thornton", English: "Grant Thornton" }, models: 4, modelsComplete: true },
        [drop]: { title: "Grant Thornton Payroll Service", type: "role", titles: { Svenska: "Grant Thornton Payroll Service", English: "GT Payroll" }, models: 1 },
      }, destructive: false, sessionApprovable: false, expiresInSeconds: 600 } }],
    [`/v1/approvals/${id}`]: [{ reply: "Klart", error: null }],
  });
  const pending = elements["chat-form"].emit("submit");
  await settled();
  const [card] = cards(elements);
  const lines = card.children.filter(item => item.className === "approval-line").map(item => item.textContent);
  assert.deepEqual(lines, [
    "Behåll: Grant Thornton (roll) — Svenska: Grant Thornton, English: Grant Thornton — används i 4 modeller",
    "Ersätt: Grant Thornton Payroll Service (roll) — Svenska: Grant Thornton Payroll Service, English: GT Payroll — används i 1 modell",
  ]);
  assert.ok(!card.children.some(item => item.tagName === "PRE"));
  card.children.at(-1).emit("click");
  await pending;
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
  cards(elements)[0].children[3].emit("click");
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
  const [, summary, approve, all, deny] = cards(elements)[0].children;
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
  cards(elements)[0].children[3].emit("click");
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
    cards(elements)[0].children[3].emit("click");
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
  cards(elements)[0].children[3].emit("click");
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

test("progress is shown on the status line while the answer runs and cleared when it ends", async () => {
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
  const line = elements["chat-status"];
  const pending = elements["chat-form"].emit("submit");
  await settled();
  assert.equal(line.textContent, "JAIne arbetar …");
  const [poll] = intervals.values();
  await poll();
  assert.equal(line.textContent, "Förbereder svaret …");
  await poll();
  assert.equal(line.textContent, "Väntar på modellen (8 s). Anrop: search_symbols.");
  await poll();
  assert.equal(line.textContent, "Kör update_titles (1 s). Anrop: …, search_symbols (misslyckades).");
  // A failed poll changes nothing.
  await poll();
  assert.match(line.textContent, /Kör update_titles/);
  // No card for the answer until there is something to show.
  assert.equal(elements["chat-draft"].hidden, true);
  answer({ reply: "Klart", error: null });
  await pending;
  assert.equal(line.textContent, "");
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
  // The conversation follows the newest words, unless the reader has scrolled up.
  const chat = { scrollHeight: 500, clientHeight: 100, scrollTop: 400 };
  draft.closest = selector => (selector === ".chat" ? chat : null);
  const pending = elements["chat-form"].emit("submit");
  await settled();
  const [poll] = intervals.values();
  await poll();
  assert.equal(elements["chat-status"].textContent, "Modellen tänker (4 s).");
  assert.equal(draft.hidden, true);
  await poll();
  assert.equal(elements["chat-status"].textContent, "Skriver svaret (4 s).");
  assert.deepEqual([draft.hidden, draft.textContent], [false, "<b>Det finns"]);
  assert.equal(chat.scrollTop, 500);
  Object.assign(chat, { scrollHeight: 600, scrollTop: 40 });
  await poll();
  assert.equal(draft.textContent, "<b>Det finns två");
  assert.equal(chat.scrollTop, 40);
  Object.assign(chat, { scrollTop: 500 });
  await poll();
  assert.equal(chat.scrollTop, 600);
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

test("the conversation stays at its end when its box gets lower, unless the reader scrolled up", () => {
  const source = fs.readFileSync(path.join(__dirname, "simple.js"), "utf8");
  const code = source.match(/^function followChat\(.*?^}\n/ms)[0];
  let resized;
  const context = { ResizeObserver: class {
    constructor(callback) { resized = callback; }
    observe() {}
  } };
  vm.runInNewContext(code, context);
  const chat = { scrollHeight: 500, clientHeight: 100, scrollTop: 400 };
  context.followChat(chat);
  chat.clientHeight = 40;
  resized();
  assert.equal(chat.scrollTop, 500);
  Object.assign(chat, { scrollTop: 100, clientHeight: 30 });
  resized();
  assert.equal(chat.scrollTop, 100);
});

test("the chat copies the source Markdown and shows local times and answer-specific usage", async () => {
  const reply = "**Hej**\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\n```\nx\n```";
  const createdAt = new Date(2026, 11, 15, 23, 4, 17).getTime();
  const stats = { provider: "local", model: "m", usedTokens: 74, windowTokens: 258,
    modelCalls: 2, toolCalls: 1, estimated: true, usage: { outputTokens: 40, decodeNs: 500000000, finishReason: "length" } };
  const { elements, context, windowHandlers } = await localChat({ "/v1/chat": [{ reply, createdAt, stats }] });
  let copied;
  context.navigator = { clipboard: { writeText: async text => { copied = text; } } };
  await elements["chat-form"].emit("submit");
  const [user, answer] = elements.conversation.children;
  assert.equal(user.children[2].children.length, 1);
  assert.match(user.children[2].children[0].textContent, /^\d\d:\d\d$/);
  const [copy, info, time] = answer.children[2].children;
  assert.equal(time.textContent, "23:04");
  assert.match(time.title, /23:04:17/);
  await copy.click();
  assert.equal(copied, reply);
  const meter = elements["context-meter"];
  assert.match(meter.getAttribute("aria-label"), /≈ 29 % använt \(71 % kvar\)/);
  meter.click();
  const popup = elements["chat-metrics"];
  assert.equal(popup.children[0].textContent, "Kontextfönster");
  info.click();
  assert.equal(popup.children[0].textContent, "Svarsstatistik");
  assert.ok(popup.children.some(row => row.children[1]?.textContent === "80 tok/s"));
  assert.ok(popup.children.some(row => row.className === "metric-warning"));
  windowHandlers.keydown({ key: "Escape" });
  assert.equal(popup.hidden, true);
  assert.equal(info.getAttribute("aria-expanded"), "false");
  await elements["new-chat"].click();
  assert.equal(meter.dataset.level, "unknown");
});

test("context thresholds, unknown limits and missing provider metrics", async () => {
  const { context, elements } = harness([]);
  for (const [usedTokens, level] of [[0,"normal"],[69,"normal"],[70,"medium"],[90,"high"],[null,"unknown"]]) {
    context.updateContext({ usedTokens, windowTokens: 100 });
    assert.equal(elements["context-meter"].dataset.level, level);
  }
  context.updateContext({ usedTokens: 42 });
  assert.match(elements["context-meter"].getAttribute("aria-label"), /Maxstorlek saknas/);
  const rows = context.answerMetrics({ provider: "copilot", model: "m", usage: {
    cacheWriteTokens: 0, cost: 0.00005, nanoAiu: 2_500_000_000, outputTokens: 100, decodeNs: 0, inputTokens: null,
  } });
  assert.ok(rows.some(([key, value]) => key === "Skrivna till cache" && value === "0"));
  assert.ok(rows.some(([key, value]) => key === "Modellfaktor (Copilot)" && value === "0,00005"));
  assert.ok(rows.some(([key, value]) => key === "AI-credits (Copilot)" && value === "2,5"));
  assert.ok(!rows.some(([key]) => ["Tokens in", "Genereringshastighet"].includes(key)));
});

test("old messages have no invented time, notices have no controls and denied clipboard access is reported", async () => {
  const { context, elements } = harness([]);
  context.showMessage("JAIne", "Gammalt svar");
  context.showMessage("Bekräftelser", "Godkänt");
  const [answer, notice] = elements.conversation.children;
  assert.equal(notice.children.length, 2);
  assert.equal(answer.children[2].children.length, 2);
  const [copy, info] = answer.children[2].children;
  info.click();
  assert.match(elements["chat-metrics"].children[1].children[0].textContent, /Ingen statistik/);
  await copy.click();
  assert.match(elements["app-feedback-text"].textContent, /Kunde inte kopiera/);
});

test("JAIne web and tray use in-page controls instead of blocking browser dialogs", () => {
  const forbidden = /(?:\b(?:alert|confirm|prompt)|\[\s*["'`](?:alert|confirm|prompt)["'`]\s*\])\s*(?:\?\.)?\s*\(/;
  for (const root of [__dirname, path.resolve(__dirname, "../../tray/ui")]) {
    for (const file of fs.readdirSync(root, { recursive: true })) {
      if (!/\.(?:m?js|html|tsx?)$/.test(file)) continue;
      const source = fs.readFileSync(path.join(root, file), "utf8");
      const match = forbidden.exec(source);
      if (match) assert.fail(`${file}:${source.slice(0, match.index).split("\n").length} uses a blocking dialog. Use inline feedback or explicit page actions.`);
    }
  }
});

test("JSON in an answer is shown as written in a block, also next to a list", async () => {
  const { context, ready } = harness([]);
  await ready;
  const json = "{\n  \"processes\": [\n    {\"id\": \"a\", \"note\": \"**inte fet** och `inte kod`\"}\n  ]\n}";
  const body = context.document.createElement("div");
  context.renderText(body, `- Registret:\n${json}\nKlart.`);
  const block = body.children.find(child => child.children?.[0]?.textContent === json);
  assert.ok(block, "the JSON is one block, as written");
  assert.equal(JSON.parse(block.children[0].textContent).processes[0].note, "**inte fet** och `inte kod`");
  const prose = context.document.createElement("div");
  context.renderText(prose, "- punkt\n[1] och [två] är text");
  assert.ok(prose.children.some(child => child.children?.[0]?.nodeText && child.children[0].textContent.startsWith("[1] och")),
    "brackets in text stay text");
});
