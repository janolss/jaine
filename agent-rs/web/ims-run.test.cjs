const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const vm = require("node:vm");
const path = require("node:path");

const sums = (calls, extra = {}) => ({ modelCalls: calls, failedCalls: 0, tokensIn: 1000 * calls, tokensCached: 800 * calls,
  tokensOut: 50 * calls, averageCallSeconds: calls ? 30.6 : null, prefillTokensPerSecond: calls ? 798.3 : null,
  generationTokensPerSecond: calls ? 45.5 : null, toolCalls: calls, modelMs: 3_600_000 * calls, toolMs: 60_000 * calls,
  activeMs: 3_660_000 * calls, userWaitMs: 0, stoppedMs: 0, elapsedMs: 3_660_000 * calls, ...extra });
const statisticsBody = { totals: { ...sums(3, { userWaitMs: 7_200_000, elapsedMs: 18_180_000 }), clockMs: 18_300_000, otherMs: 120_000 },
  phases: { prepare: sums(1), pilot: sums(0), build: sums(2) } };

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
    document: { getElementById: node, createElement: () => node(`dynamic-${nodes.size}`), createTextNode: text => ({ textContent: text, children: [] }) },
    location: { search, hash: "#secret", pathname: "/simple/ims-run" },
    history: { replaceState() {} },
    crypto: { randomUUID: () => "unique-key" },
    fetch: async (url, options) => {
      calls.push({ url, options });
      // The project info of the left panel is not part of what a test scripts.
      if (String(url).startsWith("/v1/projects/")) return { ok: true, status: 200, json: async () => ({ id: "p", definition: { name: "Projekt P", description: "Bygg ett ledningssystem." } }) };
      // The totals of a finished run are fetched on their own; a test scripts them only when it looks at them.
      if (String(url).endsWith("/statistics")) return { ok: true, status: 200, json: async () => statisticsBody };
      const answer = responses.shift();
      assert.ok(answer, `unexpected request: ${url}`);
      return { ok: !answer.status || answer.status < 400, status: answer.status || 200, json: async () => answer.body };
    },
    setTimeout: fn => { timers.push(fn); return timers.length; },
    clearTimeout() {},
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
  assert.match(h.node("model-status").textContent, /Codex kan vara osäkert med IMS/);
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

test("a write under way in a running run is not shown as something to check", async () => {
  const running = { ...view(1, 1, "running"), unresolvedOperations: [
    { summary: "create_document_list", state: "intent" },
  ] };
  const h = harness([response(running), response({ events: [event(1, "progress")], gap: false })]);
  await flush();
  assert.equal(h.node("block-detail").hidden, true);
  assert.equal(h.node("resume-guidance").textContent, "");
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
  assert.equal(h.node("unresolved-operations").children[0].textContent, "Skriv <pilot> · oklart utfall");
  assert.match(h.node("resume-guidance").textContent, /Fortsätt.*kontrollera/);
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
  assert.match(h.node("block-reason").textContent, /^Blockerad\.$/);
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
  assert.equal(h.node("reasoning").children[0].textContent, "Standard (high)");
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
  assert.match(h.node("progress-detail").textContent, /· väntar/);
  h.timers.shift()();
  await flush();
  assert.match(h.node("progress-detail").textContent, /senaste verktyg: get_methodology/);
  assert.doesNotMatch(h.node("progress-detail").textContent, /· väntar/);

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
    response({ events: [event(1, "decision.requested")], gap: false }),
    response({ artifact: { artifactId: "artifact-1", name: "pilot-design", version: 2 },
      sourceRefs: ["source-1"], content: "<script>inte HTML</script>" }),
  ]);
  await flush();
  assert.match(h.node("decision-policy").textContent, /skapa modeller/);
  assert.match(h.node("decision-policy").textContent, /Testrepo/);
  await h.node("decision-detail").children[3].onclick();
  assert.equal(h.node("artifact-detail").children[2].textContent, "<script>inte HTML</script>");
  assert.match(h.node("artifact-detail").children[1].textContent, /okänd källa/);
  assert.equal(h.node("debug-card").open, true, "opening an artifact unfolds the troubleshooting section");
});

