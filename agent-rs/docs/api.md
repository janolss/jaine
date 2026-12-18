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
| `DELETE /v1/projects/{id}` | Permanently removes the project with its sources, artifacts, IMS runs and source manifests. Folders the user pointed at are never touched. `409` while a run of the project is still working; stop it first. 404 if it does not exist. Irreversible. |
| `POST /v1/system/pick-folder` | Opens the native folder dialog on the machine running the agent; returns `{"path": "..."}` or `{"path": null}` if cancelled. |
| `POST /v1/ims/source-manifests` | Save a source manifest from a folder chosen with `pick-folder` (`{"projectId", "selectionToken", "missionText"?}`); `201` with `manifestId` and the sources with their status. |
| `GET /v1/ims/source-manifests/{id}?projectId=` | Read a manifest (name, status, length and SHA-256 of each source). |
| `POST`, `GET /v1/ims/runs` | Create an [IMS run](ims-run.md) / list a project's runs (`?projectId=`). |
| `GET /v1/ims/runs/{runId}` | The run's state, the only thing a client renders from. |
| `GET /v1/ims/runs/{runId}/events` | The run's events after a cursor. |
| `POST /v1/ims/runs/{runId}/commands` | `stop`, `resume`, `approve`, `requestChanges`, `forkFromCheckpoint`. |
| `POST /v1/ims/runs/{runId}/messages` | A free message to the run; never an approval. |
| `POST /v1/ims/runs/{runId}/reasoning` | Change the reasoning levels of a run. |
| `GET /v1/ims/runs/{runId}/artifacts/{artifactId}` | Read one of the run's artifacts. |
| `GET /v1/ims/runs/{runId}/delivery-check` | What the delivery still lacks. Starts nothing. |
| `GET`, `DELETE /v1/debug-log` | Read / empty the debug log (needs `JAINE_DEBUG_LOG=1`). |
| `GET /simple/repository-setup` | Read languages and model presence for a target repository. |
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

**`GET /v1/providers`** lists `ollama`, configured Copilot and, after explicit tray activation, `codex`. Each provider has an `id` for the API and a name for people; clients show the name.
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

## IMS runs and source manifests

All of these need the token; a run is only visible for an existing project.
Responses are camelCase and are sent with `Cache-Control: no-store`. See
[IMS runs](ims-run.md) for what a run does.

**`POST /v1/ims/source-manifests`** with
`{"projectId", "selectionToken", "missionText"?}` takes the folder that
`POST /v1/system/pick-folder` returned a `selectionToken` for (the token is
used once), extracts text from its documents and returns `201` with
`{"manifestId", "projectId", "missionText", "sources": [{"sourceId", "name",
"status", "chars", …}]}`. `status` is `readable` or says why not
(`empty`, `truncated: …`, `unreadable: …`, `unsupported: …`). The task text
defaults to a general instruction and is joined with the project's description.
**`GET /v1/ims/source-manifests/{manifestId}?projectId=`** reads it back
without the task text.

**`POST /v1/ims/runs`** with `{"projectId", "idempotencyKey",
"sourceManifestId", "provider", "model", "reasoningEffort"?,
"reasoningByPhase"?, "instructionVersion"?}`. `reasoningByPhase` has the keys
`design`, `pilot`, `build` and `wrapup`; `instructionVersion` can only be
`ims-plan-v3`. Returns `201` and the run, or `200` and the same run for a
repeated key. **`GET /v1/ims/runs?projectId=`** returns `{"runs": [...]}`.

**`GET /v1/ims/runs/{runId}`** returns the run: `runId`, `projectId`,
`revision`, `eventSeq`, `state`, `step`, `agent` (provider, model and levels),
`repositoryId`, `pendingDecision`, `mandate`, `lastCheckpoint`, `stopInfo`,
`unresolvedOperations`, `artifacts`, `planItems`, `phases`, `work`, `models`,
`forkedFrom`, `createdAt`, `updatedAt` and, during a model call,
`activeInference`.

