# Synthetic BYOK probe with an inherited sandbox

`copilot_byok_inherited.rs` is a separate, ignored test fixture for macOS ARM64.
It starts no sandbox of its own: the whole test process, the model server and
the verified CLI must inherit **one** prepared OS sandbox. No production settings
are changed.

The fixture creates two separate JAIne sessions and interleaves two messages per
session (A1, B1, A2, B2). Every prompt and answer is unique and synthetic. A fresh
CLI process is started per message and talks only to a synthetic model on a fixed
loopback port. The model server requires the current prompt and the session's
own earlier messages with the right roles and order, rejects every other
synthetic message marker and repository ID anywhere in the request, and accepts
no tools. It returns the message's own synthetic answer. The saved history is
checked after each message and at the end. The probe tests history import and
isolation between interleaved sessions.

The provider configuration is a test-only local BYOK; no PAT or other
authentication is used. A passing run does **not** show Copilot login,
account/model access, JAIne's tool-owning provider loop, tool execution or
production security. It calls the internal text-chat path directly, not the web
or HTTP API.

Regular CI does not run this ignored CLI fixture.

## Experimental source-grounded web flow

The separate ignored fixture
`copilot::tests::byok_inherited::real_byok_grounded_web_inherited_sandbox`
needs the same inherited sandbox and hash-verified CLI. A single local port
serves JAIne's web API, a synthetic OpenAI-compatible BYOK model and a synthetic
modelM8/MCP server. It creates an explicitly chosen Copilot 2c8 session, sends a
synthetic question through `/v1/chat`, and requires a JSON plan, JAIne's
`list_repositories` call and a source-grounded answer. The model server requires
that the request contains no tools, repository ID, synthetic credentials or MCP
results. The fixture checks an observed CLI process group and an empty runtime
directory.

