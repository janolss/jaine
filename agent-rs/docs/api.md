# HTTP API

The agent listens on `127.0.0.1`. All endpoints except `GET /health` and the web
UI assets need `Authorization: Bearer <AGENT_TOKEN>`; a wrong or missing token
gives `401`. Bodies are JSON (at most 32 KiB, except source uploads) and JSON
field names are camelCase unless noted. Responses about sessions, projects and
storage carry `Cache-Control: no-store`.

Error messages in `error` fields are mostly short English texts. Errors that the
web UIs show to the user as they are (the `/simple/*` endpoints, provider
login and model listing, chat replies) are in Swedish.

Common status codes: `400` invalid request, `401` bad token, `404` unknown or
expired session/object, `409` conflict (repository mismatch, stale revision,
busy session), `413` body too large, `503` storage, modelM8 or provider failure.

Session IDs and other values in query strings may end up in HTTP logs; URL-encode
them.

## Overview

| Method and path | Purpose |
|---|---|
| `GET /health` | Status of the agent, modelM8 and Ollama. No token needed. |
| `GET /v1/capabilities` | Feature flags for clients. |
| `GET /v1/providers` | Providers and their status. |
| `POST`, `GET /v1/providers/{id}/login` | Start interactive login / read its status. |
| `GET`, `POST /v1/providers/{id}/models` | Models of a provider. |
| `POST /v1/sessions` | Create a session bound to repository, provider and model. |
| `POST /v1/chat` | Send a message. |
| `POST /v1/approvals/{id}` | Answer a write approval. |
| `POST /v1/chat/stop` | Cancel the running turn. |
| `GET /v1/chat/progress` | Progress of the running turn. |
| `POST /v1/chat/warmup` | Warm up an Ollama model. |
| `GET /v1/session/approval`, `POST /v1/session/approval/revoke` | Read / revoke session-wide approval. |
| `GET`, `POST /v1/session/model` | Read / change the session's model. |
| `GET`, `POST /v1/session/project` | Read / set the session's project. |
| `GET /v1/session/history` | Legacy history read without repository check. |
| `GET /v1/session/repository-history` | History with repository check (latest 16 messages). |
| `GET /v1/session/repository-history-pages` | Paged history with repository check. |
| `GET /v1/session/repository-sessions` | List session IDs bound to a repository. |
| `POST /v1/process-model/review` | Model-free review of one process model. |
| `POST /v1/copilot/sessions`, `POST /v1/copilot/sessions/clear` | Legacy Copilot text-chat sessions. |
| `POST /v1/modelm8/api-key`, `POST /v1/modelm8/stop` | Start / stop the locally managed modelM8. |
| `POST`, `GET /v1/projects` | Create / list all projects. |
| `GET /v1/project-pages` | List projects, paged. |
| `GET /v1/projects/{id}` | Read a project. |
| `DELETE /v1/projects/{id}` | Permanently removes the project with its sources, artifacts, runs and history. 409 while a G1 analysis is running for it; 404 if it does not exist. Irreversible. |
| `POST`, `GET /v1/projects/{id}/ims/runs/{runId}/analysis`, `POST …/analysis/stop` | Start, follow and stop the server-side G1 analysis. Body `{provider, model, repositoryId, reasoningEffort?}`. Runs one project-bound G1 session per proposed process document with `authMode: server`, no approvals and no 2c8 writes, and saves cards in the `G1-CARDS-<runId>.json` artifact. Status: `idle`/`running`/`stopping`/`finished`/`stopped`/`failed` with `done`, `failed`, `total`, `current`. Survives a closed page, not an agent restart; a second start only redoes missing or failed cards. |
| `POST /v1/projects/{id}/ims/folder-import` | Body `{"path": "/absolute/folder"}`. Reads every document in a local folder, stores extracted text as baseline sources (inventory + up to 60 bundles) and a generated plan, and returns `planSourceId`, `sourceIds`, derived `parameters`, `unread` files and a `g1Draft`. Start the run with the returned IDs. |
| `POST /v1/projects/{id}/ims/runs/{run_id}/g2-smoke` | Body `{"action":"create"\|"cleanup"}`. In G2 with confirmed, empty target repository and web writes enabled (otherwise 403/409): `create` locks the write scope, creates the document root and a temporary model + symbol titled `JAIne G2 Smoke <run>`; `cleanup` unlinks/deletes them and reads the repository back. State is kept in artifact `G2-SMOKE-<run>.json`. `create` also creates the test document, links it to the symbol (`link_document`), runs an unfiltered `verify_document_links` and records `get_write_scope` plus the verification as run tool events (the G2 gate evidence). Needs deletes enabled. |
| `POST /v1/system/pick-folder` | Opens the native folder dialog on the machine running the agent; returns `{"path": "..."}` or `{"path": null}` if cancelled. |
| `GET /simple/repository-setup`, `POST /simple/create-repository` | Language lookup for a target repository, and creation of a missing repository (`{name, primaryLocale, secondaryLocale?}`, web writes must be enabled). |
| `POST`, `GET /v1/projects/{id}/ims/runs` | Create an immutable IMS run baseline / list run summaries. |
| `GET /v1/projects/{id}/ims/runs/{runId}` | Read an IMS run without opening a chat session. |
| `GET /v1/projects/{id}/ims/runs/{runId}/tool-events` | Read run-bound tool events and write state. |
| `POST /v1/projects/{id}/ims/runs/{runId}/recovery-decisions` | Record a human decision for an unresolved prior run. |
| `POST /v1/projects/{id}/ims/runs/{runId}/active-area` | Record the Expansion area that following writes and checks belong to. |
| `POST`, `GET /v1/projects/{id}/ims/runs/{run_id}/g2-check` | JAIne checks the G2 target itself: that the repository exists and is empty and that the write lock sits on it. Reply `{repositoryConfirmed, emptyRepositoryConfirmed, writeScopeLocked, problems}`. |
| `POST`, `GET /v1/projects/{id}/ims/runs/{run_id}/{phase}-run` | The phase jobs: `pilot-run`, `expansion-run`, `l0-run`, `consolidation-run` and `qa-run` (Q4 and Q5). `POST` starts the job in the background and answers 202 (409 while it runs, 403 when web writes are off); `GET` answers `{state: idle\|running\|finished\|failed, message, result\|error}` and the job survives a closed page, not an agent restart. Body `{provider, model, reasoningEffort?}`; `l0-run` also takes `title?`, `qa-run` has no `reasoningEffort`. Every modelM8 call goes through the recorded, phase-checked path, so the results are the gate evidence. The result is kept as `PILOT-AUTO`, `EXPANSION-AUTO`, `L0-AUTO`, `CONSOLIDATION-AUTO` or `QA-AUTO` `-<run>.json`; `expansion-run` and `l0-run` also keep partial progress there, so a stopped job continues with what is missing. |
| `GET /v1/projects/{id}/sources` | List source IDs, paged. |
| `GET`, `PUT /v1/projects/{id}/sources/{sourceId}` | Read / store a source. |
| `GET /v1/projects/{id}/artifacts` | List all artifacts (unpaged). |
| `GET /v1/projects/{id}/artifact-pages` | List artifacts, paged. |
| `GET`, `PUT /v1/projects/{id}/artifacts/{name}` | Read / write an artifact. |
| `GET /v1/projects/{id}/artifacts/{name}/revisions` | List revisions, newest first. |
| `GET /v1/projects/{id}/artifacts/{name}/revisions/{revision}` | Read one revision. |

