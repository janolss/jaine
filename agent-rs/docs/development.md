# Development

JAIne is developed for macOS (Apple silicon) and Windows (x64). Linux only
runs as a CI check. Everything below that is not marked for one system works on
both.

## Building and testing on each system

Required on both: Rust 1.100.0 (`rustup toolchain install 1.100.0`), Node.js (the
web client tests) and Python 3. The toolchain is pinned in the CI workflows; the
tray app uses Rust 1.100.0.

**macOS (Apple silicon).** Xcode command line tools. `python3` is on the path.

```bash
cd agent-rs
cargo test
cargo clippy --all-targets -- -D warnings
node --test web/simple.test.cjs web/ims-run.test.cjs
python3 -m unittest discover -s scripts -p 'test_*.py'
python3 scripts/check_platform_boundary.py
cargo build && python3 scripts/integration_setup.py
```

**Windows (x64).** Use the MSVC toolchain (`x86_64-pc-windows-msvc`, with the
Visual Studio C++ build tools). The release build links the C runtime statically
(`agent-rs/.cargo/config.toml`), so users need no Visual C++ redistributable. The
TLS library (`aws-lc-sys`, through `reqwest` and `rustls`) assembles with NASM, so
the CI job installs it (`choco install nasm`); CMake is also used and is present
on the GitHub `windows-2025` runner. Use `python` instead of `python3` in
PowerShell. The interactive setup test drives a pseudo-console and needs
`python -m pip install pywinpty`; without it that test is skipped.

```powershell
cd agent-rs
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
node --test web/simple.test.cjs web/ims-run.test.cjs
python -m unittest discover -s scripts -p "test_*.py"
python scripts/check_platform_boundary.py
cargo build; python scripts/integration_setup.py
```

Line endings: the repository's `.gitattributes` keeps text files on LF and the
Windows scripts (`*.cmd`, `*.ps1`) on CRLF whatever `core.autocrlf` says. Tests
compare the packaged `jaine.properties` byte for byte and would fail on CRLF.

The tests use synthetic Ollama, MCP and 2c8 doubles. They do not exercise a real
model's interpretation, real 2c8 contracts or real Copilot authentication. Tests
that cannot pass on Windows yet are marked
`#[cfg_attr(windows, ignore = "W-...")]` with a reason; the Windows CI job lists
them at the end.

The scripts that start the agent (`verify_distribution.py` and the other
`verify_*` scripts) do not rely on a Unix shell or a stubbed `open`: they set
`JAINE_NO_BROWSER=1`, use `scripts/proc.py` to start, stop (Ctrl+Break on
Windows, `SIGTERM` elsewhere) and clean up processes, and take the target from
`scripts/platforms.py`.

Ignored tests that need extra setup:

| Test | Needs |
|---|---|
| `cargo test packaged_modelm8_stdio_with_mock_backend -- --ignored` | `JAINE_TEST_MODELM8_COMMAND=/abs/path/modelm8/bin/modelm8` (an unpacked modelM8 package; `C:\abs\path\modelm8\bin\modelm8.cmd` on Windows). Runs against a simulated 2c8 server. |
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
(currently `v6.0.0`, for `macos-arm64`, `linux-x64` and `windows-x64`). JAIne 0.8.0 needs modelM8 6.0.0 (for `check_titles`; `find_duplicate_objects` `find_duplicate_objects`, `merge_duplicate_objects` and `merge_duplicate_documents`; `describe_model` and searches across every model type came in 4.2.0; `list_repository_items` came in 4.1.0 and the rest in 4.0.0): the IMS workflow requires its `get_write_scope` write configuration and process identity and its activity index, and its tool list matches `READ_ONLY_TOOL_NAMES` and `scripts/verify_web_writes.py`. `fetch_modelm8.py` already accepts a `.zip` Windows package for `windows-x64` and `windows-arm64`. The archive is verified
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

On macOS ARM64 or Windows x64 (and Linux x86_64 for the CI check), with Rust
1.100.0 and Python 3, and on macOS and Linux also `tar`:

```bash
python3 scripts/build_distribution.py /absolute/path/to/new-jaine-directory
```

```powershell
python scripts/build_distribution.py C:\absolute\path\to\new-jaine-directory
```

The script picks the target from the computer it runs on (`macos-arm64`,
`windows-x64` or `linux-x64`; the table is `scripts/platforms.py`), and
cross-compilation is not supported. The directory contains the agent, the locked
modelM8 with its Node.js runtime, `DISTRIBUTION.md` as `README.md`,
`bin/.env.example`, `modelm8.lock.json`, and on macOS and Windows the verified
Copilot CLI with its licence and the start file (*Starta JAIne.command* from
`packaging/macos`, *Starta JAIne.cmd* from `packaging/windows`). No secrets or
local `.env` files are copied. On Windows it also checks that no path inside the
package is longer than 200 characters.

