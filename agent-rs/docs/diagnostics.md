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

### Context limits

`contextLimits` in `provider.finished` keeps each statement about the context window apart, with its source and the time it was read. It is observation only: nothing is enforced and no `num_ctx` is sent.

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

### Prompt prefix

`prompt` in `provider.finished` compares the request with the run's previous one: `previousRequestId`, `commonPrefixMessages` and `commonPrefixBytes`, `firstDifference`, `addedMessages`, `removedMessages`, `settingsChanged` and `tools`. `compared` says whether a comparison was made (`previousRequest`, `firstRequest`, `differentModelOrFormat` or `unavailable`). A pure append has no `firstDifference`.

`representation` says what was measured. For Ollama it is the messages and tools exactly as they are in the request body. For other providers it is JAIne's own messages, before the adapter reshapes them.

The run keeps only the latest request's roles, tool names, sizes and SHA-256 digests, never its text. With debug logging enabled, `ims.prompt` lists them for each request, at most 200 messages and 200 tools.

Equal fingerprints show that JAIne sent the same input. The provider's template can still render a different token prefix, so a cache miss with an unchanged prefix has another cause or an unknown one.
