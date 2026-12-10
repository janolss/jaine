const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const vm = require("node:vm");
const path = require("node:path");

function harness(responses, search = "?projectId=p&runId=r") {
  const nodes = new Map();
  function node(id) {
    if (!nodes.has(id)) nodes.set(id, {
      hidden: false, disabled: false, textContent: "", value: "", children: [],
      append(...items) { this.children.push(...items); },
      replaceChildren(...items) { this.children = items; },
      setAttribute(name, value) { this.attributes = { ...this.attributes, [name]: value }; },
      addEventListener() {},
      classList: { add(...names) { this.owner.className = `${this.owner.className || ""} ${names.join(" ")}`.trim(); },
        remove(...names) { this.owner.className = (this.owner.className || "").split(/\s+/).filter(n => n && !names.includes(n)).join(" "); } },
      get childElementCount() { return this.children.length; },
    });
    nodes.get(id).classList.owner = nodes.get(id);
    return nodes.get(id);
  }
  const timers = [];
  const calls = [];
  node("app-feedback").hidden = true;
  const context = vm.createContext({
    document: { getElementById: node, createElement: () => node(`dynamic-${nodes.size}`) },
    location: { search, hash: "#secret", pathname: "/simple/ims-run" },
    history: { replaceState() {} },
    crypto: { randomUUID: () => "unique-key" },
    fetch: async (url, options) => {
      calls.push({ url, options });
      // The project info of the left panel is not part of what a test scripts.
      if (String(url).startsWith("/v1/projects/")) return { ok: true, status: 200, json: async () => ({ id: "p", definition: { name: "Projekt P", description: "Bygg ett ledningssystem." } }) };
      const answer = responses.shift();
      assert.ok(answer, `unexpected request: ${url}`);
      return { ok: !answer.status || answer.status < 400, status: answer.status || 200, json: async () => answer.body };
    },
    setTimeout: fn => { timers.push(fn); return timers.length; },
    clearTimeout() {},
    confirm: () => true,
    URLSearchParams,
    TextEncoder,
    Date,
    Math,
  });
  vm.runInContext(fs.readFileSync(path.join(__dirname, "feedback.js"), "utf8"), context);
  vm.runInContext(fs.readFileSync(path.join(__dirname, "ims-run.js"), "utf8"), context);
  return { node, calls, timers, context };
}

const view = (revision, eventSeq, state = "running") => ({
  runId: "r", projectId: "p", revision, eventSeq, state, step: "Söker i källor",
  updatedAt: "2026-12-05", artifacts: [], models: [], pendingDecision: null,
});
const event = (seq, kind) => ({ seq, kind, message: kind, at: "2026-12-05", data: {} });
const response = body => ({ body });
const flush = () => new Promise(resolve => setImmediate(resolve));

test("enabled Codex can be selected for IMS and loads its models with a warning", async () => {
  const h = harness([
    response({ providers: [{ id: "ollama", enabled: true }, { id: "codex", name: "OpenAI Codex", enabled: true }, { id: "copilot-chat-only", enabled: true }] }),
    response({ runs: [] }),
    response({ models: [{ id: "m", name: "Model" }] }),
    response({ models: [{ id: "codex-model", name: "Codex Model" }] }),
  ], "?projectId=p");
  await flush();
  assert.ok(h.node("provider").children.some(option => option.value === "codex"));
  assert.ok(!h.node("provider").children.some(option => option.value === "copilot-chat-only"));
  h.node("provider").value = "codex";
  await h.node("provider").onchange();
  assert.ok(h.calls.some(call => call.url === "/v1/providers/codex/models"));
  assert.equal(h.node("model").disabled, false);
  assert.equal(h.node("model").children[0].value, "codex-model");
  assert.match(h.node("model-status").textContent, /Codex är inte stabil för IMS/);
});

test("disabled Codex is not offered for IMS", async () => {
  const h = harness([
    response({ providers: [{ id: "ollama", enabled: true }, { id: "codex", enabled: false }] }),
    response({ runs: [] }),
    response({ models: [{ id: "m", name: "Model" }] }),
  ], "?projectId=p");
  await flush();
  assert.ok(!h.node("provider").children.some(option => option.value === "codex"));
});