`--archive <file>` also writes a deterministic archive of the directory and
`<file>.sha256`: `.tar.gz` for macOS and Linux, and `.zip` for Windows (written
with Python's `zipfile`, not `tar`). The archive's single top-level entry is the
distribution directory's own name, for example `jaine-windows-x64`.

```powershell
python scripts/build_distribution.py "$env:RUNNER_TEMP\jaine-windows-x64" `
  --plugin-jar plugin.jar --archive "$env:RUNNER_TEMP\jaine-windows-x64.zip"
```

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

A distribution can include the Modeling Tool plugin. Build the plugin first
(Java 21 and Maven; see the [plugin README](../../plugin/README.md#build)), then
pass the JAR:

```bash
./plugin/scripts/build.sh
python3 agent-rs/scripts/build_distribution.py /absolute/path/to/new-jaine-directory \
  --plugin-jar plugin/target/jaine-0.8.0.jar
```

```powershell
.\plugin\scripts\build.ps1
python agent-rs\scripts\build_distribution.py C:\path\to\new-jaine-directory `
  --plugin-jar plugin\target\jaine-0.8.0.jar
```

The JAR must be built by `plugin/scripts/build.sh` (`build.ps1` on Windows) with
the default configuration. The build checks the allowed JAR entries, manifest,
service declaration and the exact default `jaine.properties`, and writes
`plugin/jaine.jar.sha256`. That catches accidental extra files and personal
settings but does not prove origin. The Extension Framework is never copied.
CI builds the plugin against the open Extension Framework JAR it fetches
(`plugin/scripts/fetch-ef.sh` or `fetch-ef.ps1`, checked against a pinned
SHA-256) and includes it in the tested distributions, which the releases publish.

## Platform layer

All operating-system specific code is in `agent-rs/src/platform/`; the rest of the
agent calls it through functions with the same signature on every system. The
modules are:

| Module | What it does |
|---|---|
| `private_fs` | Private files and directories (owner, access list, no links, atomic replace, file lock). See [private storage](storage.md#private-storage-on-each-system). |
| `process` | The environment given to child processes (`env_clear` plus a whitelist per system), process trees (a process group on Unix, a job object on Windows) and `is_alive`. On Windows the agent itself runs in a job object that kills its children when the agent ends. |
| `trust` | Whether a directory is trusted (owner and access list along the whole path) and the SHA-256 check of the Copilot CLI (`trust/pins.rs`, which must agree with `scripts/platforms.py`). |
| `shell` | Opening the browser (`open` on macOS, `ShellExecute` on Windows) and the shutdown signals, including `--stop-on-stdin-close`. |
| `layout` | File names and start commands per system, the home directory (`HOME` or `USERPROFILE`) and the table of targets. |

`scripts/check_platform_boundary.py` is the **platform boundary gate**: it fails
when production code outside `src/platform/` uses `libc`, `std::os::unix`,
`std::os::windows` or `cfg(unix)`/`cfg(windows)`. Test files and `#[cfg(test)]`
blocks are exempt, and an allow-list names the few remaining files with the
reason (currently `setup.rs` and `doctor.rs`). It runs in all three agent CI jobs.
The Unix implementation is POSIX code, so it also builds on Linux; the Windows
implementation uses the `windows-sys` crate and has its own `*_tests.rs` files.

A new operating-system feature goes into the platform layer with both
implementations, not behind a `cfg` somewhere else.

## CI and releases

Workflows in `.github/workflows/` run on pushes to `main`, on pull requests to
`main` and, for the release, on tags:

- **`agent-ci.yml`** (macOS arm64, `macos-15`): web tests, script tests, the
  platform boundary check, Rust tests and Clippy, setup test, plugin build,
  distribution build with the plugin and `--archive`, packaged modelM8 test,
  unpack and verify the distribution (including the check with only the agent and
  modelM8 that modelM8's own CI runs), and upload of `jaine-macos-arm64`.
- **`agent-windows-ci.yml`** (Windows x64, `windows-2025`): the same steps on
  Windows (NASM installed, `cargo fmt --check`, `pywinpty` for the setup test,
  `build.ps1` and `fetch-ef.ps1` for the plugin), producing and testing
  `jaine-windows-x64.zip`, and the upload of `jaine-windows-x64`. Tests that do
  not pass on Windows yet are marked `W-` and listed at the end. **This job has not
  been run yet**, and it needs a modelM8 Windows package before it can build the
  distribution.
- **`agent-linux-ci.yml`** (Ubuntu 24.04): Rust tests and Clippy, the platform
  boundary check and a Linux distribution tested against synthetic services. This
  is a CI check, not a supported Linux release; it catches changes that break the
  Unix code that macOS shares.
- **`tray-ci.yml`** (macOS and Windows, only when `tray/**` changes): lint and
  tests of the tray app, a check that the agent and tray versions agree, a trial
  bundle with a synthetic agent (the macOS bundle must verify with
  `codesign --verify --deep --strict`) and the size of the installer.
- **`agent-release.yml`**: see below.

### Releases and automatic updates

A tag `v<version>` triggers `agent-release.yml`:

1. `scripts/sync_version.py --check --tag <tag>` requires that the tag equals the
   version in `agent-rs/Cargo.toml` and that the tray's version files agree.
   (`python3 scripts/sync_version.py` without options copies the agent's version
   into the tray files.)
2. The two agent workflows above run for the tag; they build and test the
   distributions.
3. The tray jobs (`environment: release`) **download those tested distributions**,
   unpack them into the tray app and build the installers with the Tauri updater
   configuration (`--config src-tauri/tauri.updater.conf.json`, which turns on
   updater artifacts and signatures): `JAIne.app` and `JAIne.dmg` on macOS and the
   NSIS installer on Windows. Both jobs first run
   `tray/scripts/check_updater_key.py`, which fails while the public key in
   `tauri.conf.json` is still the placeholder.
4. `publish_release.py` creates the release and uploads the files, never
   overwriting an existing asset (an existing file must have the same SHA-256).
   With version `V` the assets are `jaine-agent-V-macos-arm64.tar.gz`,
   `jaine-agent-V-windows-x64.zip`, `JAIne_V_aarch64.dmg` (first install on macOS),
   `JAIne_V_aarch64.app.tar.gz` (macOS update) and `JAIne_V_x64-setup.exe` (Windows
   install and update), each with a `.sha256` file, and `latest.json`.
   `latest.json` lists the `darwin-aarch64` and `windows-x86_64` updates with their
   download address and signature; its `pub_date` is the tag commit's time, so a
   re-run gives identical bytes. The `.sig` files are embedded in `latest.json` and
   not uploaded.

The tray app (macOS and Windows) checks
`https://github.com/janolss/jaine/releases/latest/download/latest.json` 30 seconds
after start and then every 6 hours, verifies the signature of the download against
the public key in its configuration, stops the agent and installs the update. See
the [tray app](../../tray/README.md#updates).

**The updater key.** Updates are signed with JAIne's own Tauri updater key (not a
code-signing certificate). A human generates it once:

```bash
cd tray
npm ci
npm run tauri signer generate -- -w ~/jaine-updater.key
```

1. Put the **public** key (the printed string or the `.pub` file's content) in
   `plugins.updater.pubkey` in `tray/src-tauri/tauri.conf.json` and commit it.
2. In the GitHub repository settings, create the **environment `release`** and add
   the secrets `TAURI_SIGNING_PRIVATE_KEY` (the private key) and
   `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Only the tray jobs of the release
   workflow use that environment.
3. Keep an offline backup of the private key and password. If the key is lost,
   installed apps cannot update themselves and users must install the next
   version by hand. If it leaks, replace it in a version that users install by
   hand.

**Unsigned packages.** There is no Apple Developer ID, notarisation or
Authenticode signature; the Tauri signature protects the updates. The macOS bundle
is signed *ad hoc* (`bundle.macOS.signingIdentity` is `-`), which Apple silicon
needs to run it at all but does not identify a publisher. So the **first
install** needs a step from the user: on macOS the downloaded `.dmg` or app is
stopped by Gatekeeper (use *Open Anyway* in System Settings, Privacy & Security,
or `xattr -dr com.apple.quarantine JAIne.app`), and on Windows SmartScreen says
*Windows protected your PC* (*More info*, then *Run anyway*). Updates that the tray
app downloads itself carry no quarantine mark or Mark-of-the-Web, so they run
without that question. A standard (non-administrator) macOS account may not be
able to replace `/Applications/JAIne.app`; the tray app then shows the error with
a link to the release page. Downgrading is not supported: to withdraw a broken
release, publish a new, higher version.

### Building the tray app

See the [tray app](../../tray/README.md#build). In short: `tray/scripts/build.sh`
on macOS (agent distribution, then `JAIne.app` and `.dmg`) and
`tray\scripts\build.ps1` on Windows (then the NSIS installer in
`tray\src-tauri\target\release\bundle\nsis`). Both build the plugin too unless
`SKIP_PLUGIN=1` or `PLUGIN_JAR=<jar>` is set. Tests:
`cd tray && npm run lint && npm test`.

### Known limitations

- The Windows CI job and the manual test matrix on real macOS and Windows
  computers have not been run yet.
- The Windows distribution and the Windows release files wait for a modelM8
  Windows package.
- The tray app's Windows location of the Modeling Tool `ext` folder is assumed
  and not confirmed.

## Local storage measurements

From the agent directory, run the opt-in measurements on an idle machine.

```sh
cargo +1.100.0 test --locked measure_storage -- --ignored --nocapture --test-threads=1
```

Each case warms up five times and reports median and p95 in microseconds
for 100 samples. Compare the same build profile and disk on both revisions.

- Session writes include the writer acknowledgement and file sync. Small records
  are updated beside 1, 16 and 48 MiB of unrelated synthetic data.
- IMS queries read the first 25 summaries from an in-memory SQLite fixture with
  10, 100 and 1,000 runs that share a creation timestamp.
- Web history lists cached summaries after 1, 50 and 500 chats of 256 turns.
  The last case also checks that only 50 associations remain.

These timings exclude HTTP, concurrent workload and provider inference. They
are diagnostics without pass/fail latency thresholds. Use the same scenarios
under concurrent load when tuning queueing or changing the storage format.
