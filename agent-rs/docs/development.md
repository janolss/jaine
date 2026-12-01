# Development

## Tests

```bash
cd agent-rs
cargo test
cargo clippy --all-targets -- -D warnings
node --test web/app.test.cjs web/simple.test.cjs
python3 -m unittest discover -s scripts -p 'test_*.py'
python3 scripts/integration_setup.py
```

The tests use synthetic Ollama, MCP and 2c8 doubles. They do not exercise a real
model's interpretation, real 2c8 contracts or real Copilot authentication.

Ignored tests that need extra setup:

| Test | Needs |
|---|---|
| `cargo test packaged_modelm8_stdio_with_mock_backend -- --ignored` | `JAINE_TEST_MODELM8_COMMAND=/abs/path/modelm8/bin/modelm8` (an unpacked modelM8 package). Runs against a simulated 2c8 server. |
| `cargo test packaged_web_key_start_with_local_backend -- --ignored` | Same; tests the web-key start and restart with a synthetic key. |
| `cargo test live_modelm8_process_tools -- --ignored` | `MODELM8_SMOKE_URL=http://127.0.0.1:3028/mcp`, a running read-only modelM8 with access to at least one process model. |
| `cargo test real_runtime_uses_local_model_without_tools_or_cross_session_history -- --ignored` | macOS ARM64 and the real Copilot CLI (below). Uses a local synthetic BYOK model, no GitHub login. |
| `copilot::tests::real_runtime_pat_offline_fails_safely` | macOS ARM64, real Copilot CLI and `sandbox-exec`. See below. |

`cargo test interactive_review_` covers the tool loop's interactive model review
with scripted provider answers.

### Real Copilot CLI tests

Download the official `copilot-darwin-arm64.tar.gz` from
[v1.0.117](https://github.com/github/copilot-cli/releases/tag/v1.0.117), verify
the archive's SHA-256
`081e8b48ef046c7a1d1c1f3178fa0260998c2848fa720b600a27f24840e4f8bc`, and unpack
`copilot` to `agent-rs/runtime-test-scratch/copilot/bin/copilot`. The tests also
verify the binary's hash. Delete the directory afterwards.

`real_runtime_pat_offline_fails_safely` runs JAIne's PAT session flow with a
built-in synthetic PAT inside a `sandbox-exec` profile that denies all network
access and writes outside a test directory. Build the test binary first
(`cargo test --locked --offline --bin jaine-agent --no-run`), then run that exact
binary from `agent-rs` with
`--exact copilot::tests::real_runtime_pat_offline_fails_safely --ignored --nocapture`.
Do not set the internal `JAINE_OFFLINE_PAT_*` variables and do not run other
ignored tests at the same time. An already sandboxed macOS session may refuse
the nested sandbox.

Focused offline tests of the runtime's process-group clean-up:

```bash
cargo test --locked --offline --bin jaine-agent runtime_worker_abort_and_normal_completion_clean_group_and_state
cargo test --locked --offline --bin jaine-agent panicking_fixture_and_cancelled_worker_signal_group_only_once
```

The isolated BYOK runner and the host-loop probe are described in
[`tests/copilot-byok-inherited.md`](../tests/copilot-byok-inherited.md) and
[`tests/copilot-host-loop-probe.md`](../tests/copilot-host-loop-probe.md). The
SDK experiment that preceded the Copilot integration is in
[`experiments/copilot-sdk-offline-probe`](../experiments/copilot-sdk-offline-probe/README.md).

## The locked modelM8 release

`modelm8.lock.json` pins the modelM8 release, platform assets and their SHA-256
(currently `v2.0.5`, for `macos-arm64` and `linux-x64`). The archive is verified
against the checksum **before** unpacking; then the manifest's name, version,
release tag, target platform, STDIO support and exact JAIne version are checked.
The checksum is the trust anchor; there is no signature.

Fetch the locked package locally (Python 3 and `tar`):

```bash
python3 scripts/fetch_modelm8.py /absolute/path/to/new-modelm8-directory [--target linux-x64]
```

When updating the lock, change version, tag, asset names and reviewed SHA-256
together and run the integration tests again. A new agent version can only be
locked after a modelM8 package declares it: the manifest lists exact tested JAIne
versions in `jaine`/`jaineRevision` and `additionalJaine`. modelM8's CI checks a
candidate with `python3 scripts/verify_modelm8_pair.py <dir>`, where `<dir>`
contains only `bin/jaine-agent` and `modelm8/`.

## Building a distribution

On macOS ARM64 or Linux x86_64 with Rust 1.98.1, Python 3 and `tar`:

```bash
python3 scripts/build_distribution.py /absolute/path/to/new-jaine-directory
```

The directory contains the agent, the locked modelM8 with its Node.js runtime,
`DISTRIBUTION.md` as `README.md`, `bin/.env.example`, `modelm8.lock.json`, and on
macOS the verified Copilot CLI with its licence and *Starta JAIne.command*. No
secrets or local `.env` files are copied. Cross-compilation is not supported.

Verification scripts for an unpacked distribution:

- `scripts/verify_distribution.py` — lock, manifest, Copilot CLI, web assets and
  web mode.
- `scripts/verify_grounded_review.py` — an authenticated source-grounded review
  through the bundled modelM8 against synthetic Ollama and 2c8, including a 503
  from the canvas and recovery, and that no synthetic secret reaches API
  responses, provider requests or logs.
- `scripts/verify_web_writes.py` — writes through the bundled modelM8: they need
  the write box and an approval, and are stopped by the operator's deny list.

### Including the plugin

A locally built distribution can include the Modeling Tool plugin:

```bash
./plugin/scripts/build.sh
python3 agent-rs/scripts/build_distribution.py /absolute/path/to/new-jaine-directory \
  --plugin-jar plugin/target/jaine-0.1.0-SNAPSHOT.jar
```

The JAR must be built by `plugin/scripts/build.sh` with the default
configuration. The build checks the allowed JAR entries, manifest, service
declaration and the exact default `jaine.properties`, and writes
`plugin/jaine.jar.sha256`. That catches accidental extra files and personal
settings but does not prove origin. The Extension Framework is never copied.
CI and releases do not include the plugin, because the Extension Framework is
not available there.

## CI and releases

Workflows in `.github/workflows/` run on pushes to `main`, on pull requests to
`main` and on tags:

- **`agent-ci.yml`** (macOS): web tests, script tests, Rust tests and Clippy,
  setup test, distribution build, packaged modelM8 test, archive, unpack and
  verify the distribution, and upload `jaine-macos-arm64` as a build artifact.
- **`agent-linux-ci.yml`** (Ubuntu 24.04): Rust tests and Clippy, and a Linux
  distribution tested against synthetic services. This is a CI check, not a
  supported Linux release.
- **`agent-release.yml`**: a tag `v<version>` matching `Cargo.toml` runs the same
  checks and publishes the macOS ARM64 distribution with its checksum. If the
  release already exists, only missing files are added and existing files must
  match their checksums. The archive is not signed and the plugin is not
  published.
