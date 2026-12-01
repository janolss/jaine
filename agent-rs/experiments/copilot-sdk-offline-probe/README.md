# Copilot SDK: offline verification gate

A separate experiment from before the Copilot integration. It is not a provider
or an agent API, and is not part of the agent build. The tested Rust SDK version
is the published `2.0.4`; results do not automatically apply to other versions.
`default-features = false` means the SDK build neither downloads nor starts a
runtime. No 2c8 data, real credentials or external model requests are needed.

The agent's later Copilot integration is described in
[chat behaviour](../../docs/chat.md#how-copilot-is-used).

## Results and limitations

- `transport` uses only in-memory streams and a fabricated runtime. Among other
  things it verifies `Empty` mode with an empty tool list, a synthetic text answer,
  and that a declaration without a handler does not automatically produce tool
  results. The fabricated runtime deliberately continues despite the terminal
  flag; that shows what the test double does, not what a real runtime would do.
- `runtime` is a separate, ignored macOS ARM64 test with the verified Copilot CLI
  `1.0.117` and a local synthetic OpenAI-compatible BYOK server. The runtime is
  started with an empty environment, an isolated home directory and
  `sandbox-exec`: all network traffic is denied except outgoing localhost to the
  test server's port; reads under `/Users` outside the experiment directory and
  writes outside it are denied. The test checks that the model request has no
  tools and yields a synthetic text answer. It uses no Copilot authentication or
  Copilot models and is not run in regular CI.

The SDK's timeout on `send_and_wait` does not stop the work by itself; the host
has to stop the process and clean up local runtime storage. An empty tool list and
a successful synthetic answer alone prove neither security, real Copilot login
nor model access.

The SDK's
[manual tool example](https://github.com/microsoft/copilot-sdk/blob/b37e9a311f9fb6a7c31a568af13369ea059aa3e9/rust/examples/manual_tool_resume.rs)
lets the host answer a pending tool call, but the runtime continues the agent
work. [Terminal tools](https://github.com/microsoft/copilot-sdk/blob/b37e9a311f9fb6a7c31a568af13369ea059aa3e9/rust/src/types.rs)
stop after a successful call; failures can continue the loop. `maxToolTurns`
limits model rounds but does not prove that the SDK hands control back before the
tool phase. This is why Copilot was kept out of JAIne's tool loop at the time.

## Manual tool resume: draft experiment

`tests/manual_tools.rs` is a separate, ignored fixture. It does not change the
production chat. It uses CLI 1.0.117, SDK 2.0.4 and a synthetic local
OpenAI-compatible model, without authentication, real prompts or modelM8 data.

Three separate sessions try to:

1. Request a declared tool without an SDK handler, check that the call stays
   pending, then supply a synthetic result manually.
2. Send invalid arguments to the same tool, so that the host's check rejects them
   and returns a sanitised error.
3. Ask the model to propose the unregistered tool `bash`. The tool list may only
   contain the fixture tool, and a synthetic marker file must not be created. The
   local check also rejects an unexpected tool name.

Each case has a 60-second timeout and at most two model requests; more than one
external tool call is rejected. The CLI child gets an empty inherited environment
and its own private directory. `skip_permission` is used **only for this
synthetic tool**; all other permissions are denied. It is not a proposal for
general permissions in production.

The runner and the local model server must **also** run in a separate OS sandbox
with an empty/explicit environment, external network denied and only loopback
allowed, reads limited to the needed files and writes to the test's `scratch`.
Build offline in a build sandbox with `CARGO_BUILD_JOBS=1`.

Build command from the experiment directory:
`cargo test --locked --offline --test manual_tools --no-run --message-format=json`.
Pick **exactly** the `executable` of the `manual_tools` target from the Cargo
output and run it in the run sandbox from the experiment directory with
`--exact manual_tool_resume_with_synthetic_model --ignored --nocapture`.

If macOS refuses nested profiles, the test and the CLI can inherit the same
profile. Set `TEST_BIN` to the verified test binary's absolute path and run from
the experiment directory:

```sh
ulimit -t 120
ulimit -f 2097152
env -i HOME="$PWD/sandbox-home" TMPDIR="$PWD/scratch" PATH=/usr/bin:/bin \
  JAINE_PROBE_INHERITED_SANDBOX=1 /usr/bin/sandbox-exec -p \
  "(version 1)(allow default)(deny network*)(allow network-inbound (local ip \"localhost:*\"))(allow network-outbound (remote ip \"localhost:*\"))(deny file-read* (subpath \"/Users\"))(allow file-read-metadata)(allow file-read* (subpath \"$PWD\"))(allow file-read* (literal \"$TEST_BIN\"))(deny file-write*)(allow file-write* (subpath \"$PWD/scratch\"))(allow file-write* (subpath \"$PWD/sandbox-home\"))(allow file-write* (literal \"/dev/null\"))" \
  "$TEST_BIN" --exact manual_tool_resume_with_synthetic_model --ignored --nocapture
```

Set `JAINE_PROBE_INHERITED_SANDBOX` only together with such an inherited profile.
The test checks that an external connection attempt is denied but cannot verify
all of the profile's file restrictions.

The test passed locally with CLI 1.0.117, `Empty` mode and a synthetic model. It
verified the pending call, the manual result, rejected arguments and
continuation, and an attempt with an unregistered tool. A missing marker only
covers that single synthetic attempt; it does not verify real Copilot
authentication, model access, JAIne's production isolation or safe transfer of
real modelM8 results to GitHub.

## Investigation: one model step or an explicit pause

**Conclusion:** the manual probe shows that a declared external tool call can wait
for the host, but **not** that JAIne controls the model's whole tool cycle. After
the host's answer the CLI produced another model request. The agent's
[`LlmProvider::send`](../../src/provider.rs) takes messages and schemas and
returns a `Message`; JAIne's [loop](../../src/chat.rs) then owns validation,
execution and the next model step. Replacing that contract with a CLI-driven
agent loop would be a behaviour change, not an ordinary provider.

The source review below refers to the SDK archive `copilot-sdk-2.0.4.crate` with
the hash below. `sdk/rust/` is the locally extracted source; its generated
protocol does not guarantee that every RPC is supported by the packaged CLI
1.0.117.

- `session.send` starts a session turn, and `send_and_wait` waits for the agent
  to finish the turn, not for a single model proposal (`src/session.rs`,
  `send_and_wait`; `src/generated/rpc.rs`, `SessionRpc::send`). A timeout on the
  wait does not necessarily stop the turn. `max_tool_turns` limits logical model
  rounds; it does not hand over the loop.
- `external_tool.requested` contains name, arguments, session, tool and request
  IDs. A declaration without a handler is not answered automatically by the SDK
  dispatcher. The host can answer through the experimental
  `session.tools.handlePendingToolCall` and list pending calls with
  `listPendingRequests`, but answering resumes the CLI's turn.
- The candidate `session.mcp.executeSampling` is described as MCP sampling on
  behalf of an MCP server. Its input is a raw `CreateMessageRequest` and its
  result a `CreateMessageResult`, possibly with tool use. It is **not verified**
  that CLI 1.0.117 accepts the RPC, a synthetic server identity, tool schemas or
  tool results, or that it performs exactly one model call. The typed Rust field
  `McpExecuteSamplingRequest` is an empty struct in 2.0.4; `Client::call` with a
  `serde_json::Value` is a possible path for an isolated protocol probe.
- `llmInference.*` registers a **transport callback for requests the CLI itself
  initiates**, not a client method for a new model step.
  `session.completions.request` concerns editor completion. The experimental
  `session.provider.getEndpoint` may return an API key, headers and rotating
  session tokens; it is not verified for Copilot account access and must not be
  used with real credentials or logged.

### Proposed next probe

In a separate synthetic fixture: start the verified CLI and a local BYOK model
under the same isolation as above. Create an `Empty` session without tools and
without `session.send`. Call the experimental `session.mcp.executeSampling`
through `Client::call` with synthetic IDs and a raw request with synthetic MCP
messages and a tool schema.

Do not accept the probe until it shows **exactly one** local model request, a
structured tool proposal returned to the host, no automatic tool events or extra
model requests, and correct cancellation and clean-up. Then test a separate
request with the host's synthetic tool result, invalid arguments, unknown tools
and timeout. If the method is missing, needs a genuinely pending MCP call, drops
tool fields or continues automatically, that is a concrete blocker.

An alternative **explicitly paused** contract would have to be stateful: `start`
returns final text or a bounded list of proposals with opaque call IDs; JAIne
validates and executes, and an explicit `resume` with the same session and call
binding delivers the result. At most one active turn per bound session; lost,
duplicate or denied events and timeouts must close safely without automatic
re-execution. The CLI would still own the model rounds after resume, so this
would need a separate explicit mode rather than silently replacing
`LlmProvider::send`.

*Outcome:* the agent later implemented its own text protocol instead, where
Copilot proposes calls as JSON and JAIne runs the loop.

## Local preparation

Prepare two downloaded archives in the experiment directory. Do not commit any
archives or SDK files.

- `sdk.crate`: `copilot-sdk-2.0.4.crate`, SHA-256
  `c2f10f1fad9eb75f0c70428777eb536f12197863584c517b5b8df7b1424d0943`, from
  [crates.io](https://static.crates.io/crates/copilot-sdk/copilot-sdk-2.0.4.crate)
- `runtime.tar.gz`: the official `copilot-darwin-arm64.tar.gz` for CLI `1.0.117`,
  SHA-256 `081e8b48ef046c7a1d1c1f3178fa0260998c2848fa720b600a27f24840e4f8bc`, from
  the [CLI release](https://github.com/github/copilot-cli/releases/tag/v1.0.117)

Verify before extracting:

```sh
echo 'c2f10f1fad9eb75f0c70428777eb536f12197863584c517b5b8df7b1424d0943  sdk.crate' | shasum -a 256 -c
echo '081e8b48ef046c7a1d1c1f3178fa0260998c2848fa720b600a27f24840e4f8bc  runtime.tar.gz' | shasum -a 256 -c
mkdir -p sdk/rust scratch sandbox-home
tar -xzf sdk.crate -C sdk/rust --strip-components=1
tar -xzf runtime.tar.gz -C scratch copilot
```

The test also verifies the runtime file's SHA-256. The following commands use
only the local Cargo cache:

```sh
cargo test --locked --offline --test transport
cargo test --locked --offline --test runtime -- --ignored
```

`transport` was also run under the macOS profile
`(version 1) (allow default) (deny network*)`. Delete the archives and the
`sdk`, `scratch` and `sandbox-home` directories afterwards.
