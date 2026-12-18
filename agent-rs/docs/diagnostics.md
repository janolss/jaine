# Diagnostics

## `jaine-agent doctor`

Run it in the same working directory and environment as the agent. It reads the
configuration with the same file and environment priority, changes no files and
prints no configuration values or secrets.

It checks, among other things: agent settings, that the token is not the
default, URL formats (stricter than at start: HTTP(S) without credentials, query
or fragment), the chosen launcher, and for the bundled modelM8 the manifest
compatibility, the Node file and that the backend URL and key are set. On macOS
it warns about a group/world-readable `.env` and a symbolic link; on Windows that
check is not made, so look at the access list of the file yourself (`icacls`).
`doctor` works the same way on macOS and Windows otherwise: it uses the Windows
paths (`%APPDATA%\JAIne\.env`) and the bundled `modelm8\runtime\node.exe`. It validates
`JAINE_PERSIST_SESSIONS` and warns that it does not open or check the storage.
With Copilot enabled it runs the start-up checks of settings, the CLI's trusted
path and hash, and the state directory's permissions, and stops at the first
problem.

Exit codes: `1` on `FAIL`, `0` with only warnings, `2` for wrong usage.

A pass does not prove that the installation works: no processes are started, no
network connections are made, and authentication, services, the Ollama model and
modelM8's knowledge packages are not verified.

### `doctor --ollama`

Additionally calls `/api/tags` on the configured Ollama, if all local checks
passed and `USE_LLM` is not `false`, and checks that `OLLAMA_MODEL` is in the
list by exact name. Timeout is five seconds or a lower `OLLAMA_TIMEOUT_MS`. No
proxy or redirects are used. Errors are reported without URL, model name or
response.

### `doctor --modelm8`

Initialises MCP and reads only the resource
`modelm8://diagnostics/capabilities`; no tools and no 2c8 calls. It checks
schema 1, the declared diagnostics and redirect policy, and that the resource's
name and version match the MCP handshake. Servers without the resource (modelM8
older than 2.0.3) fail.

