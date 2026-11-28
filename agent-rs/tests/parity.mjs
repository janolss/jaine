import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { copyFile, mkdir, mkdtemp, rm, rmdir, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../../", import.meta.url));
const repoId = "12345678-1234-1234-1234-123456789abc";
const token = "parity-test-token";
const state = { chats: [], tools: [], missingModel: false, failMcp: false, writeBlocked: false };
const children = [];
const agents = {};
let mock;
let mockUrl;

async function listen(server) {
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  return `http://127.0.0.1:${server.address().port}`;
}

function respond(res, status, value) {
  res.writeHead(status, { "content-type": "application/json" });
  res.end(JSON.stringify(value));
}

async function mockHandler(req, res) {
  if (req.method === "GET" && req.url === "/api/tags") {
    return respond(res, 200, { models: state.missingModel ? [] : [{ name: "test-model" }] });
  }
  if (req.method !== "POST") return res.writeHead(405).end();
  let raw = "";
  for await (const chunk of req) raw += chunk;
  const body = JSON.parse(raw);
  if (req.url === "/api/chat") {
    state.chats.push(body);
    const last = body.messages.at(-1);
    const user = [...body.messages].reverse().find((m) => m.role === "user").content;
    let message;
    if (user === "rundgräns") {
      message = toolCall("list_repositories", {});
    } else if (last.role === "tool") {
      message = { role: "assistant", content: "Färdigt." };
    } else if (user === "lista repon") {
      message = toolCall("list_repositories", {});
    } else if (user === "sök dokument") {
      message = toolCall("search_documents", { repositoryId: " Test Repo ", query: "." });
    } else if (user === "låst dokument") {
      message = toolCall("search_documents", { query: "." });
    } else if (user === "granska") {
      message = toolCall("review_process_model", { modelId: "model-1" });
    } else {
      message = { role: "assistant", content: `Svar: ${user}` };
    }
    return respond(res, 200, { model: "test-model", message, done: true });
  }
  if (req.url !== "/mcp") return res.writeHead(404).end();
  if (state.failMcp) return respond(res, 503, { error: "MCP unavailable" });
  if (body.method === "notifications/initialized") return res.writeHead(202).end();
  let result;
  if (body.method === "initialize") {
    result = {
      protocolVersion: "2025-11-25",
      capabilities: { tools: {} },
      serverInfo: { name: "parity-mock", version: "1.0" },
    };
  } else if (body.method === "tools/call") {
    state.tools.push({ name: body.params.name, arguments: body.params.arguments });
    switch (body.params.name) {
      case "list_repositories":
        result = {
          content: [{ type: "text", text: "repos" }],
          structuredContent: { data: [{ uuid: repoId, name: "Test Repo" }] },
        };
        break;
      case "search_documents":
        result = state.writeBlocked
          ? { isError: true, content: [{ type: "text", text: "Write blocked" }] }
          : { content: [{ type: "text", text: "Dokument A" }] };
        break;
      case "review_process_model":
        result = { content: [{ type: "text", text: "Metodfel" }] };
        break;
      default:
        return respond(res, 200, {
          jsonrpc: "2.0", id: body.id, error: { code: -32601, message: "Unknown tool" },
        });
    }
  } else {
    return respond(res, 200, {
      jsonrpc: "2.0", id: body.id, error: { code: -32601, message: "Unknown method" },
    });
  }
  respond(res, 200, { jsonrpc: "2.0", id: body.id, result });
}

function toolCall(name, args) {
  return { role: "assistant", content: "", tool_calls: [{ function: { name, arguments: args } }] };
}

async function freePort() {
  const server = createServer();
  await listen(server);
  const port = server.address().port;
  await new Promise((resolve, reject) => server.close((err) => err ? reject(err) : resolve()));
  return port;
}

async function start(kind, useLlm, mockUrl) {
  const port = await freePort();
  const env = {
    ...process.env,
    PORT: String(port), AGENT_TOKEN: token, MODELM8_URL: `${mockUrl}/mcp`,
    MODELM8_TIMEOUT_MS: "5000", OLLAMA_BASE_URL: mockUrl, OLLAMA_MODEL: "test-model",
    OLLAMA_TIMEOUT_MS: "5000", USE_LLM: String(useLlm), MAX_TOOL_ROUNDS: "2", SOURCE_GROUNDED: "false",
  };
  const command = kind === "node" ? process.execPath : `${root}agent-rs/target/debug/jaine-agent`;
  const args = kind === "node" ? [`${root}agent/dist/index.js`] : [];
  const child = spawn(command, args, { cwd: root, env, stdio: ["ignore", "pipe", "pipe"] });
  children.push(child);
  let output = "";
  child.stdout.on("data", (chunk) => { output += chunk; });
  child.stderr.on("data", (chunk) => { output += chunk; });
  const url = `http://127.0.0.1:${port}`;
  for (let i = 0; i < 100; i++) {
    if (child.exitCode !== null) throw new Error(`${kind} exited: ${output}`);
    try {
      const response = await fetch(`${url}/health`, { signal: AbortSignal.timeout(500) });
      if (response.ok) return url;
    } catch {
      await sleep(50);
    }
  }
  throw new Error(`${kind} did not start: ${output}`);
}

before(async () => {
  mock = createServer((req, res) => {
    mockHandler(req, res).catch((err) => {
      console.error("Mock failure:", err);
      if (!res.headersSent) respond(res, 500, { error: String(err) });
      else res.destroy(err);
    });
  });
  const url = await listen(mock);
  mockUrl = url;
  for (const kind of ["node", "rust"]) {
    for (const mode of ["rule", "llm"]) {
      agents[`${kind}-${mode}`] = await start(kind, mode === "llm", url);
    }
  }
});

after(async () => {
  await Promise.all(children.map(async (child) => {
    if (child.exitCode !== null || child.signalCode !== null) return;
    child.kill("SIGTERM");
    await once(child, "exit");
  }));
  if (mock?.listening) await new Promise((resolve) => mock.close(resolve));
});

function request(message, sessionId = "parity-session") {
  return { sessionId, message, context: { repositoryId: repoId, modelId: "model-1" } };
}

async function chat(url, body, bearer = token) {
  const response = await fetch(`${url}/v1/chat`, {
    method: "POST",
    headers: { authorization: `Bearer ${bearer}`, "content-type": "application/json" },
    body: JSON.stringify(body),
    signal: AbortSignal.timeout(10000),
  });
  return { status: response.status, body: await response.json() };
}

async function compare(mode, body) {
  state.chats = [];
  state.tools = [];
  const node = await chat(agents[`node-${mode}`], body);
  const nodeChats = structuredClone(state.chats);
  const nodeTools = structuredClone(state.tools);
  state.chats = [];
  state.tools = [];
  const rust = await chat(agents[`rust-${mode}`], body);
  return { node, rust, nodeChats, rustChats: state.chats, nodeTools, rustTools: state.tools };
}

test("rule-based repo list has the same response and tool arguments", async () => {
  const r = await compare("rule", request("lista repon", "rule-parity"));
  assert.deepEqual(r.rust, r.node);
  assert.equal(r.rust.status, 200);
  assert.deepEqual(r.rust.body.toolsUsed, ["list_repositories"]);
  assert.deepEqual(r.rustTools, r.nodeTools);
});

test("health and whitespace-only messages behave the same", async () => {
  const node = await (await fetch(`${agents["node-rule"]}/health`)).json();
  const rust = await (await fetch(`${agents["rust-rule"]}/health`)).json();
  assert.deepEqual(rust, node);
  const result = await compare("rule", request(" ", "whitespace-parity"));
  assert.deepEqual(result.rust, result.node);
  assert.equal(result.rust.status, 200);
});

test("LLM repo listing uses the same prompt, schemas, tool calls and response", async () => {
  const r = await compare("llm", request("lista repon", "list-parity"));
  assert.deepEqual(r.rust, r.node);
  assert.deepEqual(r.rust.body.toolsUsed, ["list_repositories"]);
  assert.deepEqual(r.rustTools, r.nodeTools);
  assert.deepEqual(r.rustChats, r.nodeChats);
});

test("repository names resolve and broad document queries are normalized", async () => {
  const r = await compare("llm", request("sök dokument", "repo-parity"));
  assert.deepEqual(r.rust, r.node);
  assert.deepEqual(r.rust.body.toolsUsed, ["search_documents"]);
  assert.deepEqual(r.rustTools, r.nodeTools);
  assert.deepEqual(r.rustTools.map((t) => t.name), ["list_repositories", "search_documents"]);
  assert.deepEqual(r.rustTools[1].arguments, { repositoryId: repoId, query: "-" });
  assert.deepEqual(r.rustChats, r.nodeChats);
});

test("review tool and write-blocked hints are forwarded consistently", async () => {
  const review = await compare("llm", request("granska", "review-parity"));
  assert.deepEqual(review.rust, review.node);
  assert.deepEqual(review.rust.body.toolsUsed, ["review_process_model"]);
  assert.deepEqual(review.rustTools, review.nodeTools);
  assert.deepEqual(review.rustChats, review.nodeChats);

  state.writeBlocked = true;
  try {
    const r = await compare("llm", request("låst dokument", "write-parity"));
    assert.deepEqual(r.rust, r.node);
    assert.deepEqual(r.rustTools, r.nodeTools);
    const nodeResult = JSON.parse(r.nodeChats[1].messages.at(-1).content);
    const rustResult = JSON.parse(r.rustChats[1].messages.at(-1).content);
    assert.equal(rustResult.hint, nodeResult.hint);
    assert.equal(rustResult.repositoryIdUsed, nodeResult.repositoryIdUsed);
    assert.match(nodeResult.error, /write blocked/i);
    assert.match(rustResult.error, /write blocked/i);
  } finally {
    state.writeBlocked = false;
  }
});

test("follow-up messages retain the same session history", async () => {
  const first = await compare("llm", request("första", "history-parity"));
  assert.deepEqual(first.rust, first.node);
  const second = await compare("llm", request("andra", "history-parity"));
  assert.deepEqual(second.rust, second.node);
  assert.deepEqual(second.rustChats, second.nodeChats);
  assert.deepEqual(second.rustChats[0].messages.slice(1).map((m) => m.content),
    ["första", "Svar: första", "andra"]);
});

test("validation and authentication errors have matching status and response shape", async () => {
  for (const body of [
    request("", "invalid-message"),
    { sessionId: "", message: "hej", context: { repositoryId: repoId } },
    { sessionId: "invalid-context", message: "hej", context: { repositoryId: "" } },
  ]) {
    const r = await compare("rule", body);
    assert.deepEqual(r.rust, r.node);
    assert.equal(r.rust.status, 400);
  }
  const node = await chat(agents["node-rule"], request("hej"), "wrong");
  const rust = await chat(agents["rust-rule"], request("hej"), "wrong");
  assert.deepEqual(rust, node);
  assert.equal(rust.status, 401);
});

test("invalid field types and missing fields preserve the supplied session ID", async () => {
  for (const body of [
    { sessionId: "invalid-schema", message: "hej", context: {} },
    { sessionId: "invalid-schema", message: "hej" },
    { sessionId: "invalid-schema", message: "hej", context: { repositoryId: repoId, modelId: null } },
    { sessionId: null, message: "hej", context: { repositoryId: repoId } },
  ]) {
    const r = await compare("rule", body);
    for (const response of [r.node, r.rust]) {
      assert.equal(response.status, 400);
      assert.equal(response.body.sessionId, typeof body.sessionId === "string" ? body.sessionId : "");
      assert.equal(response.body.reply, "");
      assert.deepEqual(response.body.toolsUsed, []);
      assert.ok(response.body.error);
    }
  }
});

test("message length is measured in UTF-16 code units", async () => {
  const accepted = await compare("rule", request("😀".repeat(4_000), "length-valid"));
  assert.deepEqual(accepted.rust, accepted.node);
  assert.equal(accepted.rust.status, 200);
  const rejected = await compare("rule", request("😀".repeat(4_001), "length-invalid"));
  assert.deepEqual(rejected.rust, rejected.node);
  assert.equal(rejected.rust.status, 400);
});

test("HTTP bodies larger than 32 KiB are rejected by both agents", async () => {
  const body = request("hej", "body-limit");
  body.context.repositoryName = "x".repeat(33_000);
  for (const kind of ["node", "rust"]) {
    const response = await fetch(`${agents[`${kind}-rule`]}/v1/chat`, {
      method: "POST",
      headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
      body: JSON.stringify(body),
    });
    assert.equal(response.status, 413);
    await response.body?.cancel();
  }
});

test("session truncation counts UTF-16 code units", async () => {
  const id = "unicode-history";
  const first = await compare("llm", request("😀".repeat(3_001), id));
  assert.deepEqual(first.rust, first.node);
  const second = await compare("llm", request("andra", id));
  assert.deepEqual(second.rust, second.node);
  assert.deepEqual(second.rustChats, second.nodeChats);
  assert.equal(second.rustChats[0].messages[1].content, `${"😀".repeat(3_000)}\n…[truncated]`);
});

test("missing model and tool round limit return matching 503 responses", async () => {
  state.missingModel = true;
  try {
    const missing = await compare("llm", request("hej", "missing-model"));
    assert.deepEqual(missing.rust, missing.node);
    assert.equal(missing.rust.status, 503);
  } finally {
    state.missingModel = false;
  }
  const limit = await compare("llm", request("rundgräns", "limit-parity"));
  assert.deepEqual(limit.rust, limit.node);
  assert.equal(limit.rust.status, 503);
  assert.deepEqual(limit.rustTools, limit.nodeTools);
});

test("unavailable MCP is surfaced as 503 by both agents", async () => {
  state.failMcp = true;
  try {
    const r = await compare("rule", request("hej", "mcp-error"));
    for (const response of [r.node, r.rust]) {
      assert.equal(response.status, 503);
      assert.equal(response.body.sessionId, "mcp-error");
      assert.equal(response.body.reply, "");
      assert.deepEqual(response.body.toolsUsed, []);
      assert.ok(response.body.error);
    }
  } finally {
    state.failMcp = false;
  }
});

test("Node session TTL expires only after one hour", async () => {
  const { appendSessionTurn, getSessionTurns, clearSession } = await import("../../agent/dist/sessions.js");
  const originalNow = Date.now;
  let now = 10_000_000;
  Date.now = () => now;
  try {
    for (let i = 0; i < 20; i++) appendSessionTurn("max-turns", "user", String(i));
    assert.deepEqual(getSessionTurns("max-turns").map((turn) => turn.content),
      Array.from({ length: 16 }, (_, i) => String(i + 4)));
    appendSessionTurn("ttl-parity", "user", "hej");
    now += 60 * 60 * 1000;
    assert.equal(getSessionTurns("ttl-parity").length, 1);
    now++;
    assert.equal(getSessionTurns("ttl-parity").length, 0);
  } finally {
    Date.now = originalNow;
    clearSession("ttl-parity");
    clearSession("max-turns");
  }
});

test("Rust loads agent/.env as a fallback and respects configuration precedence", async () => {
  const dir = await mkdtemp(join(tmpdir(), "jaine-config-"));
  const executable = join(dir, "jaine-agent");
  const working = join(dir, "working");
  const agentDir = join(working, "agent");
  const agentEnv = join(agentDir, ".env");
  const cwdEnv = join(working, ".env");
  let child;
  try {
    await mkdir(working);
    await mkdir(agentDir);
    await copyFile(`${root}agent-rs/target/debug/jaine-agent`, executable);
    await writeFile(agentEnv, `PORT=1\nMODELM8_URL=${mockUrl}/mcp\nOLLAMA_BASE_URL=${mockUrl}\nUSE_LLM=false\n`);
    const port = await freePort();
    for (const useLlm of [false, true]) {
      if (useLlm) await writeFile(cwdEnv, `MODELM8_URL=${mockUrl}/mcp\nOLLAMA_BASE_URL=${mockUrl}\nUSE_LLM=true\n`);
      child = spawn(executable, [], {
        cwd: working, env: { PATH: process.env.PATH ?? "", PORT: String(port) },
        stdio: ["ignore", "pipe", "pipe"],
      });
      let output = "";
      child.stdout.on("data", (chunk) => { output += chunk; });
      child.stderr.on("data", (chunk) => { output += chunk; });
      let ready = false;
      for (let i = 0; i < 100; i++) {
        if (child.exitCode !== null) throw new Error(`agent exited: ${output}`);
        try {
          const response = await fetch(`http://127.0.0.1:${port}/health`, { signal: AbortSignal.timeout(500) });
          const health = await response.json();
          assert.equal(health.modelm8, `${mockUrl}/mcp`);
          assert.equal(health.useLlm, useLlm);
          ready = true;
          break;
        } catch (error) {
          if (error instanceof assert.AssertionError) throw error;
          await sleep(50);
        }
      }
      assert.ok(ready, `agent did not start: ${output}`);
      child.kill("SIGTERM");
      await once(child, "exit");
    }
  } finally {
    if (child && child.exitCode === null && child.signalCode === null) {
      child.kill("SIGTERM");
      await once(child, "exit");
    }
    await rm(cwdEnv, { force: true });
    await rm(agentEnv, { force: true });
    await rm(executable, { force: true });
    await rmdir(agentDir);
    await rmdir(working);
    await rmdir(dir);
  }
});

test("relocated Rust binary loads .env beside the executable", async () => {
  const dir = await mkdtemp(join(tmpdir(), "jaine-parity-"));
  const executable = join(dir, "jaine-agent");
  const working = join(dir, "working");
  const envFile = join(dir, ".env");
  let child;
  try {
    await mkdir(working);
    await copyFile(`${root}agent-rs/target/debug/jaine-agent`, executable);
    const port = await freePort();
    await writeFile(envFile, [
      `PORT=${port}`, `AGENT_TOKEN=${token}`, `MODELM8_URL=${mockUrl}/mcp`,
      `OLLAMA_BASE_URL=${mockUrl}`, "OLLAMA_MODEL=test-model", "USE_LLM=false",
    ].join("\n"));
    child = spawn(executable, [], {
      cwd: working, env: { PATH: process.env.PATH ?? "" }, stdio: ["ignore", "pipe", "pipe"],
    });
    let output = "";
    child.stdout.on("data", (chunk) => { output += chunk; });
    child.stderr.on("data", (chunk) => { output += chunk; });
    const url = `http://127.0.0.1:${port}`;
    let ready = false;
    for (let i = 0; i < 100; i++) {
      if (child.exitCode !== null) throw new Error(`relocated binary exited: ${output}`);
      try {
        const health = await (await fetch(`${url}/health`, { signal: AbortSignal.timeout(500) })).json();
        assert.equal(health.modelm8, `${mockUrl}/mcp`);
        assert.equal(health.useLlm, false);
        ready = true;
        break;
      } catch (error) {
        if (error instanceof assert.AssertionError) throw error;
        await sleep(50);
      }
    }
    assert.ok(ready, `relocated binary did not start: ${output}`);
    assert.ok(output.includes(`JAIne agent on http://127.0.0.1:${port}`), `missing startup address: ${output}`);
    const response = await chat(url, request("lista repon", "relocated"));
    assert.equal(response.status, 200);
    const conflicting = spawn(executable, [], {
      cwd: working, env: { PATH: process.env.PATH ?? "" }, stdio: ["ignore", "pipe", "pipe"],
    });
    let conflictingOutput = "";
    conflicting.stdout.on("data", (chunk) => { conflictingOutput += chunk; });
    conflicting.stderr.on("data", (chunk) => { conflictingOutput += chunk; });
    const [conflictingExit] = await once(conflicting, "close", { signal: AbortSignal.timeout(5000) });
    assert.notEqual(conflictingExit, 0);
    assert.doesNotMatch(conflictingOutput, /JAIne agent on http:/);
    child.kill("SIGTERM");
    await once(child, "exit");
    await writeFile(envFile, 'AGENT_TOKEN="private-test-token\n');
    let errorOutput = "";
    child = spawn(executable, [], {
      cwd: working, env: { PATH: process.env.PATH ?? "" }, stdio: ["ignore", "pipe", "pipe"],
    });
    child.stderr.on("data", (chunk) => { errorOutput += chunk; });
    const [exitCode] = await once(child, "exit", { signal: AbortSignal.timeout(5000) });
    assert.equal(exitCode, 1);
    assert.match(errorOutput, /syntax error/);
    assert.doesNotMatch(errorOutput, /private-test-token/);
  } finally {
    if (child && child.exitCode === null && child.signalCode === null) {
      child.kill("SIGTERM");
      await once(child, "exit");
    }
    await rm(envFile, { force: true });
    await rm(executable, { force: true });
    await rmdir(working).catch((err) => { if (err.code !== "ENOENT") throw err; });
    await rmdir(dir);
  }
});