**`GET /v1/ims/runs/{runId}/events?after=<seq>&limit=<n>`** (`limit` default
200) returns `{"events": [{"seq", "at", "kind", "level", "message", "data"}],
"nextAfter", "snapshotRevision", "gap"}`. `gap: true` means the cursor is ahead
of the server: read the run again.

**`POST /v1/ims/runs/{runId}/commands`** with `{"idempotencyKey",
"expectedRevision", "command", "decisionId"?, "repositoryId"?,
"checkpointId"?, "note"?}` returns `{"run", "forkedRun", "deduplicated"}`. A
stale revision gives `409` and the current run; reusing a key with another
body gives `422` (`idempotency-key-reused`); a command the state does not allow
gives `400`. A target repository that another run uses gives `409`
(`repository-reserved`).

**`POST …/messages`** with `{"idempotencyKey", "text"}` (1–8 000 bytes)
returns `{"eventSeq", "deduplicated"}`. **`POST …/reasoning`** with
`{"reasoningEffort"?, "reasoningByPhase"?, "model"?}` replaces both level
settings and, with `model`, moves the run to another model of the same
provider (only for Ollama; the provider never changes, and another provider
answers 400). It returns the run.

**`GET …/artifacts/{artifactId}`** returns `{"artifact", "content",
"sourceRefs"}`. **`GET …/delivery-check`** returns `{"ready", "missing",
"gate", "evidence"}`.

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
| `PUT /v1/settings/codex` | `{"enabled":true\|false}` saves the Codex opt-in. Disabling while a Codex process is active returns `409`. The environment can independently disable it. |
| `POST /v1/settings/codex/sandbox` | With Codex enabled on Windows, starts unelevated Windows sandbox setup after the user's confirmation. Returns `202`; `/v1/settings` reports `codex.sandboxSetup`. |
| `PUT /v1/settings/2c8` | `{"baseUrl", "apiKey"?, "allowWrites"}` saves the settings; without `apiKey` the saved key is kept, but only if `baseUrl` is the address it was saved for; otherwise the agent answers `400`, so that the key is never sent to another address. If the settings cannot be saved the agent answers `500` instead of reporting success. If modelM8 is still waiting for a key it starts at once (`202`, `starting`); otherwise the change applies from the next start (`202`, `appliesAfterRestart`). |
| `DELETE /v1/settings` | Forgets the saved settings. A running connection is not affected. If they cannot be removed the agent answers `500`. |
| `GET /v1/repositories`, `GET /simple/repositories` | Repositories from modelM8 (`list_repositories`). |
| `GET`, `DELETE /v1/chats` | List the saved chats for a repository (`?repositoryId=`) / delete all. |
| `POST /v1/chats/saving` | Turn saving on or off. |
| `POST /v1/chats/track` | Start saving a session as a chat. |
| `GET`, `DELETE /v1/chats/{id}` | Read / delete one saved chat. |
| `POST /v1/chats/{id}/open` | Continue a saved chat in a new session. |
| `POST`, `GET /simple/login` | Start / poll GitHub login. |
| `GET /simple/models` | Legacy Copilot model list; provider-generic clients use `/v1/providers/{id}/models`. |
| `GET`, `POST /simple/model-choice` | Last model per provider. |
| `GET`, `POST /simple/last-choice` | Last provider and repository: `{"provider"?, "repositoryId"?}`; the parts are saved one by one. |
| `POST /simple/connect` | `{"baseUrl", "apiKey", "allowWrites"}` — start modelM8 without saving. |

The `/v1/chats…` endpoints are also available under `/simple/chats…`; the web
view and the plugin share the same saved chats. See
[storage](storage.md#saved-chats) for what is saved.

## Run history pages

`GET /v1/ims/runs?projectId=…&limit=25` returns `runs` with `runId`, `step`,
`state` and `createdAt`, plus `next`. Pass the URL-encoded `next` value as
`before` until `next` is null. Limits are clamped to 1–100. The ordering is
descending by creation time and then ID. Fetch the individual run for details.
Omitting both paging parameters retains the existing full list response.

Chat validation, conflict and missing-source failures use HTTP 400, 409 and
404 respectively. Service failures use 503. Clients should branch on status,
independently of the wording of `error`.