For STDIO a separate process is started with a synthetic loopback backend, a
placeholder key and writes off; configured secrets are not passed on. On Windows
it runs with the same restricted environment as the agent's own modelM8 process
(see [configuration](configuration.md#modelm8-transports)) and in its own job
object, so it leaves no child processes behind. The result
is the **server's own declaration**, not verified identity or behaviour. The
launcher must still be trusted, since JAIne does not sandbox it. The rmcp
transport limits each STDIO line, HTTP JSON response and SSE event to 64 KiB;
the declaration itself to 16 KiB.

## Windows notes

- When `Starta JAIne.cmd` starts the agent, the console stays open after an error
  and waits for a key, so the message can be read.
- If a file in the data directory is reported as unsafe, check that it is owned by
  you and that `icacls <path>` lists only you, `SYSTEM` and `Administrators`, and
  that it is not a symbolic link or junction (`dir /AL`). The agent never repairs
  or deletes such files. See
  [private storage](storage.md#private-storage-on-each-system).
- The Windows support has not been checked on a real computer yet (see the
  [known limitations](../DISTRIBUTION.md#known-limitations)).

## Logging

The log level is `info` by default; change it with `RUST_LOG`, for example
`RUST_LOG=warn`. The `rmcp` library's own logging is always off, even with
`RUST_LOG=trace`, so that untrusted MCP messages are not logged.

| Filter | Logs |
|---|---|
| `RUST_LOG=info,jaine_agent::timing=debug` | Time for each model answer and modelM8 call, and the size of the tool catalogue. Per Ollama call: model, whether the answer contained thinking, Ollama's timings and token counts, the thinking setting, and `first_answer_ms` for streamed answers. Per Copilot call: model, reasoning level, when the runtime was checked, connected, got the question, answered and closed, and the provider's usage figures (`Copilot usage`: tokens in, cached and out, time to first token, cost). Only names and numbers. |
| `RUST_LOG=info,jaine_agent::copilot=debug` | Every Copilot reply in the 2c8 modes, on one line with control characters escaped, cut after 64 KiB. Replies containing a known secret are not logged. |
| `RUST_LOG=info,jaine_agent::ollama=debug` | The end of the reasoning (at most 4000 characters) when Ollama returned no answer. |

The two debug filters can log model content, project sources and other sensitive
text. Turn them on only while debugging and review the output before sharing it.
Keep the filter targeted; a general `RUST_LOG=debug` also enables other
libraries' logs.

A long `prompt_ms` in the tool loop after the first questions means Ollama did
not reuse its cached prompt, for example because it unloaded the model.

## Errors from modelM8

modelM8 2.0.5 leaves out 2c8's raw error body from client errors. As an extra
protection, JAIne does not pass on content or structured data from modelM8's
`isError` results to the API, the provider or the log. Instead it shows the tool
name, a limited error class and, when the known 2c8 error format matches, the
**reported** HTTP status. Write-scope errors get a general hint. Other details,
including paths, validation messages and "model not found", are lost; free error
text cannot be reliably separated from secrets.

MCP protocol and transport errors are not passed on either, and the bundled
modelM8 process's stderr is discarded. This protection does not cover successful
tool results, user text, or logs kept by providers or a separate modelM8 server.

Ollama transport errors in chat and health do not contain the URL; for HTTP
errors the status is shown but not the response body. The start-up log does not
show the Ollama URL.


### IMS inference events

The IMS status snapshot exposes `activeInference` with the request ID, start time and latest observed transport state. Timeout, success and provider error close that attempt in `provider.finished`. Stop and restart also retire a pending attempt and distinguish cancellation from an unknown outcome.

When the worker observes completion, the terminal event records separately measured wall time and request composition, provider-reported usage when available, and calculated rates. For Ollama the request size is the UTF-8 byte length of the HTTP body. Copilot can report token usage, request bytes and time to first token from its SDK. Provider usage describes the latest reported event if a planner made multiple internal requests. Fields the adapter cannot observe are null. A context estimate is a byte-based heuristic and is labeled separately from provider token counts. A derived prefill rate uses uncached input tokens when the provider supplies a cache count.

Match `requestId` to `inference.requestId` on tools, write intents, checkpoints and decision requests. Use `toolCallId` and `opId` for the write journal, and `decisionId` to follow the user's response. Provider activity and timing events leave the revision used for decision approval alone. With debug logging enabled, `ims.inference` also records terminal attempts, including cancellation when the worker lost ownership. Fast successful status/event polls are filtered by default. Slow polls and errors still appear. Set `JAINE_DEBUG_LOG_FULL=1` for full poll logging and IMS Ollama payload diagnostics.

A `tool.completed` event with `ok` false carries `error`: the first 300 characters of the answer the agent got. Call arguments are not stored, but a parse or validation message can quote a value from them.

### Context limits

`contextLimits` in `provider.finished` keeps each statement about the context window apart, with its source and the time it was read. No `num_ctx` is sent. How the limit is used is described under [context budget](#context-budget).

| Field | Meaning |
|---|---|
| `declaredMaximum` | The model's `context_length` from Ollama `/api/show`. It is not a tested working budget. |
| `modelParameter` | A `num_ctx` stored with the model, from `/api/show`. |
| `requested` | What JAIne asked for. Empty, because JAIne sends no `num_ctx`. |
| `operatorReported` | `contextLimit` from `JAINE_IMS_INFERENCE`. |
| `runtime` | `context_length` for the loaded model from `/api/ps`, read after each attempt. |
| `runtimeState` | `loaded`, `notLoaded`, `digestMismatch` or `unavailable`. |
| `verifiedEffective` | Empty until a controlled test has proven a limit. |

The two can differ widely: an MLX model may report 65 536 for the loaded model and declare 1 048 576. `model`, `modelDigest`, `runner` and `serverVersion` identify what was observed. The model's facts are read once per worker. Each read has a two-second limit, and a failed read leaves its field empty without affecting the request. Providers other than Ollama report only the operator's value.

### Context budget

The limit the provider runs the model with governs: Ollama's `runtime` value, read before each request (the model is loaded first if needed), otherwise `contextLimit` from `JAINE_IMS_INFERENCE`. The input budget is the limit less 8 000 tokens for the reply and a margin of 2 % (10 % until the estimate is calibrated). Ollama replies are capped at 8 000 tokens; `outputTruncated` marks one that reached the cap.

`context.budget` in `provider.finished` holds the limit, the budget, a likely and a cautious token estimate and `overBudget`. The estimate comes from what the same provider and model counted for earlier requests; `estimateErrorPercent` compares it with the count.

When a request would not fit, JAIne removes earlier reasoning, then replaces older tool results and, if still needed, large arguments of older calls with references the agent can read with `ims_read_result`. The line for a source names the file, the line for a saved artifact names the artifact, and the agent then gets one list of the sources read so far. A tool call that sends such a line back as content is refused. It aims at 65 % of the budget and leaves the latest turn untouched. `context.movedResults` counts the results; `context.reduction` gives the estimate before and after, what was taken out and the calls since the previous reduction. If it still does not fit, the run says so once per worker in a `context.warning` event and sends the request anyway. Nothing is refused.

### What a request holds

The system message is made of the run's rules, the IMS work plan and modelM8's method for the phase (`context.systemParts` in a worker's first request). A fresh work brief is measured in `context.briefParts` on its first request, including after a tool-loop recovery or a tool-triggered context restart. The measurements cover the brief itself and exclude any appended restart notice and sibling tool results. A resumed conversation has no fresh brief. During the approved build, shared assignment, language, decision, plan, artifact, repository and register sections precede item-specific sources and state. Register order is preserved. Recorded models are separate from artifacts, and phase instructions end the brief. A worker whose system message and tools equal the previous one's continues that conversation (`workerContextReason: continuedConversation`).

IMS says which kinds of 2c8 work a phase does (`explore` and `design` before a write mandate; `model`, `documents`, `review` and, until a pilot is approved, `scoped` with one). modelM8 decides what they need: its `activity-index` topic gives the instruction blocks, method topics and repository reads, and `_meta["modelm8/baseFor"]` on its tools the ones loaded from the start. The agent loads others with `ims_activate_tools`. modelM8 4.0.0, the release JAIne is locked to, provides both; with a modelM8 that has neither, every tool and all of the method are given.

### Repeated tool activation

After three redundant activation rounds or six idle rounds, `tools.redirect` records a request to call the working tool directly. JAIne appends the instruction to the conversation. Reporting and activation stay in the tool list to preserve the prompt prefix, but the dispatcher pauses them until a working call succeeds.

Another purely administrative round immediately after the redirect triggers `tools.recovery`. Failed working calls get up to six rounds to correct their arguments. Recovery starts a new conversation from the saved brief. Six more idle rounds block the run. Count only `tools.recovery` as a restart. Compare the next `provider.finished` event's `context.toolsChanged` and `providerReported.cachedInputTokens` to check cache reuse.

Outside inventory, a missing `ims_source_read` offset defaults to zero on the first read of each source in the current conversation. Subsequent reads need an explicit offset. During inventory, JAIne continues at the first unread character.

### Prompt prefix

`prompt` in `provider.finished` compares the request with the run's previous one: `previousRequestId`, `commonPrefixMessages` and `commonPrefixBytes`, `firstDifference`, `addedMessages`, `removedMessages`, `settingsChanged` and `tools`. `compared` says whether a comparison was made (`previousRequest`, `firstRequest`, `differentModelOrFormat` or `unavailable`). A pure append has no `firstDifference`.

`representation` says what was measured. For Ollama it is the messages and tools exactly as they are in the request body. For other providers it is JAIne's own messages, before the adapter reshapes them.

With `JAINE_DEBUG_LOG=1`, the agent records timestamps, operation names,
numeric metrics and hashed correlation IDs. It prevents the modelM8 child from
writing directly to that file. The tray enables only this metadata mode.

For a short diagnostic run start the agent manually with both `JAINE_DEBUG_LOG=1`
and `JAINE_DEBUG_LOG_FULL=1`. The file can include document contents, prompts,
tool results and replies for 15 minutes after startup. After that it returns to
metadata automatically. Remove the full setting before restarting. Known keys
and bearer credentials are masked but arbitrary secrets in free text may remain.
Review both files before sharing and clear them afterwards. This setting is
independent of the console tracing filters above.

Entries in full mode include

| Entry | Content |
|---|---|
| `ims.request` | The messages this request adds, from `fromMessage` on (all of them on a worker's first request), and the tool names |
| `ims.reply` | The model's message: text, reasoning and tool calls |
| `ims.tool.call`, `ims.tool.result` | Each tool call of the agent, its arguments and the text it got back |
| `modelm8.call`, `modelm8.result`, `modelm8.error` with `run: true` | What went to modelM8 and what it answered, JAIne's own calls included |

Strings are cut at 200 000 characters. The file is rotated to `debug.log.1` at 100 MB; "Nollställ loggen" empties both.

The run keeps only the latest request's roles, tool names, sizes and SHA-256 digests, never its text. In full mode, `ims.prompt` lists them for each request, at most 200 messages and 200 tools.

Equal fingerprints show that JAIne sent the same input. The provider's template can still render a different token prefix, so a cache miss with an unchanged prefix has another cause or an unknown one.

### Model server errors

When Ollama answers an IMS request with an error, `provider.finished` and, in full mode, the `ims.inference` entry of the debug log carry what the server said, clipped, as `errorDetail`. The text is never part of the error message of the ordinary chat. Some models make Ollama answer HTTP 500 when the model's own tool call cannot be parsed (for example `gemma4 tool call parsing failed`). JAIne then gives the call back to the model with the reason, up to three times in a row, and only then stops the run. Ollama's own log (`~/.ollama/logs/server.log`) holds the model's complete text.

## IMS work state events

These events are in the run's event log next to `provider.finished` and `tool.completed`. `python3 scripts/ims_run_metrics.py [db] [runId-prefix]` sums them per run.

- `need.changed`: an information need was registered, updated or reopened (`needId`, `kind`, `status`, `criticality`, `scopes`, `searchAttempts`, `reopened`, `needsTotal`, `needsStillOpen`). Titles and reasons are not logged.
- `search.reused`: an identical source search that found nothing before, against the same source registry, was answered without searching (`previousMatches`, `sourceRegistryChanged`). The number of searches made is the count of `tool.started` for `ims_source_search`.
- `readiness.checked`: the requirements of a decision when the agent asked for it (`purpose`, `ready`, `satisfied`, `missing`, `stale`). The same rule decides whether the request is accepted.
- `evidence.auto`: evidence JAIne registered from what it verified itself (`itemId`, `origin`, `outcome` registered, unchanged, not_all_checks_passed or failed, and the `checks`). Registering the same result again gives `unchanged`.

## Codex messages

During full logging, every message Codex's app-server sends is written as `codex.message` with its values, including the `turn/completed` message and its error when a turn does not complete. Streaming deltas are skipped unless the full log is on. JAIne's own error text for the user is unchanged.

## Prefill by request history and preceding tools

From `agent-rs`, run the following against an existing local IMS database. Use the complete run ID and inclusive event sequence bounds. Omit `--db` for the default location.

```sh
python3 scripts/ims_prefill.py RUN_ID --db /path/to/ims-runs.sqlite3 --start 100 --end 900
```

The read-only JSON report counts terminal outcomes, missing usage and completed calls carrying brief measurements. Totals include completed calls with valid input, cached input and prefill duration. Wall times are in milliseconds. Cache fraction is weighted by input tokens. Zero cached tokens take precedence over prompt changes. A changed request may reflect settings or tools. Append classification uses message-level comparisons, not the runner's rendered tokens.

Each measured call is charged once to the ordered combination of tools completed since the preceding terminal event within the window. This association does not establish causality. For append calls with a measured predecessor, estimated overlap sums the positive difference between previous input tokens and current cached tokens. This estimate includes potential template changes and cache checkpoint effects. Compare against runner logs before drawing conclusions. A longer shared brief prefix alone does not demonstrate a speedup.

### Compact IMS read results

Outside reconciliation, IMS plan v3 can factor repeated values in the messages sent to the model. In a text proposal, `passedNamingHintsByObjectType` holds the common hint for passing naming checks of each object type. Failed checks keep their individual hints. Apply using the original proposal ID. In a direct, successful model review with no errors or warnings and a passing language check, `sharedFieldsForAllFindings` applies to every informational finding. Each message, title and vertex reference remains in its row. No additional read is needed to reconstruct the fields. The original tool response still drives verification and recording. Combined write and review responses stay unchanged.

To measure these formatters offline, set `IMS_CAPTURE_DIR` to a private local directory with numbered Ollama chat requests such as `00001.req.json`. Set `IMS_CAPTURE_FIRST` and `IMS_CAPTURE_LAST` to inclusive decimal indices, then run the following command from `agent-rs`.

```sh
cargo test --locked measure_captured_read_views -- --ignored --nocapture
```

The test considers trailing tool messages, verifies that expanding every changed JSON value recovers the original, and reports aggregate UTF-8 bytes. It assumes the review target is correct and does not consult the live run's language policy. It measures the potential reduction in tool content, excluding serialization overhead and repeated history. It cannot establish runtime savings.

When a matched review reads back a model created in this run and the server successfully saves its verified registration, JAIne confirms the registration in the direct review (`jaineRegistration`) or the combined write and review message. The notice is omitted if it would crowd out review content. This only avoids a redundant `ims_record_model` request. The registration is independent of whether the review passed. Warnings, required corrections and work item completion checks still apply.
