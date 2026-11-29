const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const { join } = require("node:path");
const test = require("node:test");
const vm = require("node:vm");
const { randomUUID } = require("node:crypto");

const source = readFileSync(join(__dirname, "app.js"), "utf8");
const repo = "12345678-1234-1234-1234-123456789abc";

class Element {
  constructor() {
    this.value = "";
    this.textContent = "";
    this.disabled = false;
    this.children = [];
    this.handlers = {};
  }
  addEventListener(name, callback) { this.handlers[name] = callback; }
  appendChild(element) { this.children.push(element); }
  replaceChildren() { this.children = []; }
  emit(name) { return this.handlers[name]({ preventDefault() {} }); }
}

function setup(fetch) {
  const elements = Object.fromEntries(
    ["token", "repository", "message", "chat-form", "send", "conversation", "status", "new-session",
      "load-models", "models", "select-model", "current-model", "model-status", "new-copilot"]
      .concat(["load-sessions", "sessions", "more-sessions", "view-history", "history-status", "history", "history-id"])
      .concat(["load-projects", "projects", "more-projects", "select-project", "current-project", "project-status"])
      .concat(["load-artifacts", "artifacts", "more-artifacts", "view-artifact", "artifact-status", "artifact-content"])
      .map(id => [id, new Element()])
  );
  const window = new Element();
  const context = {
    document: {
      getElementById: id => elements[id],
      createElement: () => new Element(),
    },
    location: { protocol: "http:", hostname: "127.0.0.1" },
    crypto: { randomUUID },
    window,
    TextDecoder,
    TextEncoder,
    AbortController,
    fetch,
  };
  vm.runInNewContext(source, context);
  elements.token.value = "secret";
  elements.repository.value = repo;
  return { elements, context };
}

function jsonResponse(body) {
  const bytes = new TextEncoder().encode(JSON.stringify(body));
  let delivered = false;
  return {
    ok: true,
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

test("Copilot opt-in starts a fresh separate session before sending", async () => {
  const requests = [];
  const id = randomUUID();
  const { elements } = setup(async (url, options) => {
    requests.push({ url, body: JSON.parse(options.body) });
    if (url === "/v1/copilot/sessions") return jsonResponse({ sessionId: id, provider: "copilot-chat-only", model: "synthetic" });
    return jsonResponse({ sessionId: id, reply: "synthetic answer", error: null });
  });
  elements["artifact-content"].textContent = "old project content";
  await elements["new-copilot"].emit("click");
  assert.equal(requests[0].url, "/v1/copilot/sessions");
  assert.deepEqual(requests[0].body, { repositoryId: repo });
  assert.equal(elements["load-models"].disabled, true);
  assert.equal(elements["load-projects"].disabled, true);
  assert.equal(elements["load-artifacts"].disabled, true);
  assert.equal(elements["artifact-content"].textContent, "");
  elements.message.value = "new prompt";
  await elements["chat-form"].emit("submit");
  assert.equal(requests[1].url, "/v1/chat");
  assert.equal(requests[1].body.sessionId, id);
  assert.equal(elements.conversation.children[1].textContent, "JAIne: synthetic answer");
  assert.equal(elements["load-projects"].disabled, true);
  assert.equal(elements["load-artifacts"].disabled, true);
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

test("context changes discard pending responses and start a different session", async () => {
  const requests = [];
  let resolveFirst;
  const { elements } = setup((url, options) => {
    const body = JSON.parse(options.body);
    requests.push({ body, signal: options.signal });
    if (requests.length === 1) return new Promise(resolve => { resolveFirst = resolve; });
    return Promise.resolve(jsonResponse({ sessionId: body.sessionId, reply: "new", error: null }));
  });
  elements.message.value = "old";
  const first = elements["chat-form"].emit("submit");
  elements.repository.value = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
  elements.repository.emit("input");
  assert.equal(requests[0].signal.aborted, true);
  elements.message.value = "new";
  await elements["chat-form"].emit("submit");
  resolveFirst(jsonResponse({ sessionId: requests[0].body.sessionId, reply: "old response", error: null }));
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

test("model selection uses the agent and reads back after an uncertain outcome", async () => {
  let session;
  const requests = [];
  const { elements } = setup(async (url, options) => {
    requests.push({ url, options });
    if (url === "/v1/chat") {
      session = JSON.parse(options.body).sessionId;
      return jsonResponse({ sessionId: session, reply: "Svar", error: null });
    }
    if (url === "/v1/providers") {
      return jsonResponse({ providers: [{ id: "ollama", status: "reachable", models: ["<script>bad</script>", "test-model"] }] });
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
    if (url === "/v1/providers") return new Promise(resolve => { resolveProviders = resolve; });
    staleRequests++;
    throw new Error("unexpected request");
  });
  elements.message.value = "Hej";
  await elements["chat-form"].emit("submit");
  const loading = elements["load-models"].emit("click");
  elements.repository.value = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
  elements.repository.emit("input");
  resolveProviders(jsonResponse({ providers: [{ id: "ollama", status: "reachable", models: ["old-model"] }] }));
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
    if (url.startsWith("/v1/session/repository-history?")) {
      return jsonResponse({ repositoryId: repo, sessionId: id, turns: [{ role: "assistant", content: "<img onerror=alert(1)>" }] });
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
    return jsonResponse({ repositoryId: repo, sessionId: id, turns: [{ role: "user", content: "tidigare" }] });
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
  resolveHistory(jsonResponse({ repositoryId: repo, sessionId: "session", turns: [{ role: "user", content: "old" }] }));
  await loading;
  assert.equal(requests, 2);
  assert.equal(elements.history.children.length, 0);
  assert.equal(elements["history-id"].disabled, false);
});

test("history rejects mismatched identity and oversized turns", async () => {
  let response = { repositoryId: "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb", sessionId: "session", turns: [] };
  const { elements } = setup(async () => jsonResponse(response));
  elements.repository.emit("input");
  elements["history-id"].value = "session";
  await elements["view-history"].emit("click");
  assert.match(elements["history-status"].textContent, /kunde inte hämtas/i);
  response = { repositoryId: repo, sessionId: "session", turns: [{ role: "user", content: "x".repeat(6001) }] };
  await elements["view-history"].emit("click");
  assert.match(elements["history-status"].textContent, /kunde inte hämtas/i);
  assert.equal(elements.history.children.length, 0);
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

test("artifact reader limits displayed text to 4096 UTF-8 bytes", async () => {
  const projectId = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
  const revision = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
  let session;
  let text = "😀".repeat(1024);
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
