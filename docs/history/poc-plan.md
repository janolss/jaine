# JAIne — minimal PoC plan (historical)

> **Status:** completed. This is the original plan from November 2026, translated
> and kept for reference. The PoC's definition of done was met; the system has
> since grown well beyond it (source-grounded answers, Copilot, write approvals,
> local projects, web UIs). For the current state see the
> [architecture](../architecture.md) and the [agent documentation](../../agent-rs/README.md).

**Goal:** prove the chain *MT tab → HTTP → agent → modelM8 → 2c8* with the
smallest possible surface.
**Non-goals:** production UI, streaming, multi-user, IMS automation, WebView.
**Prerequisites:** modelM8 ≥ 1.4.0 available locally; a sandbox repository in
2c8; Extension Framework dependencies for the MT version.

## 0. Definition of done

1. A **JAIne** panel is visible in Modeling Tool.
2. The user can type a question and get a **text answer** in the panel.
3. The answer is based on at least **one real modelM8 call** (e.g.
   `list_repositories` or `describe_process`), not a model hallucination without
   tools.
4. The agent receives `repositoryId` (hard-coded in steps A–B; from MT in step C).
5. HTTP runs **off the EDT** (the UI does not freeze).
6. Errors from the agent or modelM8 are shown as readable text in the panel.
7. The README describes how to start the agent and install the plugin JAR in `ext/`.

Optional stretch: a write smoke test (`update_titles` on a test symbol) in the
sandbox with the write scope locked.

## 1. Scope

| In | Out |
|---|---|
| One panel, chat history, Send | Cancel/streaming (nice to have) |
| Agent stub → MCP tools | Sophisticated agent frameworks |
| Consume first | Bulk writes / propose-apply chains |
| Local `.env` | CI, Docker, remote git |

Agent stack: Rust with HTTP and an MCP client to modelM8 (STDIO or HTTP); the
model is optional.

## 2. Phases

### Phase 0 — Prerequisites

| # | Activity | Done when | Status (2026-11-26) |
|---|---|---|---|
| 0.1 | Confirm MT version and install the Extension Framework dependencies (`plugin/scripts/install-ef-deps.sh`) | `mvn` can build a hello bundle | MT 2026.1.12, `se.conciliate:ExtensionFrameworkMaven:2026.1.1` in `~/.m2` |
| 0.2 | modelM8 runs locally; `list_repositories` works with an API key | Manual smoke OK | HTTP at `http://127.0.0.1:3028/mcp` (`GET /health` ok) |
| 0.3 | Sandbox repository name and `repositoryId` noted locally | ID known | Write scope locked to the sandbox repository |
| 0.4 | Choose agent port (default 8787) and development token | In `.env.example` | `PORT=8787` |

### Phase A — Agent without a model

| # | Activity | Done when |
|---|---|---|
| A.1 | `GET /health` → `{ ok: true }` | curl 200 |
| A.2 | `POST /v1/chat` per the contract below | Validates JSON |
| A.3 | Without a model: call `list_repositories` through MCP | `toolsUsed` non-empty |
| A.4 | Format a short text answer into `reply` | Readable in a terminal |
| A.5 | Bearer check (shared secret) | 401 without token |
| A.6 | MCP timeout (e.g. 60 s) and 503 on error | Error in `error` / HTTP |

Done when curl with a token returns the repository list from a real 2c8. No
plugin needed.

### Phase B — Plugin hello and HTTP

| # | Activity | Done when |
|---|---|---|
| B.1 | Maven OSGi bundle, symbolic name `jaine` | `mvn package` → JAR |
| B.2 | Install the JAR in MT `ext/`; the bundle starts | No resolve errors |
| B.3 | OSGi `Sidebar` → left panel JAIne | Panel visible |
| B.4 | UI: history, input, Send | Layout OK |
| B.5 | Java `HttpClient` to the agent, off the EDT | UI responsive |
| B.6 | Hard-coded `repositoryId`, agent URL/token in plugin config | First successful answer in the panel |
| B.7 | Show `reply`, or `error`/HTTP status on failure | The user understands failures |

### Phase C — Context from MT

| # | Activity | Done when |
|---|---|---|
| C.1 | Read the open repository's UUID and name from the Extension Framework | Header shows the right repository |
| C.2 | If a model is open, send `modelId` / title | Context filled in |
| C.3 | Remove the hard-coded repository ID; stop if there is no active context | No silent wrong repository |

### Phase D — One real consume question

| # | Activity | Done when |
|---|---|---|
| D.1 | Simple routing or a minimal model with **only** consume tools | Tool call visible in the log |
| D.2 | "Describe the model <title>" with `modelId` in the context | Understandable `describe_process` answer in the panel |

### Phase E — Light hardening

E.1 maximum body and reply size; E.2 keep the history per session; E.3 document
the start order (modelM8 → agent → MT); E.4 `.env.example` without secrets.
Stretch E.5: a write smoke test in the sandbox, only after explicit confirmation
in the chat, with `get_write_scope` first.

## 3. PoC API contract

```ts
type ChatRequest = {
  sessionId?: string;
  message: string;
  context: {
    repositoryId: string;
    repositoryName?: string;
    modelId?: string;
    modelTitle?: string;
    languageId?: string;
  };
};

type ChatResponse = {
  sessionId: string;
  reply: string;
  toolsUsed: string[];
  error: string | null;
};
```

## 4. Manual test plan

| # | Step | Expected |
|---|---|---|
| T1 | `GET /health` | 200 |
| T2 | `POST /v1/chat` without token | 401 |
| T3 | Chat "list repositories" | `toolsUsed` contains the list tool; reply has names |
| T4 | Same question from JAIne in MT | Same kind of answer |
| T5 | Stop the agent, send | Clear error in the panel |
| T6 | Wrong `repositoryId` | Understandable error, no write |

## 5. Risks

| Risk | Plan |
|---|---|
| Extension Framework page/action API unclear for the version | Phase 0 spike with a blank page first |
| MCP to a local modelM8 is fiddly | Use modelM8's HTTP transport if STDIO is troublesome |
| EDT blocking | Only UI updates on the EDT, after a `CompletableFuture` |
| Scope creep (IMS, propose) | Refuse until the definition of done is met |

Estimate: about 4–6 working days.

## 6. Decision log

| Date | Decision |
|---|---|
| 2026-11-26 | Separate repository `jaine`, not inside modelM8. |
| 2026-11-26 | PoC = Swing + synchronous HTTP + modelM8 consume first. |
| 2026-11-26 | Target MT 2026.1.12 with ExtensionFrameworkMaven 2026.1.1; modelM8 over HTTP at `http://127.0.0.1:3028/mcp`; agent port 8787. |