test("old completion is not toasted on reload; new server event is toasted", async () => {
  const h = harness([
    response(view(2, 3, "completed")),
    response({ events: [event(3, "run.completed")], gap: false }),
    response(view(3, 4, "completed")),
    response({ events: [event(4, "run.completed")], gap: false }),
  ]);
  await flush();
  assert.equal(h.node("app-feedback").hidden, true);
  assert.equal(h.node("events").children.length, 1);
  h.timers.shift()();
  await flush();
  assert.equal(h.node("app-feedback").hidden, false);
  assert.match(h.node("app-feedback-text").textContent, /run.completed/);
  assert.equal(h.node("events").children.length, 2);
});

test("completed run shows each open finding as text on reload without replaying toast", async () => {
  const done = { ...event(1, "run.completed"),
    message: "Klart\nKvarstående granskningsfynd:\n- <b>Fel ett</b>\n- Fel två" };
  const h = harness([response(view(2, 1, "completed")), response({ events: [done], gap: false })],
    "?projectId=p&runId=r&ims=run");
  await flush();
  assert.equal(h.node("completion").hidden, false);
  assert.equal(h.node("completion-summary").textContent, "Klart");
  const [heading, list] = h.node("completion-findings").children;
  assert.match(heading.textContent, /Kvarstående/);
  assert.deepEqual(list.children.map(item => item.textContent), ["<b>Fel ett</b>", "Fel två"]);
  assert.equal(h.node("app-feedback").hidden, true);
  assert.equal(h.node("back").href, "/simple/?ims=run#secret");
});

test("command sends revision and decision ID, stale revision displays current snapshot", async () => {
  const waiting = { ...view(7, 7, "waitingForDecision"), pendingDecision: { decisionId: "d", summary: "Granska pilot", repositoryId: "repo" } };
  const h = harness([
    response(waiting),
    response({ events: Array.from({ length: 7 }, (_, index) => event(index + 1, "progress")), gap: false }),
    { status: 409, body: { error: "stale", run: view(8, 8, "running") } },
  ]);
  await flush();
  h.node("approve").onclick();
  await flush();
  const sent = JSON.parse(h.calls.at(-1).options.body);
  assert.equal(sent.expectedRevision, 7);
  assert.equal(sent.decisionId, "d");
  assert.equal(sent.idempotencyKey, "unique-key");
  assert.match(h.node("app-feedback-text").textContent, /ändrats/);
  assert.match(h.node("app-feedback").className, /error/);
});

test("successful command reads the wrapped run and follows a forked run", async () => {
  const checkpoint = { checkpointId: "cp", verified: true };
  const original = { ...view(4, 4, "stopped"), lastCheckpoint: checkpoint };
  const fork = { ...view(1, 1, "queued"), runId: "fork" };
  const h = harness([
    response(original),
    response({ events: Array.from({ length: 4 }, (_, index) => event(index + 1, "progress")), gap: false }),
    response({ run: original, forkedRun: fork, deduplicated: false }),
    response(fork),
    response({ events: [event(1, "fork.created")], gap: false }),
  ]);
  await flush();
  h.node("fork").onclick();
  await flush();
  assert.equal(h.node("state").textContent, "queued");
  assert.ok(h.calls.some(call => call.url === "/v1/ims/runs/fork"));
  const sent = JSON.parse(h.calls.find(call => call.url.endsWith("/commands")).options.body);
  assert.equal(sent.checkpointId, "cp");
});

test("active run shows progress; a new failure gets a red toast without claiming completion", async () => {
  const h = harness([
    response(view(1, 1, "running")),
    response({ events: [event(1, "run.started")], gap: false }),
    response(view(2, 2, "blocked")),
    response({ events: [event(2, "run.failed")], gap: false }),
  ]);
  await flush();
  assert.equal(h.node("progress").hidden, false);
  assert.match(h.node("progress-detail").textContent, /Söker i källor/);
  h.timers.shift()();
  await flush();
  assert.equal(h.node("progress").hidden, true);
  assert.match(h.node("app-feedback").className, /error/);
  assert.equal(h.node("app-feedback").hidden, false);
});