test("written-out line breaks become breaks also when the text has real ones", async () => {
  const waiting = {
    ...view(4, 1, "waitingForDecision"),
    pendingDecision: { decisionId: "d", title: "Leverans", evidenceRevision: 4,
      summary: "Allt är byggt.\\n\\n**Omfattning**\\n- L0\n\nLika på alla språk: IT", evidence: [] },
  };
  const h = harness([response(waiting), response({ events: [event(1, "decision.requested")], gap: false })]);
  await flush();
  const body = h.node("decision-detail").children[1];
  const text = element => element.children.length ? element.children.map(text).join("") : element.textContent;
  assert.doesNotMatch(text(body), /\\n/);
  assert.match(text(body), /Omfattning/);
  assert.equal(body.children.length, 4);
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

test("the sources show by name only while step 1 is active, and leave no trace in other steps", async () => {
  const sources = [{ sourceId: "source-1", name: "uppdrag.txt", status: "readable", chars: 80_000 },
    { sourceId: "source-2", name: "trasig.pdf", status: "unreadable", chars: 0 }];
  const show = async phase => {
    const h = harness([
      response({ ...view(1, 1), sourceManifestId: "manifest-1",
        phases: ["preparation", "build"].map(id => ({ id, status: id === phase ? "current" : "waiting" })) }),
      response({ manifestId: "manifest-1", projectId: "p", sources }),
      response({ events: [event(1, "run.created")], gap: false }),
    ]);
    await flush();
    assert.ok(h.calls.some(call => call.url.includes("/v1/ims/source-manifests/manifest-1?projectId=p")));
    return h;
  };
  const first = await show("preparation");
  assert.equal(first.node("sources-card").hidden, false);
  assert.deepEqual(first.node("sources").children[0].children.map(li => li.textContent),
    ["✓ uppdrag.txt", "⚠ trasig.pdf · kunde inte läsas"]);
  const later = await show("build");
  assert.equal(later.node("sources-card").hidden, true);
  assert.equal(later.node("sources").children.length, 0);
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
  assert.match(h.node("message-status").textContent, /Inget godkännande/);
  h.timers.shift()();
  await flush();
  assert.match(h.node("chat-log").children[0].textContent, /Du: Behöver vi ändra piloten/);
  assert.equal(h.node("approve").disabled, false);
});

test("a decision in the confirmed repo does not show the repo again", async () => {
  for (const [pendingDecision, rights] of [
    [{ decisionId: "d", title: "Typbyte", summary: "Får jag?", classes: [], repositoryId: null,
      languages: ["sv_SE", "en_GB"], evidenceRevision: 7 }, null],
    [{ decisionId: "d", title: "Bygg", classes: ["create"], repositoryId: "repo-id", repositoryName: "T7-2",
      primaryLocale: "sv_SE", evidenceRevision: 7 }, /skapa modeller/],
  ]) {
    const waiting = { ...view(7, 1, "waitingForDecision"), repositoryId: "repo-id", approvedRepositoryName: "T7-2", pendingDecision };
    const h = harness([
      response(waiting),
      response({ events: [event(1, "decision.requested")], gap: false }),
    ]);
    await flush();
    const policy = h.node("decision-policy").textContent;
    assert.doesNotMatch(policy, /målrepo|T7-2|Språk/i, policy);
    if (rights) assert.match(policy, rights);
    else assert.equal(policy, "");
  }
});

test("writing approval names the repo and approves without checking for existing models", async () => {
  const pendingDecision = { decisionId: "d", title: "Skriv pilot", classes: ["create", "modify"],
    repositoryId: "repo-id", repositoryName: "TechSeed IMS", primaryLocale: "sv_SE", secondaryLocale: "en_GB", previousRepositoryId: "old-repo", previousRepositoryName: "Gamla repot", evidenceRevision: 7 };
  const waiting = { ...view(7, 1, "waitingForDecision"), pendingDecision };
  const h = harness([
    response(waiting),
    response({ events: [event(1, "decision.requested")], gap: false }),
  ]);
  await flush();
  const policy = h.node("decision-policy").textContent;
  assert.match(policy, /TechSeed IMS/);
  assert.match(policy, /sv_SE, en_GB/);
  assert.match(policy, /Byts från Gamla repot/);
  assert.doesNotMatch(policy, /Innehåller|Inga modeller|Körningen får skriva|Godkännandet gäller/);
  assert.doesNotMatch(h.node("decision-policy").className, /warning|error/);
  assert.equal(h.node("approve").disabled, false);
});

test("the buttons say what a yes means, and a note for no does not follow to the next decision", async () => {
  const first = { decisionId: "d1", title: "Bygg", purpose: "build_write", classes: ["modify"], repositoryId: "r", evidenceRevision: 1 };
  const h = harness([
    response({ ...view(7, 1, "waitingForDecision"), pendingDecision: first }),
    response({ events: [event(1, "decision.requested")], gap: false }),
    response({ ...view(8, 2, "waitingForDecision"), pendingDecision: { ...first, decisionId: "d2", purpose: "delivery_review" } }),
    response({ events: [event(2, "decision.requested")], gap: false }),
  ]);
  await flush();
  assert.equal(h.node("approve").textContent, "Ja, tillåt ändringen i 2c8");
  assert.match(h.node("approve-meaning").textContent, /Ja: .*Nej: /);
  assert.match(fs.readFileSync(path.join(__dirname, "ims-run.html"), "utf8"), />Nej, gör så här i stället</);
  h.node("decision-note").value = "Gör det annorlunda";
  h.timers.shift()();
  await flush();
  assert.equal(h.node("decision-note").value, "");
  assert.equal(h.node("approve").textContent, "Ja, godkänn leveransen");
});

test("a question with alternatives gets one button per alternative and no yes or no", async () => {
  const pendingDecision = { decisionId: "d", title: "Sales", purpose: "build_write", classes: ["create"], repositoryId: "r", evidenceRevision: 1,
    options: [{ label: "Lägg till tre rutor på Sales-kartan", consequence: "Flödena går att nå." }, { label: "Lämna flödena utanför", consequence: "De förblir onåbara." }] };
  const h = harness([
    response({ ...view(7, 1, "waitingForDecision"), pendingDecision }),
    response({ events: [event(1, "decision.requested")], gap: false }),
    response({ eventSeq: 2, deduplicated: false }),
    response({ ...view(8, 2, "running"), eventSeq: 2 }),
    response({ events: [], gap: false }),
  ]);
  await flush();
  assert.equal(h.node("yes-no").hidden, true);
  const buttons = h.node("decision-options").children.map(box => box.children[0].textContent);
  assert.deepEqual(buttons, ["Lägg till tre rutor på Sales-kartan", "Lämna flödena utanför"]);
  await h.node("decision-options").children[1].children[0].onclick();
  await flush();
  const sent = h.calls.find(call => call.url.endsWith("/commands"));
  const body = JSON.parse(sent.options.body);
  assert.equal(body.command, "requestChanges");
  assert.match(body.note, /^Jag väljer: Lämna flödena utanför\./);
});

test("polling preserves decision buttons, updates availability and replaces changed choices", async () => {
  const snapshot = (revision, id, label, repositoryId) => response({
    ...view(revision, 1, "waitingForDecision"),
    pendingDecision: { decisionId: id, classes: ["create"], repositoryId, options: [{ label }, { label: "Avstå" }] },
  });
  const events = response({ events: [], gap: false });
  const h = harness([
    snapshot(1, "d", "Skapa", "r"), response({ events: [event(1, "decision.requested")], gap: false }),
    snapshot(2, "d", "Skapa", "r"), events,
    snapshot(3, "d", "Skapa", null), events,
    snapshot(4, "d", "Bygg", "r"), events,
    snapshot(5, "next", "Bygg", "r"), events,
  ]);
  const button = index => h.node("decision-options").children[index].children[0];
  await flush();
  const first = button(0);
  const second = button(1);
  await h.timers.shift()();
  assert.equal(button(0), first);
  assert.equal(button(1), second);
  assert.equal(first.disabled, false);
  await h.timers.shift()();
  assert.equal(button(0), first);
  assert.equal(first.disabled, true);
  assert.equal(second.disabled, false);
  await h.timers.shift()();
  assert.equal(button(0).textContent, "Bygg");
  const changed = button(0);
  await h.timers.shift()();
  assert.notEqual(button(0), changed);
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
  assert.match(h.node("progress-detail").textContent, / tid: 1 min 48 sek/);
  assert.match(h.node("progress-detail").textContent, /· väntar/);
  h.timers.shift()();
  await flush();
  assert.match(h.node("progress-detail").textContent, /· tar emot svar/);
  h.timers.shift()();
  await flush();
  assert.doesNotMatch(h.node("progress-detail").textContent, / tid: |· väntar/);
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
  assert.match(h.node("decision-policy").textContent, /Repot TechSeed IMS \(sv_SE, en_GB\) skapas/);
  assert.equal(h.node("approve").textContent, "Ja, skapa repot");
  assert.equal(h.node("approve").disabled, false);
});

test("a preparation that names the pilot says the repository is created and the pilot built", async () => {
  const waiting = { ...view(4, 1, "waitingForDecision"),
    pendingDecision: { decisionId: "d", purpose: "preparation_review", title: "Förberedelser", classes: [], pilotTitle: "Sälja uppdrag",
      newRepository: { name: "T7-6", primaryLocale: "sv_SE", secondaryLocale: "en_GB" } } };
  const h = harness([
    response(waiting),
    response({ events: [event(1, "decision.requested")], gap: false }),
  ]);
  await flush();
  assert.equal(h.node("decision-policy").textContent, "Repot T7-6 (sv_SE, en_GB) skapas och piloten Sälja uppdrag byggs.");
  assert.equal(h.node("approve").textContent, "Ja, skapa repot och bygg piloten");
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

test("the model of a local run can be exchanged next to the reasoning levels, the provider cannot", async () => {
  const running = { ...view(1, 1), agent: { provider: "ollama", model: "small", reasoningEffort: null, reasoningByPhase: {} } };
  const models = { models: [
    { id: "small", metadata: { supportedReasoningEfforts: ["low", "high"] } },
    { id: "large", metadata: { supportedReasoningEfforts: ["low", "medium", "high"] } },
  ] };
  const h = harness([
    response(running),
    response(models),
    response({ events: [event(1, "run.created")], gap: false }),
    response({ ...running, revision: 2, agent: { ...running.agent, model: "large" } }),
  ]);
  await flush();
  await flush();
  assert.equal(h.node("run-model-row").hidden, false);
  assert.equal(h.node("run-model").value, "small");
  h.node("run-model").value = "large";
  h.node("run-model").onchange();
  await h.node("reasoning-save").onclick();
  const saved = h.calls.find(call => call.url === "/v1/ims/runs/r/reasoning");
  assert.deepEqual(JSON.parse(saved.options.body), { reasoningByPhase: {}, model: "large" });
});

test("a run of another provider than Ollama shows no model choice", async () => {
  const running = { ...view(1, 1), agent: { provider: "codex", model: "gpt", reasoningEffort: "low", reasoningByPhase: {} } };
  const h = harness([
    response(running),
    response({ models: [{ id: "gpt", metadata: { supportedReasoningEfforts: ["low", "high"] } }] }),
    response({ events: [event(1, "run.created")], gap: false }),
  ]);
  await flush();
  await flush();
  assert.equal(h.node("run-model-row").hidden, true);
  assert.equal(h.node("run-reasoning").hidden, false);
});

test("the four phases and the work list show where the run is", async () => {
  const phases = [
    { id: "preparation", status: "done", at: 1 }, { id: "pilot_review", status: "done", at: 3 },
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
  assert.deepEqual(list.map(item => item.className), ["done", "done", "current", "waiting"]);
  assert.equal(list[0].children[0].textContent, "Förbered och välj pilot");
  assert.equal(list[2].children[0].textContent, "Bygg resterande processer");
  assert.match(list[2].children[1].textContent, /^pågår sedan /);
  assert.equal(h.node("work-count").textContent, "1 av 3 processer klara");
  assert.equal(h.node("work-bar").value, 1);
  assert.deepEqual(h.node("work-list").children.map(item => item.textContent), ["✓ Sales", "▶ Delivery", "○ Översikt: TechSeed IMS"]);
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

test("a heading that is no longer reported shows what the run is doing", async () => {
  const tool = (seq, toolName) => ({ ...event(seq, "tool.started"), data: { toolName } });
  const h = harness([
    response(view(1, 4)),
    response({ events: [event(1, "step.changed"), tool(2, "ims_source_read"), tool(3, "ims_report_step"), tool(4, "ims_save_artifact")], gap: false }),
    response(view(1, 5)),
    response({ events: [tool(5, "ims_save_artifact")], gap: false }),
    response(view(1, 6)),
    response({ events: [event(6, "step.changed")], gap: false }),
  ]);
  await flush();
  assert.equal(h.node("step-now").hidden, true, "two tools since the report");
  h.timers.shift()();
  await flush();
  assert.equal(h.node("step-now").hidden, false);
  assert.match(h.node("step-now").textContent, /^Sparar ett underlag$/);
  h.timers.shift()();
  await flush();
  assert.equal(h.node("step-now").hidden, true, "reported again");
});

test("a finished run shows totals and a column for each phase", async () => {
  const h = harness([
    response(view(2, 3, "completed")),
    response({ events: [event(3, "run.completed")], gap: false }),
  ]);
  await flush();
  assert.equal(h.node("statistics").hidden, false);
  const rows = h.node("statistics-table").children;
  const text = row => row.children.map(cell => cell.textContent);
  assert.deepEqual(text(rows[0]), ["", "Totalt", "Förberedelse", "Pilot", "Bygge"]);
  assert.deepEqual(text(rows[1]), ["Modellanrop", "3", "1", "0", "2"]);
  const waited = rows.find(row => text(row)[0] === "Väntat på ditt beslut");
  assert.deepEqual(text(waited), ["Väntat på ditt beslut", "2 h 00 min", "0 s", "0 s", "0 s"]);
  const clock = rows.find(row => text(row)[0] === "Total tid");
  assert.equal(text(clock)[1], "5 h 05 min");
  assert.ok(h.calls.some(call => call.url === "/v1/ims/runs/r/statistics"));
});

test("a run that is not finished shows no totals", async () => {
  const h = harness([
    response(view(2, 3, "running")),
    response({ events: [event(3, "step.changed")], gap: false }),
  ]);
  await flush();
  assert.ok(!h.calls.some(call => call.url.endsWith("/statistics")));
  assert.equal(h.node("statistics").hidden, true);
});

test("a blocked pilot can start fresh with the same sources and no old target or mandate", async () => {
  const previous = { ...view(7, 1, "blocked"), repositoryId: "old", approvedRepositoryName: "T8",
    lastCheckpoint: { checkpointId: "cp" }, sourceManifestId: "manifest-1",
    agent: { provider: "ollama", model: "model", reasoningEffort: "low" }, mandate: { repositoryId: "old" },
    phases: [{ id: "preparation", status: "done" }, { id: "pilot_review", status: "current" }] };
  const h = harness([
    response(previous),
    response({ models: [] }),
    response({ manifestId: "manifest-1", projectId: "p", sources: [] }),
    response({ events: [event(1, "run.failed")], gap: false }),
    response({ runId: "fresh", newRepositoryName: "T8" }),
  ]);
  await flush();
  assert.equal(h.node("fresh-target").hidden, false);
  assert.match(h.node("resume-guidance").textContent, /Åtgärda orsaken/);
  h.node("fresh-name").value = " T8 ";
  await h.node("fresh-start").onclick();
  const post = h.calls.find(c => c.options.method === "POST");
  assert.equal(post.url, "/v1/ims/runs");
  assert.deepEqual(JSON.parse(post.options.body), { projectId: "p", sourceManifestId: "manifest-1",
    provider: "ollama", model: "model", reasoningEffort: "low", newRepositoryName: "T8", idempotencyKey: "unique-key" });
  assert.match(h.context.location.href, /runId=fresh/);
});

test("once the pilot is approved, and after the delivery, no other target is offered", async () => {
  for (const [state, current] of [["completed", "delivery"], ["blocked", "build"], ["stopped", "delivery"]]) {
    const run = { ...view(7, 1, state), repositoryId: "repo", approvedRepositoryName: "T7-2",
      lastCheckpoint: { checkpointId: "cp" }, sourceManifestId: "manifest-1",
      agent: { provider: "ollama", model: "model", reasoningEffort: "low" },
      phases: ["preparation", "pilot_review", "build", "delivery"].map(id => ({ id, status: id === current ? "current" : "done" })) };
    const h = harness([
      response(run),
      response({ models: [] }),
      response({ manifestId: "manifest-1", projectId: "p", sources: [] }),
      response({ events: [event(1, state === "completed" ? "run.completed" : "run.failed")], gap: false }),
    ]);
    await flush();
    assert.equal(h.node("fresh-target").hidden, true, `${state} in ${current}`);
    assert.doesNotMatch(h.node("resume-guidance").textContent, /nytt repo/);
  }
});

const ID = "5d49559b-1c34-46d0-8e24-e48593f6c39d";
// A register as the agent saves it: identifiers in sourceIds and a \n inside a string.
const REGISTER = `{\n  "processes": [\n    {"id": "a", "kind": "grouping", "sourceIds": ["${ID}", "${ID}"]},\n` +
  `    {"id": "b", "kind": "detail", "sourceIds": ["${ID}"], "note": "rad1\\nrad2"}\n  ]\n}`;

test("an artifact of JSON is shown whole, with its identifiers, and still parses", async () => {
  const waiting = {
    ...view(4, 1, "waitingForDecision"),
    artifacts: [{ artifactId: "artifact-1", name: "register", version: 9 }],
    pendingDecision: { decisionId: "d", title: "Förberedelser", evidenceRevision: 4, evidence: ["artifact-1"] },
  };
  const h = harness([
    response(waiting),
    response({ events: [event(1, "decision.requested")], gap: false }),
    response({ artifact: { artifactId: "artifact-1", name: "register", version: 9 }, sourceRefs: [], content: REGISTER }),
  ]);
  await flush();
  await h.node("decision-detail").children[3].onclick();
  const shown = h.node("artifact-detail").children[2].textContent;
  assert.equal(shown, REGISTER);
  assert.equal(JSON.parse(shown).processes[0].sourceIds.length, 2);
});

test("identifiers leave the text but stay in JSON, after text on a line and over several lines", async () => {
  const { context } = harness([response(view(1, 0)), response({ events: [], gap: false })]);
  await flush();
  const inline = `{"sourceIds":["${ID}"]}`;
  assert.equal(context.noIds(`Registret (${ID}) är sparat: ${inline} klart`), `Registret är sparat: ${inline} klart`);
  assert.equal(context.noIds(REGISTER), REGISTER);
  assert.equal(context.noIds(`Svar: ${REGISTER}\nModellen (id: ${ID}) är klar.`), `Svar: ${REGISTER}\nModellen är klar.`);
  assert.equal(context.noIds(`Se [1] och {"a": [1]} samt [modellen] (${ID}).`), "Se [1] och {\"a\": [1]} samt [modellen].");
  assert.doesNotMatch(context.noIds(`Början: {"id": "${ID}", "namn": "a"`), new RegExp(ID));
});

test("JSON in the decision text is shown as written in a block and keeps its identifiers", async () => {
  const waiting = {
    ...view(4, 1, "waitingForDecision"),
    pendingDecision: { decisionId: "d", title: "Förberedelser", evidenceRevision: 4,
      summary: `**Omfattning**\\n- L0 (${ID})\n\n${REGISTER}\nKlart.`, evidence: [] },
  };
  const h = harness([response(waiting), response({ events: [event(1, "decision.requested")], gap: false })]);
  await flush();
  const body = h.node("decision-detail").children[1];
  const text = element => element.children?.length ? element.children.map(text).join("") : element.textContent || "";
  const block = body.children.find(child => child.children?.[0]?.textContent === REGISTER);
  assert.ok(block, "the register is one block, as written");
  assert.equal(JSON.parse(block.children[0].textContent).processes[1].note, "rad1\nrad2");
  assert.doesNotMatch(body.children.filter(child => child !== block).map(text).join(""), new RegExp(ID));
});

test("run history follows the encoded cursor and preserves the first page", async () => {
  const h = harness([
    response({ providers: [{ id: "ollama", enabled: true }] }),
    response({ runs: [{ runId: "first" }], next: "42:first" }),
    response({ models: [{ id: "m", name: "M" }] }),
    response({ runs: [{ runId: "last" }], next: null }),
  ], "?projectId=p");
  await flush();
  const items = h.node("previous-runs").children;
  const more = items[2];
  more.remove = () => items.splice(items.indexOf(more), 1);
  await more.onclick();
  assert.match(h.calls.at(-1).url, /limit=25&before=42%3Afirst$/);
  assert.equal(items.length, 3);
  assert.match(items[1].children[0].href, /runId=first/);
  assert.match(items[2].children[0].href, /runId=last/);
});