Use the same preparation and sandbox as below, with this exact test name in the
run command.
[GitHub macOS run 46291217405](https://github.com/janolss/jaine/actions/runs/46291217405)
passed with fixture head `c333f2a7f17caad5bc53641e5ed923cbedff009d` and runner
head `35c53be`. The locked CLI binary's SHA-256 was
`154302a5260fa6970b9ff5e887bf3fbc37b42363ac2ba8a9b8ecd99ed261a13a` and the
archive's `081e8b48ef046c7a1d1c1f3178fa0260998c2848fa720b600a27f24840e4f8bc`.
The fixture passed in 8.98 seconds. The preflight confirmed allowed file and
loopback traffic, denied file reads and writes, and `EPERM` for another loopback
port, another loopback address and TEST-NET-1. The observed process group and
runtime directory were cleaned up.

## Verified interleaved synthetic runner probe

[GitHub Actions run 46278155116](https://github.com/janolss/jaine/actions/runs/46278155116)
passed on a separate GitHub-hosted macOS ARM64 VM. The runner job built and ran
exactly fixture head `9878eed909269b3d736c1ed6e1b6c6646b9f975f`; runner head was
`aab111be15422a94694284f7954f392c4f46f215`.

- CLI archive and binary were hash-verified. Local synthetic BYOK was used without
  PAT or other authentication; preflight and fixture inherited the same sandbox.
- Before the CLI started, allowed file reads/writes and loopback traffic to
  `127.0.0.1:38765` succeeded; disallowed file reads and writes were denied.
  Connections to `127.0.0.1:38766`, `127.0.0.2:38765` and `192.0.2.1:443` each
  gave `EPERM`.
- The ignored fixture passed (`1 passed`, `0 failed`, 33.69 s), with four
  interleaved messages A1, B1, A2, B2 in two sessions.
- The fixture checked observed process groups and empty state and cleaned up its
  sessions and unique directory.

An earlier run,
[46273602785](https://github.com/janolss/jaine/actions/runs/46273602785) with
fixture head `938dd9e3cb75e8244617f88d94d80175c647137a`, covered only the first
message of each of two sessions (13.52 s).

The preflight only proves the tested operations and destinations, not general
file or network isolation. None of the runs proves real Copilot authentication,
account/model access, the web API or production security.

## Preparation

Run no other ignored tests. Use a clean separate working copy without private
files and a dedicated `runtime-test-scratch` with mode at most `0700`, no extended
ACL and no symbolic links in the path; parent directories must pass the
production checks `private_directory`/`verified_cli`. Place CLI 1.0.117 at
`runtime-test-scratch/copilot/bin/copilot`, after verifying the official
`copilot-darwin-arm64.tar.gz` (SHA-256
`081e8b48ef046c7a1d1c1f3178fa0260998c2848fa720b600a27f24840e4f8bc`) and the
unpacked binary (SHA-256
`154302a5260fa6970b9ff5e887bf3fbc37b42363ac2ba8a9b8ecd99ed261a13a`). Nothing is
downloaded and no authentication happens during the probe.

Build from `agent-rs`, offline, with one job and without concurrent builds.
`--offline` stops Cargo's network access but not necessarily build scripts, so
deny network at OS level as well:

```sh
CARGO_TARGET_DIR=/path/to/shared/target \
  CARGO_BUILD_JOBS=1 /usr/bin/sandbox-exec -p '(version 1)(allow default)(deny network*)' \
  cargo test --locked --offline --bin jaine-agent --no-run --message-format=json
```

Pick **exactly** the `executable` of the `jaine-agent` test target
(`profile.test=true`) from the current Cargo output and set `TEST_BIN` to its
absolute canonical path. Do not use an old binary. Paths must not contain quotes,
backslashes or newlines.

Choose a free high port, e.g. 38765, and run from the canonical `agent-rs`
directory:

```sh
TEST_PORT=38765
PARENTS=
PARENT="$PWD"
while [ "$PARENT" != / ]; do
  case "$PARENT" in
    /Users|/Users/*) PARENTS="$PARENTS(allow file-read* (literal \"$PARENT\"))" ;;
  esac
  PARENT="$(dirname "$PARENT")"
done
(
  set -e
  ulimit -c 0
  ulimit -t 120
  ulimit -f 2097152
  env -i HOME="$PWD/runtime-test-scratch" TMPDIR="$PWD/runtime-test-scratch" \
    PATH=/usr/bin:/bin JAINE_BYOK_INHERITED_SANDBOX=1 \
    JAINE_BYOK_MODEL_PORT="$TEST_PORT" /usr/bin/sandbox-exec -p \
    "(version 1)(allow default)(deny network*)(allow network-inbound (local ip \"localhost:$TEST_PORT\"))(allow network-outbound (remote ip \"localhost:$TEST_PORT\"))(deny file-read* (subpath \"/Users\"))(allow file-read-metadata)(allow file-read* (subpath \"$PWD\"))(allow file-read* (literal \"$TEST_BIN\"))(deny file-write*)(allow file-write* (subpath \"$PWD/runtime-test-scratch\"))(allow file-write* (literal \"/dev/null\"))$PARENTS" \
    "$TEST_BIN" --exact copilot::tests::byok_inherited::real_byok_two_sessions_inherited_sandbox --ignored --nocapture
)
```

`ulimit -t` is CPU time per process, not wall-clock time; no memory limit is
assumed. An external supervisor should limit the probe's total wall-clock time.

The fixture requires `EPERM` when connecting to another port on `127.0.0.1` and
to `127.0.0.2` on the chosen port. These two local refusals do not prove that
external destinations are denied; review the profile too. The environment
marker is a statement of intent, not proof that the sandbox is active. If the
sandbox, the refusal checks or the file policy do not work, **stop**; never run
unprotected.

## Timeout and clean-up

The fixture has an overall asynchronous timeout of 120 seconds, 45 seconds per
CLI message and at most 64 KiB per model request. On normal completion it checks
that every created CLI process group is gone and the state is empty, and removes
the sessions and its unique `byok-inherited-<UUID>` directory. On panic or
timeout a guard tries to stop the model server, signal only the created process
groups (with the same one-shot marker as the runtime's test guard), clear the
sessions and delete the directory.

Drop clean-up is best effort: it does not wait for the whole process group and
does not run on a forced exit or crash. Processes that leave the group are not
handled, and a numeric PID/PGID can be reused. Afterwards, especially after a
timeout or warning, stop only the probe's identified remaining processes and
delete only its own `byok-inherited-<UUID>` directory. The local model port does
not authenticate clients; run the probe on a trusted host without other clients.