test("blocked run restores current reason and unknown writes without replaying old failure", async () => {
  const blocked = { ...view(4, 4, "blocked"), unresolvedOperations: [
    { summary: "Skriv <pilot>", state: "unknown" },
  ] };
  const failure = { ...event(4, "run.failed"), message: "Skrivningens utfall är okänt" };
  const h = harness([
    response(blocked),
    response({ events: [event(1, "run.failed"), event(2, "resume.requested"), event(3, "progress"), failure], gap: false }),
    response({ run: view(5, 5, "reconciling"), deduplicated: false }),
    response(view(5, 5, "reconciling")),
    response({ events: [event(5, "resume.requested")], gap: false }),
  ]);
  await flush();
  assert.equal(h.node("block-detail").hidden, false);
  assert.match(h.node("block-reason").textContent, /Skrivningens utfall är okänt/);
  assert.equal(h.node("unresolved-operations").children[0].textContent, "Skriv <pilot> · okänt utfall");
  assert.match(h.node("resume-guidance").textContent, /Fortsätt.*stämma av/);
  assert.equal(h.node("resume").disabled, false);
  assert.equal(h.node("app-feedback").hidden, true);
  await h.node("resume").onclick();
  await flush();
  assert.equal(h.node("block-detail").hidden, true);
  assert.equal(h.node("block-reason").textContent, "");
});

test("blocked run does not attribute an old failure after resume", async () => {
  const h = harness([
    response(view(3, 3, "blocked")),
    response({ events: [event(1, "run.failed"), event(2, "resume.requested"), event(3, "progress")], gap: false }),
  ]);
  await flush();
  assert.match(h.node("block-reason").textContent, /orsaken är ännu inte tillgänglig/);
  assert.doesNotMatch(h.node("block-reason").textContent, /run.failed/);
});

test("new run sends the selected provider and model with a picker-bound manifest", async () => {
  const h = harness([
    response({ providers: [{ id: "ollama", enabled: true, name: "Ollama" }] }),
    response({ runs: [] }),
    response({ models: [{ id: "local-model", name: "Local model", metadata: { supportedReasoningEfforts: ["low", "medium", "high"], defaultReasoningEffort: "high" } }] }),
    response({ path: "/chosen", selectionToken: "selection" }),
    response({ manifestId: "manifest-1" }),
    response(view(1, 1)),
    response(view(1, 1)),
    response({ events: [event(1, "run.created")], gap: false }),
    response(view(2, 2, "completed")),
    response({ events: [event(2, "run.completed")], gap: false }),
  ], "?projectId=p");
  await flush();
  h.node("provider").value = "ollama";
  h.node("model").value = "local-model";
  h.node("model").onchange();
  assert.equal(h.node("reasoning-container").hidden, false);
  assert.equal(h.node("reasoning").value, "");
  assert.equal(h.node("reasoning").children[0].textContent, "Modellens standard (high)");
  h.node("reasoning").value = "medium";
  await h.node("pick").onclick();
  assert.equal(h.node("start-explanation").hidden, false);
  assert.equal(h.calls.some(call => call.url === "/v1/ims/runs"), false);
  await h.node("create").onclick();
  const manifest = JSON.parse(h.calls.find(call => call.url === "/v1/ims/source-manifests").options.body);
  assert.equal(manifest.selectionToken, "selection");
  assert.equal(manifest.missionText, undefined);
  assert.equal(manifest.folder, undefined);
  const run = JSON.parse(h.calls.find(call => call.url === "/v1/ims/runs").options.body);
  assert.equal(run.provider, "ollama");
  assert.equal(run.model, "local-model");
  assert.equal(run.reasoningEffort, "medium");
  assert.deepEqual(run.reasoningByPhase, { design: "high", pilot: "medium", build: "low", wrapup: "medium" });
  assert.equal(h.timers.length, 1);
  h.timers.shift()();
  await flush();
  assert.equal(h.node("state").textContent, "completed");
  assert.equal(h.node("app-feedback").hidden, false);
});

