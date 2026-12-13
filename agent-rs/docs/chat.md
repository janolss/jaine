# Chat behaviour

A chat request (`POST /v1/chat`) carries a message, an optional `sessionId` and a
`context.repositoryId`. What happens next depends on how the agent was started
and on the session's provider. This page describes the paths a message can take.

A **turn** below means one chat request and everything the agent does to answer
it: model calls, tool calls, approvals and the final reply.

## Sessions and repository binding

- A session is bound to `context.repositoryId` (a UUID; different UUID spellings
  are normalised) on its first valid chat request. Another repository with the
  same session ID is rejected with `409`; start a new session when the user
  switches repository.
- Tool requests from the model for another repository are rejected, except
  listing repositories.
- A session can be created explicitly with `POST /v1/sessions` (repository,
  provider, model). Otherwise the first chat creates it with the default Ollama
  model.
- Sessions expire after one hour of inactivity, never while a turn is running.
  The model sees at most the latest 16 messages of the session.
- Sessions saved by older agent versions have no reliable repository binding and
  cannot continue chatting (`409`).

The binding assumes that a repository UUID identifies the same repository for
the lifetime of the session. The agent cannot detect a server switch or a
restored clone that reuses a UUID; use a new session in that case.

## The three answering paths

| Path | When | How the answer is made |
|---|---|---|
| Source-grounded | Default: `SOURCE_GROUNDED=true`, outside `jaine-agent web`, no project source selected | The model only picks the question type and the objects. The agent fetches the facts from modelM8 and writes the answer itself, naming the repository and objects. |
| Tool loop | `SOURCE_GROUNDED=false`, or `jaine-agent web` after connecting to 2c8 | The model calls modelM8 tools in a loop (at most `MAX_TOOL_ROUNDS` rounds) and writes the answer. Not guaranteed to be grounded in 2c8 data. |
| Project source | The client selected a project source for this message | One tool-free model call with up to 16 KiB of the source text added to the prompt. The answer is not checked against modelM8. See [storage](storage.md#sources). |

With `USE_LLM=false` no model is called; only simple repository listings work.

### Source-grounded mode

Supported questions in the first version: roles, process descriptions, model
lists, roles in a model, repository lists and process model reviews.

- If the material is missing or ambiguous the agent asks for clarification.
  A single matching partial hit may be chosen automatically; with several hits it
  asks for a UUID.
- Tool errors are reported as errors and never replaced by a model answer.
- Follow-up questions about a verified object fetch the data again. "What does
  that role do in the process" is answered with the role's RACI responsibilities
  in the selected model.
- Whether a named role occurs in a named process model is checked against the
  exact role names in the returned material. No hit does not prove the role is
  absent from other versions or data that was not returned.
- Role searches and model scans may be incomplete. If modelM8 does not report the
  scope of a search, the answer says the scope is unknown.
- Document questions are not supported in this mode yet; they need the tool loop.

**Process model review.** A request such as "Granska Ärendeprocess" (review the
order process) reviews one unambiguously identified process model. "Granska den
här modellen" (review this model) uses the current model in the context, or the
last verified model in the same session and repository. The agent fetches the
model again and presents modelM8's structured method and layout findings,
including suggestions and object references. Incomplete or contradictory results
are reported as errors. No findings does not mean the model is approved.

Review intent is recognised from a limited vocabulary and refused when negated;
if a question is not recognised, start it with "Granska …". Reviews cover one
model at a time and do not check detail models of a process map.

There is also a separate, model-free review endpoint used by the advanced web
UI: `POST /v1/process-model/review`, see the [API reference](api.md#process-model-review).

### Tool loop

The model sees a fixed system prompt and the tool catalogue. Turn-specific facts
(repository, selected model, write mode) are sent together with the question, so
that Ollama can reuse its cached work on the unchanged prompt start.

- Outside `jaine-agent web` the catalogue is the agent's static list of read-only
  "consume" tools (`src/tools.rs`); with STDIO transport the schemas come from
  the running modelM8 process, filtered by the same list.
- In `jaine-agent web` the agent discovers the full modelM8 catalogue. Write and
  delete tools only work if the user ticked the write box when connecting, and
  every call that is not known to be read-only needs [approval](#write-approvals).
- Invalid tool arguments from the model give an error instead of a call with
  empty arguments.
- If the model returns neither text nor a tool call (seen with local models that
  only returned their reasoning) and did so within 60 seconds, the question is
  asked once more before the turn fails.
- JSON from modelM8 is sent to the model without indentation whitespace. In one
  example that saved 26 % of the tokens.

### Writing to 2c8

Writes are only possible in `jaine-agent web`. When the user ticks the write box
before connecting, the bundled modelM8 is started with writes and deletes
allowed in `direct` mode. The operator's `TWO_C8_WRITE_*` settings (lock
requirement, unlock settings, deny lists) still apply; use
`lock_write_repository` on the test repository according to modelM8's write
scope and lock policy. In this mode the agent reads the write lock at the start
of each turn and tells the model, so it does not need a tool round for it.

Use an isolated test repository. An approved call cannot be undone from JAIne,
and some tools (for example `apply_model_proposal`) make several changes in one
call.

**Length limits with Ollama.** JAIne sends `truncate: false`, so a conversation
that does not fit the model's context fails with a message instead of losing its
oldest messages. An answer that stops for lack of room is marked as cut off. The
first answer of a session points out a context below 64 000 tokens. The MLX runner
reads past the context it reports, so nothing is pointed out for it. Models that
cannot chat, such as embedding models, are not listed.

## Write approvals

The agent keeps its own list of modelM8 tools that only read. Every other call,
including unknown tools, `execute_relation` and changing the write lock, needs
the user's approval.

How a client takes part:

1. Send `POST /v1/chat` with `"interactiveApproval": true` and a `sessionId`.
2. When approval is needed the agent answers `200` with an `approval` object
   (`id`, `tool`, `arguments`, `destructive`, `sessionApprovable`,
   `expiresInSeconds`, and `modelTitle` when the call names a model whose title
   the agent could look up) and an empty `reply`.
3. Answer with `POST /v1/approvals/{id}` and `{"sessionId": "...", "approve": true}`
   (or `false`). The response is either the next `approval` or the turn's final
   reply.
4. The final reply lists the decisions in `approvals`: `tool`, `decision`
   (`approved`, `denied`, `timedOut`, `unavailable` or `notRecorded`) and
   `bySession: true` for calls approved for the session without asking.

Rules:

- Without `interactiveApproval` every such call is denied. The Modeling Tool
  plugin sends it and shows the question below the chat.
- A denied call is not executed and not asked again with the same arguments in
  the same turn.
- An unanswered question is denied after ten minutes, together with the turn's
  remaining changes. An answer after the deadline approves nothing but still
  returns the final reply for another ten minutes.
- Each approval gives the turn one extra tool round beyond `MAX_TOOL_ROUNDS`, at
  most 32 extra.
- A client that drops the request before anything was approved cancels the turn.
  After an approval the turn finishes unless the client asks to stop, but no
  further changes start. The web UIs ask to stop when the user leaves the chat.

### Approving for the whole session

If `sessionApprovable` is `true`, the client can answer with
`"approve": true, "forSession": true` (in the web UI: *Godkänn alla ändringar i
sessionen*). Every change in the same repository then runs without asking, also
in later turns: deletions, unlocks, scripts and tools unknown to JAIne included.
`sessionApprovable` is `true` for every changing call.

Session approval lives only in the agent's memory. It ends when the agent
restarts, when the web UI leaves the session, or when it is revoked with
`POST /v1/session/approval/revoke`. The current state is read with
`GET /v1/session/approval?sessionId=…`, and chat responses with
`interactiveApproval` include `sessionApproval`.

Every decision and outcome is written to the [approval journal](storage.md#approval-journal)
before the call runs. If the journal cannot be written the decision becomes
`notRecorded`, the call is not executed and the rest of the turn's changes are
denied.

Approvals concern the agent's tool calls only. They do not replace modelM8's
locks and deny lists or 2c8's own permissions.

## Cancelling a turn

`POST /v1/chat/stop` with `{"sessionId": "..."}` cancels the session's running
turns that were started with `interactiveApproval`; it answers `202`, or `404` if
nothing can be cancelled. The pending model call is abandoned, an open approval
is denied and no further tools start. A call already sent to 2c8 is allowed to
finish so that the journal gets its outcome. The turn answers `Svaret avbröts.`
("The answer was cancelled"), with a hint to check 2c8 if anything was approved.

The legacy `copilot-chat-only` mode, rule-based mode (`USE_LLM=false`) and
clients without `interactiveApproval` cannot cancel, and the plugin has no stop button.

## Progress and streamed drafts

`GET /v1/chat/progress?sessionId=…` returns `running` and, for a turn started
with `interactiveApproval`:

- `phase`: `model`, `tool`, `approval` or `null`, with `tool` and `seconds` in
  the current phase;
- `count`: number of tool calls that have returned;
- `steps`: the latest 20 calls as `{"tool": …}`, with `"failed": true` for a
  failed call. Arguments and results are never exposed.

For an Ollama turn in the tool loop or with a project source, the agent streams
the model's answer. While the model is only reasoning, progress has
`"thinking": true` (the reasoning itself is not exposed). Once answer text
arrives, it is available in `draft` (for a long answer the last 20 000 bytes
after `…`). The web UIs poll every 400 ms and show the draft until the final
reply replaces it. A draft can disappear if the model follows it with a tool
call. Text containing one of the agent's known secrets is withheld, and an
ending that could be the start of a secret is held back.

Source-grounded turns, Copilot, the plugin and clients without
`interactiveApproval` get the answer only when it is complete.

## Reasoning effort and warm-up

- Clients can send `reasoningEffort` (at most 16 lower-case characters) in
  `/v1/chat`. For Copilot the levels come from the model's
  `supportedReasoningEfforts` metadata. For Ollama they come from the model's
  `thinking` values in `/api/show`; `off` and `on` are sent as `think: false`
  and `true`, other values as they are. The provider decides whether a value is
  supported. Switching between off and on changes the start of Ollama's prompt,
  so the next answer takes as long as after loading the model.
- `POST /v1/chat/warmup` warms up an Ollama model in the background: two calls
  with the instructions and tool catalogue that generate one token each, so that
  Ollama keeps its work at the point where questions start. With
  `gemma4:12b-mlx` this took about 40 seconds, after which a question's prompt
  was read in under a second. A question with the same model and level waits for
  the running warm-up; a question to another local model, with another level or
  with a project source cancels it. Copilot and the source-grounded mode are not
  warmed up. The simple web UI warms up when an Ollama chat starts and when the
  reasoning level changes.

## Providers

`GET /v1/providers` lists the configured providers. Each session is bound to one
provider and model; switching provider needs a new session, while the model can
be changed within the provider with `POST /v1/session/model`.

| Provider id | Description |
|---|---|
| `ollama` | Local Ollama at `OLLAMA_BASE_URL`. Used by all three answering paths. |
| `copilot-2c8-grounded` | GitHub Copilot through the Copilot CLI, with the same answering paths and tool policy as Ollama. In `jaine-agent web` it is available after interactive login; otherwise it needs `JAINE_COPILOT_CHAT=true` and `JAINE_COPILOT_2C8=true`. |
| `copilot-chat-only` | Experimental text chat without 2c8 tools, sources or projects (`JAINE_COPILOT_CHAT=true`). Only offered in the advanced web UI. |
| `codex` | Codex through the isolated App Server with ChatGPT sign-in. Hidden until explicitly activated in tray settings; see the [security limitations](configuration.md#codex). |

See [configuration](configuration.md#copilot) for all Copilot settings.

### How Copilot is used

JAIne runs its own tool loop; Copilot never gets built-in tools or MCP servers.

- The Copilot SDK (2.0.4) is used with `ClientMode::Empty`, an empty tool list,
  denied permissions, and config discovery and telemetry turned off. The CLI is
  started with `--no-auto-login` and `--disable-builtin-mcps`.
- Copilot receives the tool catalogue and conversation as text and replies with
  JSON proposing the next tool call or the final answer. JAIne validates the tool
  name against the current policy and runs the call.
- Each tool is written as a compact signature,
  `name(arg: type «description», optional?: type) — description`, instead of a
  JSON schema. Limits such as `minLength` are left out; modelM8 checks them. The
  protocol and catalogue are sent as the session system message
  (`mode: replace`) so that the provider can cache it; the conversation goes in
  the user message.
- Copilot is asked for at most one tool call per reply, because several calls in
  one reply produced invalid JSON. Copilot therefore gets twice
  `MAX_TOOL_ROUNDS` rounds (24 in web mode, against 12 for Ollama).
- In web mode a reply that does not follow the format is corrected once before
  any of its tools run. A code fence around the JSON and missing or `null`
  `content`/`tool_calls` are accepted. A second invalid reply fails the turn with
  `planner_invalid`; changes from earlier rounds in the same turn may already
  have been made.

Data sent to GitHub: the question, the tool schemas, the repository ID, earlier
session text and modelM8 results. Requests containing one of the agent's known
secrets (agent token, Copilot tokens, configured 2c8 key) are blocked. That is
not general secret detection. Real Copilot authentication, account permissions
and model access have not been verified by the automated tests.

### Copilot runtime lifetime

- A CLI process starts with an empty inherited environment, isolated home, cache
  and temp directories, an explicit token, and no auto-login or auto-update.
- In web mode the process is kept for the same chat session and login until the
  next model call; each call gets a new runtime session. Processes are never
  shared between chat sessions or logins. A process is stopped after five minutes
  of inactivity (wall-clock time, so not reused after sleep), when the session's
  Copilot configuration is cleared, on a new login, on agent shutdown, and after
  any error, timeout or cancellation. At most four idle processes are kept.
  **While a process lives, its token is in its environment and memory.**
- Outside web mode every call gets its own process.
- On stop the process group is signalled, the direct process is awaited for at
  most five seconds and its directory is removed. This is best effort; after a
  crash, stop all agent and CLI processes and clear the private state directory.
- This is not an OS sandbox: the CLI runs with the agent user's permissions. The
  CLI file is hashed before every start, but is then used by path.

### Copilot errors

A failed Copilot turn returns HTTP 503 with a fixed `error` text and, where
classified, `errorCode`: `session_storage`, `modelm8`, `planner_unavailable`,
`planner_failed`, `planner_timeout`, `planner_quota` (the account's monthly
quota is used up), `planner_invalid`, `safety_blocked`, `runtime_cleanup` or
`internal`. Server and SDK error texts are never passed on. Storage and internal
errors can have an unknown outcome; check the history before retrying.