The browser UI assets are served at `/simple/` only in `jaine-agent web`,
together with the [web mode endpoints](#web-mode-endpoints).

## Status and capabilities

**`GET /health`** returns `ok`, `useLlm`, `modelm8` (transport description),
`modelm8ProcessConnected` and `modelm8Process` (for STDIO, see
[configuration](configuration.md#modelm8-transports)), and `ollama` with the
configured model, the models found or an error.

**`GET /v1/capabilities`** returns:

```json
{
  "version": 1,
  "projectCreation": { "idempotencyKey": true },
  "selectedProjectSourceChat": true,
  "modelm8": { "webKeyStart": false },
  "providers": {
    "copilotChatOnly": {
      "experimental": true, "enabled": false,
      "serverTokenConfigured": null, "verification": "not_checked"
    }
  }
}
```

`idempotencyKey` is `true` on macOS and Windows. The flags announce API
support, not that storage or providers are reachable right now.

## Providers and sessions

**`GET /v1/providers`** lists `ollama` and, if configured, the Copilot provider. Each provider has an `id` for the API and a `name` for people (*Ollama*, *GitHub Copilot*); clients show the name.
Each entry has `id`, `enabled`, `status` and `requiresLogin`. Ollama also has
`configuredModel`, `models` and `configuredModelPresent`; the model list is
fetched on every call. When Ollama cannot be reached, `status` is `unavailable`
and the model fields are `null`; with `USE_LLM=false` it is `not_checked`.
Connection errors still give HTTP 200. URLs and error details are never returned.

**`POST /v1/providers/{id}/login`** starts an interactive login (`202`,
`{"status":"pending"}`); `GET` on the same path returns `not_started`,
`pending`, `ready` or `failed`. `409` if a login is already running.

**`GET /v1/providers/{id}/models`** returns `{"models": [{"id", "name", ...}]}`.
For a PAT session the endpoint is called with `POST` and the PAT header.

**`POST /v1/sessions`** with `repositoryId`, `provider`, `model` and optional
`authMode` creates a session and returns `sessionId`, `provider` and `model`.
Send the same `sessionId`, `repositoryId` and `"expectedProvider"` to
`/v1/chat` afterwards; a missing or expired session is then rejected instead of
silently becoming a new default session.

**`GET /v1/session/model?sessionId=…`** returns
`{"sessionId", "provider", "model"}` (both `null` for an old session without a
choice). It does not extend the session or contact any provider.

**`POST /v1/session/model`** with `{"sessionId", "provider", "model"}` changes
the model within the session's provider. The model must exactly match the
provider's catalogue (`400` otherwise). Changing provider, an active turn or wrong
session authentication gives `409`. A PAT-bound Copilot session needs the PAT
header.

**`GET /v1/session/project?sessionId=…`** returns `{"sessionId", "projectId"}`.
**`POST /v1/session/project`** with `{"sessionId", "projectId"}` links an
existing session to an existing project. Repeating the same link is fine; another
project gives `409`. The `copilot-chat-only` provider cannot be linked (`409`).

## Chat

**`POST /v1/chat`**

```json
{
  "sessionId": "optional",
  "expectedProvider": "optional",
  "message": "Beskriv processen Sell managed service",
  "context": { "repositoryId": "<uuid>", "repositoryName": "optional" },
  "projectSource": { "projectId": "<uuid>", "sourceId": "<uuid>" },
  "interactiveApproval": true,
  "reasoningEffort": "low"
}
```

Only `message` and `context.repositoryId` are required. Response:

```json
{
  "sessionId": "…",
  "reply": "…",
  "toolsUsed": ["find_models", "describe_process"],
  "error": null
}
```

With `interactiveApproval` the response may instead contain an `approval`, and
the final response contains `approvals` and `sessionApproval`; see
[write approvals](chat.md#write-approvals). `409` for a repository conflict or an
old session with unknown repository.

**`POST /v1/approvals/{id}`** with `{"sessionId", "approve": true|false,
"forSession": true?}` answers an approval. `404` if it was already answered,
belongs to another session or is gone.

**`POST /v1/chat/stop`** with `{"sessionId"}`: `202`, or `404` if nothing can be
cancelled. See [cancelling](chat.md#cancelling-a-turn).

**`GET /v1/chat/progress?sessionId=…`**: see [progress](chat.md#progress-and-streamed-drafts).

**`POST /v1/chat/warmup`**: see [warm-up](chat.md#reasoning-effort-and-warm-up).

**`GET /v1/session/approval?sessionId=…`** and
**`POST /v1/session/approval/revoke`** with `{"sessionId"}`: read and revoke
session-wide approval.

**`GET /v1/changes?since=N&wait=S`**: the changes made in 2c8 through the agent
by any chat, after change number `N`. If there is none, the call waits up to `S`
seconds (at most 30) for one. Returns `{"latest": N, "changes": [{"seq",
"repositoryId", "tool", "targets", "atMs"}]}`; `targets` holds the identifiers the
call named (such as `modelId`), never any content. Without `since` it answers at
once with no changes and the latest number, which is where a client starts. A
call that failed in a way that may have changed something is included. The
changes are kept in memory (the latest 200) and the numbering starts again when
the agent restarts, which a client sees as a `latest` lower than its `since`.

## History

All history endpoints are read-only: they do not create, reopen or extend a
session. History never contains tool messages.

| Endpoint | Returns |
|---|---|
| `GET /v1/session/history?sessionId=…` | `{"sessionId", "turns": [{"role", "content"}]}` — latest 16 messages. Legacy: **no repository check**. |
| `GET /v1/session/repository-history?sessionId=…&repositoryId=…` | Same, plus `repositoryId`. Unknown, expired, unbound or wrongly bound sessions all give the same `404`. |
| `GET /v1/session/repository-history-pages?sessionId=…&repositoryId=…&after=…` | Up to 16 messages per page, oldest first, with `nextCursor` (`null` on the last page). A stale cursor gives `400`. Older messages beyond 16 exist only with extended history. |
| `GET /v1/session/repository-sessions?repositoryId=…&after=…` | `{"repositoryId", "sessionIds", "nextCursor"}` — at most 100 canonical session UUIDs per page, in lexical order, only unexpired sessions bound to that repository. |

`role` is `user` or `assistant`. Pages are not a consistent snapshot; new
messages can appear between pages.

## Process model review

**`POST /v1/process-model/review`** with `{"sessionId", "repositoryId",
"modelId"}` (all UUIDs). The session must exist, be bound to the repository and
not be busy. The agent fetches exactly this model with `describe_process`, checks
its identity and type, then runs `review_process_model` with the same ID. The
response has `sessionId`, `repositoryId`, `modelId`, `reply` and `toolsUsed`.
No model provider and no write tools are involved; the endpoint works with any
`USE_LLM`/`SOURCE_GROUNDED` setting, but not while a web-key modelM8 is waiting,
stopped or failed.

## Legacy Copilot sessions

**`POST /v1/copilot/sessions`** with `{"repositoryId", "model"?, "authMode"?}`
creates a `copilot-chat-only` session (`201`, `sessionId`, `provider`, `model`).
Use the normal `/v1/chat` afterwards with `"expectedProvider":
"copilot-chat-only"`. With `"authMode": "pat"` the `X-JAIne-Copilot-PAT` header
is required at creation and on every chat call, only with exact local `Host`
and `Origin` and `application/json`. `503` when Copilot is not configured.

**`POST /v1/copilot/sessions/clear`** with `{"sessionId", "repositoryId"}` blocks
further turns in that session. It fails while a turn runs and does not revoke any
token or clear history.

## modelM8 process control

**`POST /v1/modelm8/api-key`** with `{"apiKey"}` (1–4096 visible ASCII
characters) starts the bundled modelM8 in web-key mode; `202` means the start was
requested. Only one start per agent process.

**`POST /v1/modelm8/stop`** with an empty body stops the locally managed modelM8
for all sessions (`202`). Requires a non-default agent token. Reconnecting needs
an agent restart. A separate HTTP modelM8 server is not affected.

## Projects

**`POST /v1/projects`** with `{"name", "description"?}` and optional
`Idempotency-Key` header returns `201` and
`{"version": 1, "id": "<uuid>", "definition": {"name", "description"}}`.

**`GET /v1/projects`** returns all projects sorted by UUID, unpaged.
**`GET /v1/project-pages?limit=50&after=<uuid>`** returns
`{"projects": [...], "nextCursor": …}`; `limit` 1–100, default 50.
**`GET /v1/projects/{id}`** returns one project.

### IMS runs

**`POST /v1/projects/{id}/ims/runs`** creates a persisted run identity from
`{"runId": "<client-generated UUID>", "planSourceId": "<source UUID>",
"sourceIds": ["<source UUID>"], "targetRepositoryId": "<optional 2c8 UUID>"}`.
The plan and source IDs must already exist in that project. JAIne reads each
snapshot and records its SHA-256; clients cannot supply or override the hashes.
The run stores IDs and hashes, not duplicate document text. A new run returns
`201`; repeating the same run ID and baseline returns the same record with
`200`; reusing it for different input returns `409`.

The initial record contains the project/run IDs, immutable source baseline and
digest, optional target repository, `phase: "g0"` and `status: "in_progress"`.
Gate evidence, human decisions and generated model references start empty. The
optional target UUID is recorded but is **not** verified against 2c8 at creation.

**`GET /v1/projects/{id}/ims/runs?limit=50&after=<uuid>`** returns summaries in
UUID order (`limit` 1–100) and `nextCursor`. **`GET
/v1/projects/{id}/ims/runs/{runId}`** returns the current full run record.
These GETs do not create or reopen chat sessions. Clients can page through
summaries and sort them by `createdAtMs`; use the full-record endpoint before
comparing a run or creating a fork.

**`GET /v1/projects/{id}/ims/runs/{runId}/tool-events`** returns `events`,
`unresolvedWrites`, `createdModels` and `writeSnapshot`. Events identify their
`storageOrigin`; legacy logs are not authoritative evidence.

**`POST /v1/projects/{id}/ims/runs/{runId}/active-area`** accepts `{"area": "..."}`
for the latest run while it is in Expansion and in progress. The area must be
in the approved G1 design, and no write may be unresolved. The server records a
run-bound event; later Expansion writes and checks carry the area, and an area's
evidence accepts only its own models and checks. Returns 201 with `eventId`.

**`POST /v1/projects/{id}/ims/runs/{runId}/recovery-decisions`** accepts
`expectedRevision`, `sourceRunId`, `sourceRevision`, `sourceWriteSnapshot`,
`inspectionEventId`, `notes` and `confirmed: true`. The active run and source
must belong to the same project and repository. The source must have unresolved
writes and match the supplied revision and snapshot. The inspection must be a
successful supported read in the active run; known created but unverified models
also require matching `get_process_overview` reads in that run. A separate
decision is required for each unresolved source run. This records a human
assessment, not proof of the effect of an uncertain write, and never replays it.
Later source revisions or writes invalidate the decision. Cross-project use of
the same repository is not covered by this guard.

**`PATCH /v1/projects/{id}/ims/runs/{runId}`** updates a persisted checkpoint
with `expectedRevision`, `phase`, `status`, `targetRepositoryId`,
`gateEvidence`, `decisions` and `generatedModels`; optional `g2Setup` and
`pilotEvidence` hold phase-specific evidence. `expectedRevision` is a
compare-and-swap guard: a stale revision returns `409`. Existing evidence
cannot be removed; decisions and generated-model references cannot be removed
or reordered, and a set target repository cannot be changed. Each evidence
reference names an existing artifact revision in the project.

Phases can advance only in order:
`g0 → g1 → handoff → g2 → pilot → expansion → l0 → q4_q5 → acceptance`.
G0 → G1 requires `STATE.md` evidence and an accepted consultant decision;
G1 → Handoff requires a structured `G1-DESIGN.md` revision and an accepted
business-specialist decision bound to that revision. Handoff → G2 requires a
version 2 `HANDOFF-<runId>.json` revision in the `handoff` gate, bound to G1,
the target repository and the language/root setup. See
[ims-workflow-data-model.md](ims-workflow-data-model.md) for the formats and
legacy migration. Later transitions have their own evidence and actor checks. API
validation enforces the structured checkpoint; it does not prove that a
human-attested result was actually observed in 2c8.

To fork, include all three fields `sourceRunId`, `startPhase` and
`rerunReview` in the same `POST`. `rerunReview` is
`{"sourceChanges", "expectedChanges", "observedCurrentState"}` and every value
must be non-empty. A changed plan/source baseline may only start from G0.
Starting later requires the exact same plan, source baseline and target
repository, an eligible source run and accepted evidence-backed prior gates.
The new run retains its source-run relationship and does not replay old tool
calls. Run IDs remain idempotent; a retry must use the same request values.

## Sources

Note: source and artifact responses use snake_case field names.

**`PUT /v1/projects/{id}/sources/{sourceId}`** — the body is the raw UTF-8 text
(not JSON), at most 4 MiB. **`GET`** on the same path reads it back. Both return
`{"version": 1, "project_id", "source_id", "sha256", "text"}`. Same ID with
different bytes gives `409`.

**`GET /v1/projects/{id}/sources?limit=100&after=<uuid>`** returns
`{"sources": ["<uuid>", ...], "next_cursor": …}`; `limit` 1–100.

## Artifacts

**`GET /v1/projects/{id}/artifacts/{name}`** returns
`{"version": 2, "project_id", "name", "revision", "sha256", "text"}`.
**`PUT`** on the same path with `{"revision": "new" | "<uuid>", "text"}` creates
or updates it and returns the same shape with the new revision. Legacy version-1
artifacts are readable and include a digest computed on read. Text is UTF-8, at
most 512 KiB. A stale revision or `new` for an existing name gives `409`.
Writes that would exceed the 256 MiB per-project source-and-artifact-history
quota fail with `507` without publishing the new content.

**`GET /v1/projects/{id}/artifacts`** returns
`{"artifacts": [{"name", "revision"}]}` for all artifacts.
**`GET /v1/projects/{id}/artifact-pages?limit=50&after=<name>`** returns the
same entries paged, with `next_cursor`.

**`GET …/artifacts/{name}/revisions?limit=50&before=<revision>`** returns
`{"revisions": ["<uuid>", ...], "next_cursor": …}`, newest first.
**`GET …/revisions/{revision}`** returns one revision in the same shape as an
artifact read. To restore an older revision, read its text and `PUT` it using
the current head's revision; this creates a new revision and keeps history.

## Web mode endpoints

These exist only in `jaine-agent web`. All need the token, and none ever returns
the 2c8 API key.

| Endpoint | Purpose |
|---|---|
| `GET /v1/settings` | The 2c8 connection (`baseUrl`, `connected`, `state`, `hasKey`, `allowWrites`, `saved`), each provider with `requiresLogin` and `login` (`not_started`, `pending`, `ready` or `failed`), and whether chats are saved. A Copilot login made before the start shows as `ready`. |
| `PUT /v1/settings/2c8` | `{"baseUrl", "apiKey"?, "allowWrites"}` saves the settings; without `apiKey` the saved key is kept, but only if `baseUrl` is the address it was saved for; otherwise the agent answers `400`, so that the key is never sent to another address. If the settings cannot be saved the agent answers `500` instead of reporting success. If modelM8 is still waiting for a key it starts at once (`202`, `starting`); otherwise the change applies from the next start (`202`, `appliesAfterRestart`). |
| `DELETE /v1/settings` | Forgets the saved settings. A running connection is not affected. If they cannot be removed the agent answers `500`. |
| `GET /v1/repositories`, `GET /simple/repositories` | Repositories from modelM8 (`list_repositories`). |
| `GET`, `DELETE /v1/chats` | List the saved chats for a repository (`?repositoryId=`) / delete all. |
| `POST /v1/chats/saving` | Turn saving on or off. |
| `POST /v1/chats/track` | Start saving a session as a chat. |
| `GET`, `DELETE /v1/chats/{id}` | Read / delete one saved chat. |
| `POST /v1/chats/{id}/open` | Continue a saved chat in a new session. |
| `POST`, `GET /simple/login` | Start / poll GitHub login. |
| `GET /simple/models` | Models of the selected provider. |
| `GET`, `POST /simple/model-choice` | Last model per provider. |
| `GET`, `POST /simple/last-choice` | Last provider and repository: `{"provider"?, "repositoryId"?}`; the parts are saved one by one. |
| `POST /simple/connect` | `{"baseUrl", "apiKey", "allowWrites"}` — start modelM8 without saving. |

The `/v1/chats…` endpoints are also available under `/simple/chats…`; the web
view and the plugin share the same saved chats. See
[storage](storage.md#saved-chats) for what is saved.