test("run list uses server envelope and progress follows structured provider/tool events", async () => {
  const h = harness([
    response(view(1, 1)),
    response({ events: [event(1, "run.created")], gap: false }),
    response(view(1, 2)),
    response({ events: [event(2, "provider.waiting")], gap: false }),
    response(view(1, 3)),
    response({ events: [{ ...event(3, "tool.started"), data: { toolName: "get_methodology" } }], gap: false }),
  ]);
  await flush();
  h.timers.shift()();
  await flush();
  assert.match(h.node("progress-detail").textContent, /väntar på modellen/);
  h.timers.shift()();
  await flush();
  assert.match(h.node("progress-detail").textContent, /senaste verktyg: get_methodology/);
  assert.doesNotMatch(h.node("progress-detail").textContent, /väntar på modellen/);

  const list = harness([
    response({ providers: [{ id: "ollama", enabled: true }] }),
    response({ runs: [{ runId: "previous", step: "Pilot", state: "stopped" }] }),
    response({ models: [{ id: "m", name: "M" }] }),
  ], "?projectId=p&ims=run");
  await flush();
  assert.equal(list.node("previous-runs").children.length, 2);
  assert.match(list.node("previous-runs").children[1].children[0].href, /&ims=run#/);
});

test("reopening a long run pages through its full history without replaying old toasts", async () => {
  const events = Array.from({ length: 220 }, (_, index) => event(index + 1,
    index === 219 ? "run.completed" : "progress"));
  const h = harness([
    response(view(220, 220, "completed")),
    response({ events: events.slice(0, 100), nextAfter: 100, gap: false }),
    response({ events: events.slice(100, 200), nextAfter: 200, gap: false }),
    response({ events: events.slice(200), nextAfter: 220, gap: false }),
  ]);
  await flush();
  assert.equal(h.node("events").children.length, 220);
  assert.equal(h.node("app-feedback").hidden, true);
});

test("decision evidence opens the versioned artifact and renders source text as data", async () => {
  const waiting = {
    ...view(4, 1, "waitingForDecision"),
    artifacts: [{ artifactId: "artifact-1", name: "pilot-design", version: 2 }],
    pendingDecision: { decisionId: "d", title: "Pilot", evidenceRevision: 4,
      evidence: ["artifact-1"], classes: ["create"], repositoryId: "repo", repositoryName: "Testrepo", modelsEmpty: true, modelCount: 0 },
  };
  const h = harness([
    response(waiting),
    response({ repositories: [{ id: "repo", name: "Testrepo" }] }),
    response({ models: 0 }),
    response({ events: [event(1, "decision.requested")], gap: false }),
    response({ artifact: { artifactId: "artifact-1", name: "pilot-design", version: 2 },
      sourceRefs: ["source-1"], content: "<script>inte HTML</script>" }),
  ]);
  await flush();
  assert.match(h.node("decision-policy").textContent, /skapa modeller/);
  assert.match(h.node("decision-policy").textContent, /Testrepo/);
  assert.match(h.node("decision-policy").textContent, /Inga modeller hittades \(dokument ej kontrollerade\)/);
  await h.node("decision-detail").children[1].onclick();
  assert.equal(h.node("artifact-detail").children[2].textContent, "<script>inte HTML</script>");
  assert.match(h.node("artifact-detail").children[1].textContent, /okänd källa/);
  assert.equal(h.node("debug-card").open, true, "opening an artifact unfolds the troubleshooting section");
});

test("retry after a transient create error reuses manifest and idempotency key", async () => {
  const h = harness([
    response({ providers: [{ id: "ollama", enabled: true }] }),
    response({ runs: [] }),
    response({ models: [{ id: "m", name: "M" }] }),
    response({ path: "/chosen", selectionToken: "selected" }),
    response({ manifestId: "manifest-1" }),
    { status: 503, body: { error: "Backend unavailable" } },
    response(view(1, 1)),
    response(view(1, 1)),
    response({ events: [event(1, "run.created")], gap: false }),
  ], "?projectId=p");
  await flush();
  h.node("provider").value = "ollama";
  h.node("model").value = "m";
  await h.node("pick").onclick();
  await h.node("create").onclick();
  assert.match(h.node("app-feedback-text").textContent, /Backend unavailable/);
  assert.match(h.node("app-feedback").className, /error/);
  assert.equal(h.node("app-feedback-text").attributes.role, "alert");
  assert.equal(h.node("app-feedback").hidden, false);
  assert.doesNotMatch(h.node("connection").className, /ims-error/);
  await h.node("create").onclick();
  assert.equal(h.calls.filter(call => call.url === "/v1/ims/source-manifests").length, 1);
  const creates = h.calls.filter(call => call.url === "/v1/ims/runs").map(call => call.options.body);
  assert.equal(creates.length, 2);
  assert.equal(creates[0], creates[1]);
});

test("reconnected progress measures total time from creation", async () => {
  const started = Date.now() - 12_000;
  const h = harness([
    response({ ...view(2, 2), createdAt: started - 50_000 }),
    response({ events: [event(1, "run.created"),
      { ...event(2, "run.started"), at: started }], gap: false }),
  ]);
  await flush();
  assert.equal(vm.runInContext("startedAt", h.context), started);
  assert.doesNotMatch(h.node("progress-detail").textContent, /tid sedan start/);
});

test("reopening a run displays its project-bound source status without exposing the mission", async () => {
  const h = harness([
    response({ ...view(1, 1), sourceManifestId: "manifest-1" }),
    response({ manifestId: "manifest-1", projectId: "p",
      sources: [{ sourceId: "source-1", name: "uppdrag.txt", status: "readable", chars: 80_000 }] }),
    response({ events: [event(1, "run.created")], gap: false }),
  ]);
  await flush();
  const [details] = h.node("sources").children;
  assert.match(details.children[1].children[0].textContent, /uppdrag.txt/);
  assert.match(details.children[1].children[0].textContent, /80\s?000/);
  assert.doesNotMatch(details.children[1].children[0].textContent, /source-1/);
  assert.equal(details.children[1].children[0].title, "Käll-id: source-1");
  assert.equal(details.children[0].textContent, "Källor: 1 av 1 lästa");
  assert.ok(h.calls.some(call => call.url.includes("/v1/ims/source-manifests/manifest-1?projectId=p")));
});

test("free chat saves a run message without approving a pending decision", async () => {
  const waiting = { ...view(4, 1, "waitingForDecision"),
    pendingDecision: { decisionId: "decision", title: "Granska pilot", classes: [] } };
  const h = harness([
    response(waiting),
    response({ events: [event(1, "decision.requested")], gap: false }),
    response({ eventSeq: 2, deduplicated: false }),
    response({ ...waiting, eventSeq: 2 }),
    response({ events: [{ ...event(2, "user.message"), message: "Behöver vi ändra piloten?" }], gap: false }),
  ]);
  await flush();
  h.node("message-text").value = "Behöver vi ändra piloten?";
  await h.node("message-form").onsubmit({ preventDefault() {} });
  const sent = h.calls.find(call => call.url.endsWith("/messages"));
  assert.equal(JSON.parse(sent.options.body).text, "Behöver vi ändra piloten?");
  assert.equal(h.calls.some(call => call.url.endsWith("/commands")), false);
  assert.match(h.node("message-status").textContent, /inget godkännande/);
  h.timers.shift()();
  await flush();
  assert.match(h.node("chat-log").children[0].textContent, /Du: Behöver vi ändra piloten/);
  assert.equal(h.node("approve").disabled, false);
});

test("writing approval shows repo identity and existing models; unknown status blocks approval", async () => {
  const pendingDecision = { decisionId: "d", title: "Skriv pilot", classes: ["create", "modify"],
    repositoryId: "repo-id", repositoryName: "TechSeed IMS (befintligt)", primaryLocale: "sv_SE", secondaryLocale: "en_GB", modelCount: 3, isEmpty: false, modelsEmpty: false, previousRepositoryId: "old-repo", previousRepositoryName: "Gamla repot", evidenceRevision: 7 };
  const waiting = { ...view(7, 1, "waitingForDecision"), pendingDecision };
  const h = harness([
    response(waiting),
    response({ repositories: [{ id: "repo-id", name: "TechSeed IMS (befintligt)" }] }),
    response({ models: 1 }),
    response({ events: [event(1, "decision.requested")], gap: false }),
    response({ repositories: [{ id: "repo-id", name: "TechSeed IMS (befintligt)" }] }),
    response({ models: null }),
  ]);
  await flush();
  assert.match(h.node("decision-policy").textContent, /TechSeed IMS \(befintligt\) \(repo-id…\)/);
  assert.match(h.node("decision-policy").textContent, /Innehåller 3 modeller/);
  assert.match(h.node("decision-policy").textContent, /sv_SE, en_GB/);
  assert.match(h.node("decision-policy").textContent, /Byte av målrepo: Gamla repot/);
  assert.match(h.node("decision-policy").textContent, /Körningen får skriva i ett repo som redan har innehåll/);
  assert.match(h.node("decision-policy").className, /ims-warning/);
  assert.equal(h.node("approve").disabled, false);
  await h.node("approve").onclick();
  assert.equal(h.node("approve").disabled, true, "newly unknown status prevents approval");
  assert.equal(h.calls.some(call => call.url.endsWith("/commands")), false);

  const unknown = harness([
    response(waiting),
    response({ repositories: [{ id: "repo-id", name: "TechSeed IMS (befintligt)" }] }),
    response({ models: null }),
    response({ events: [event(1, "decision.requested")], gap: false }),
  ]);
  await flush();
  assert.equal(unknown.node("approve").disabled, true);
  assert.equal(unknown.node("request-changes").disabled, false);
  assert.match(unknown.node("decision-policy").textContent, /Kunde inte fastställa/);
});

test("a transient chat failure retries the same message key", async () => {
  const h = harness([
    response(view(1, 1)),
    response({ events: [event(1, "run.started")], gap: false }),
    { status: 503, body: { error: "Storage unavailable" } },
    response({ eventSeq: 2, deduplicated: false }),
  ]);
  await flush();
  h.node("message-text").value = "Fråga";
  await h.node("message-form").onsubmit({ preventDefault() {} });
  await h.node("message-form").onsubmit({ preventDefault() {} });
  const sent = h.calls.filter(call => call.url.endsWith("/messages")).map(call => call.options.body);
  assert.equal(sent.length, 2);
  assert.equal(sent[0], sent[1]);
});

test("the current model attempt has its own timer and clears at terminal status", async () => {
  const started = Date.now() - 5063000;
  const attempt = { requestId: "req", state: "waiting", startedAt: Date.now() - 108000 };
  const h = harness([
    response({ ...view(2, 1), createdAt: started, activeInference: attempt }),
    response({ events: [event(1, "provider.waiting")], gap: false }),
    response({ ...view(2, 2), createdAt: started, activeInference: { ...attempt, state: "receiving" } }),
    response({ events: [event(2, "provider.activity")], gap: false }),
    response({ ...view(2, 3), createdAt: started, activeInference: null }),
    response({ events: [event(3, "provider.finished")], gap: false }),
  ]);
  await flush();
  assert.doesNotMatch(h.node("progress-detail").textContent, /tid sedan start/);
  assert.match(h.node("progress-detail").textContent, /aktuellt modellanrop: 1 min 48 sek/);
  assert.match(h.node("progress-detail").textContent, /aktivitet ännu inte bekräftad/);
  h.timers.shift()();
  await flush();
  assert.match(h.node("progress-detail").textContent, /tar emot svar från modellen/);
  h.timers.shift()();
  await flush();
  assert.doesNotMatch(h.node("progress-detail").textContent, /modellanrop|väntar på modellen/);
});

test("a decision that creates a repository says what will be created and can be approved", async () => {
  const waiting = { ...view(4, 1, "waitingForDecision"),
    pendingDecision: { decisionId: "d", title: "Skapa målrepo", classes: [],
      newRepository: { name: "TechSeed IMS", primaryLocale: "sv_SE", secondaryLocale: "en_GB" } } };
  const h = harness([
    response(waiting),
    response({ events: [event(1, "decision.requested")], gap: false }),
  ]);
  await flush();
  assert.match(h.node("decision-policy").textContent, /skapas i 2c8 när du godkänner: TechSeed IMS · språk: sv_SE, en_GB/);
  assert.equal(h.node("approve").textContent, "Godkänn och skapa repot");
  assert.equal(h.node("approve").disabled, false);
});

test("the reasoning level of each phase is shown for a running run and can be saved", async () => {
  const running = { ...view(1, 1), agent: { provider: "ollama", model: "local-model", reasoningEffort: "medium", reasoningByPhase: { build: "low" } } };
  const h = harness([
    response(running),
    response({ models: [{ id: "local-model", name: "Local", metadata: { supportedReasoningEfforts: ["low", "medium", "high"] } }] }),
    response({ events: [event(1, "run.created")], gap: false }),
    response({ ...running, revision: 2, agent: { ...running.agent, reasoningByPhase: { design: "high", build: "low" } } }),
  ]);
  await flush();
  await flush();
  assert.match(h.node("run-reasoning-now").textContent, /bygge: low/);
  assert.equal(h.node("run-reasoning").hidden, false);
  assert.equal(h.node("run-reasoning-build").value, "low");
  h.node("run-reasoning-design").value = "high";
  await h.node("reasoning-save").onclick();
  const saved = h.calls.find(call => call.url === "/v1/ims/runs/r/reasoning");
  assert.deepEqual(JSON.parse(saved.options.body), { reasoningByPhase: { design: "high", build: "low" }, reasoningEffort: "medium" });
});

test("the five phases and the work list show where the run is", async () => {
  const phases = [
    { id: "preparation", status: "done", at: 1 }, { id: "pilot_scope", status: "done", at: 2 }, { id: "pilot_review", status: "done", at: 3 },
    { id: "build", status: "current", at: 4 }, { id: "delivery", status: "waiting" },
  ];
  const work = [
    { id: "a", kind: "L1", name: "Sales", status: "done" }, { id: "b", kind: "L1", name: "Delivery", status: "active" },
    { id: "c", kind: "L0", name: "TechSeed IMS", status: "todo" },
  ];
  const h = harness([response({ ...view(1, 1), phases, work }), response({ events: [event(1, "run.created")], gap: false })]);
  await flush();
  assert.equal(h.node("phases").hidden, false);
  const list = h.node("phase-list").children;
  assert.deepEqual(list.map(item => item.className), ["done", "done", "done", "current", "waiting"]);
  assert.equal(list[3].children[0].textContent, "Bygg ledningssystem");
  assert.match(list[3].children[1].textContent, /^pågår · från /);
  assert.equal(h.node("work-count").textContent, "1 av 3 processer klara");
  assert.equal(h.node("work-bar").value, 1);
  assert.deepEqual(h.node("work-list").children.map(item => item.textContent), ["✓ Sales", "▶ Delivery", "○ Översikt (L0) TechSeed IMS"]);
});

test("a run without phases shows no stepper", async () => {
  const h = harness([response(view(1, 1)), response({ events: [event(1, "run.created")], gap: false })]);
  await flush();
  assert.equal(h.node("phases").hidden, true);
  assert.equal(h.node("phase-card").hidden, true);
});

test("the left panel shows the open project, its instruction and the settings gear", async () => {
  const h = harness([response(view(1, 1)), response({ events: [], nextSeq: 0 })]);
  await flush();
  assert.equal(h.node("project-name").textContent, "Projekt P");
  assert.equal(h.node("project-instruction").textContent, "Bygg ett ledningssystem.");
  assert.equal(h.node("project-instruction").hidden, false);
  assert.match(h.node("settings-link").href, /^\/simple\/\?settings=1#/);
});

test("an error stays until it is closed; a success closes by itself; the cause can take an error away", async () => {
  const h = harness([response(view(1, 1))]);
  await flush();
  const feedback = h.context.JAIneFeedback;
  feedback.notify("Något gick fel", { error: true, key: "connection" });
  assert.equal(h.node("app-feedback-kind").textContent, "⚠ Fel");
  assert.equal(h.node("app-feedback-text").attributes.role, "alert");
  const before = h.timers.length;
  feedback.notify("Det gick bra", {});
  assert.equal(h.node("app-feedback-kind").textContent, "✓ Klart");
  assert.equal(h.node("app-feedback-text").attributes.role, "status");
  assert.equal(h.timers.length, before + 1);
  feedback.notify("Något gick fel", { error: true, key: "connection" });
  assert.equal(h.timers.length, before + 1, "an error sets no timer");
  feedback.clear("other");
  assert.equal(h.node("app-feedback").hidden, false);
  feedback.clear("connection");
  assert.equal(h.node("app-feedback").hidden, true);
});

test("the agent's sub-steps are folded away, with ticks instead of status words", async () => {
  const planItems = [
    { label: "Inventera källor", status: "done" },
    { label: "Bygga pilot", status: "open" },
    { label: "Stämma av", status: "stale" },
  ];
  const h = harness([response({ ...view(1, 1), planItems }), response({ events: [], nextSeq: 0 })]);
  await flush();
  const [details] = h.node("results").children;
  const [summary, list] = details.children;
  assert.equal(summary.textContent, "Agentens delmoment: 1 av 3 registrerade, 1 behöver stämmas av igen");
  assert.deepEqual(list.children.map(li => li.textContent),
    ["✓ Inventera källor", "○ Bygga pilot", "⚠ Stämma av · underlaget behöver stämmas av igen"]);
  assert.equal(details.open, true, "open only when something needs attention");
});

test("the model list shows in the inventory and the final view, not between", async () => {
  const phases = id => ["preparation", "pilot_scope", "build", "delivery"].map(p => ({ id: p, status: p === id ? "current" : "waiting" }));
  const shows = async (extra) => {
    const h = harness([response({ ...view(1, 1), models: [{ name: "Manage Sales", verified: true }], ...extra }), response({ events: [], nextSeq: 0 })]);
    await flush();
    return h.node("results").children.some(child => child.textContent === "Modeller");
  };
  assert.equal(await shows({ phases: phases("preparation") }), true);
  assert.equal(await shows({ phases: phases("build") }), false);
  assert.equal(await shows({ phases: phases("pilot_scope") }), false);
  assert.equal(await shows({ phases: phases("delivery") }), true);
  assert.equal(await shows({ phases: phases("build"), state: "completed" }), true);
});

test("the sources are open in the inventory and folded away afterwards; unreadable ones keep it open", async () => {
  const sources = [{ sourceId: "s1", name: "a.txt", status: "readable", chars: 10 }, { sourceId: "s2", name: "b.txt", status: "unreadable", chars: 0 }];
  const open = async (phase, list) => {
    const h = harness([
      response({ ...view(1, 1), sourceManifestId: "m", phases: [{ id: "preparation", status: "waiting" }, { id: "build", status: "waiting" }].map(p => ({ ...p, status: p.id === phase ? "current" : "done" })) }),
      response({ manifestId: "m", projectId: "p", sources: list }),
      response({ events: [], nextSeq: 0 }),
    ]);
    await flush();
    return h.node("sources").children[0].open;
  };
  assert.equal(await open("preparation", [sources[0]]), true);
  assert.equal(await open("build", [sources[0]]), false);
  assert.equal(await open("build", sources), true);
});
