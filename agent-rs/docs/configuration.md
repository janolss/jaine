# Configuration

## Where configuration is read from

Environment variables that are already set take precedence. The agent then reads
**only the first** `.env` file it finds, in this order:

1. the working directory,
2. next to the executable,
3. `agent-rs/` for binaries built there,
4. the user configuration directory (see [directories](#directories)).

Files are never merged. An unreadable or invalid file stops the start; the agent
does not fall back to the next one. Make sure the working directory is trusted,
since its `.env` wins.

`jaine-agent web` reads no `.env` at all; see [web mode](#web-mode).

`jaine-agent setup` creates a configuration interactively: choose the bundled
modelM8 or an existing HTTP server, enter the 2c8 backend URL and API key for
the bundled mode (the key is not echoed), and an Ollama model. It generates a
new agent token and writes `.env` to the user configuration directory as a
[private file](storage.md#private-storage-on-each-system) (macOS mode `0600` in a
`0700` directory; Windows a protected DACL). It works on macOS and Windows. It
never overwrites an existing file, does not test connections and warns if a file
with higher priority exists. Copy the generated `AGENT_TOKEN` to the plugin's configuration.

## Environment variables

### Agent

| Variable | Default | Meaning |
|---|---|---|
| `PORT` | `8787` | Listening port on `127.0.0.1`. |
| `AGENT_TOKEN` | required for manual startup | Use a unique random token. Empty values, whitespace, non-printable or non-ASCII characters, more than 4096 bytes and `dev-change-me` are rejected. Generate with `python3 -c "import secrets; print(secrets.token_hex(32))"` or run setup. |
| `JAINE_CORS_ORIGIN` | unset | One exact, canonical HTTP(S) origin allowed to call the API from a browser, e.g. `http://127.0.0.1:3000`. See [CORS](#cors). |
| `RUST_LOG` | `info` | Log filter. See [diagnostics](diagnostics.md#logging). |

### Model

| Variable | Default | Meaning |
|---|---|---|
| `USE_LLM` | `true` | `false`, `0` or `no` turns off all model calls (rule-based mode; only repository lists). |
| `OLLAMA_BASE_URL` | `http://localhost:11434` | Ollama server. |
| `OLLAMA_MODEL` | `gemma4:12b-mlx` on macOS arm64, `gemma3:12b` elsewhere (the MLX build only exists on Apple silicon) | Default model for new sessions. |
| `OLLAMA_TIMEOUT_MS` | `900000` | Timeout per Ollama request, including loading the model. Long on purpose: local models are slow and G1 analysis is a batch job. |
| `JAINE_IMS_INFERENCE` | Unset | Optional JSON with IMS timeout and context reporting overrides by provider and model. |
| `JAINE_IMS_TOOLS` | Unset | `full` loads every modelM8 tool into IMS requests, to compare with the selection by phase. |
| `JAINE_DEBUG_LOG` | Off | `1` writes operation names, timestamps, selected numeric metrics and hashed correlation IDs to `debug.log`. See [diagnostics](diagnostics.md#what-a-request-holds). |
| `JAINE_DEBUG_LOG_FULL` | Off | With `JAINE_DEBUG_LOG=1`, enables content logging for the first 15 minutes after manual launch. May include sensitive text. The tray clears this option. |
| `MAX_TOOL_ROUNDS` | `6` | Tool rounds per turn in the tool loop (12 in web mode; doubled for Copilot). |
| `SOURCE_GROUNDED` | `true` | `false` uses the generic tool loop instead of the source-grounded mode. See [chat](chat.md#the-three-answering-paths). |

### modelM8

| Variable | Default | Meaning |
|---|---|---|
| `MODELM8_TRANSPORT` | `http` | `http`, `stdio` or `bundled`. |
| `MODELM8_URL` | `http://127.0.0.1:3028/mcp` | Streamable HTTP endpoint (transport `http`). |
| `MODELM8_COMMAND` | – | Absolute path to a trusted launcher (transport `stdio`). Ignored for `bundled`. |
| `MODELM8_TIMEOUT_MS` | `60000` | Timeout for initialisation and each tool call. |
| `TWO_C8_BASE_URL`, `TWO_C8_API_KEY` | – | 2c8 backend and key, passed to a STDIO/bundled modelM8 process. |
| `KNOWLEDGE_DIR`, `TWO_C8_ALLOW_*`, `TWO_C8_WRITE_*` | – | modelM8's own settings, passed through to the process. See modelM8's documentation. |
| `JAINE_WEB_MODELM8_KEY` | `false` | Let the user enter the 2c8 API key in the web UI. See [web key mode](#2c8-key-entered-in-the-web-ui). |

### Sessions

| Variable | Default | Meaning |
|---|---|---|
| `JAINE_PERSIST_SESSIONS` | `false` | Save sessions to disk. See [storage](storage.md#sessions). |
| `JAINE_EXTENDED_SESSION_HISTORY` | `false` | Keep up to 256 messages per session instead of 16. Requires persistent sessions. |

Both accept only `true` or `false`.

### Copilot

All Copilot settings are off by default and only apply outside `jaine-agent web`.

| Variable | Meaning |
|---|---|
| `JAINE_COPILOT_CHAT` | `true` enables the Copilot providers. |
| `JAINE_COPILOT_2C8` | `true` additionally enables the experimental Copilot 2c8 provider. |
| `JAINE_COPILOT_CLI` | Absolute path to the trusted Copilot CLI 1.0.117. Defaults to the distribution's `copilot/bin/copilot` (`copilot\bin\copilot.exe` on Windows). Only the one pinned build for the platform is accepted, by SHA-256 of the program file: macOS arm64 `154302a5260fa6970b9ff5e887bf3fbc37b42363ac2ba8a9b8ecd99ed261a13a`, Windows x64 `2cb31175c781ab41a46ae6916c7332d9f05dca3fe298aaa29c8b71b7e11b9734`. It is checked at start and before every use, and a platform without a pinned hash never accepts a CLI. The folder it is in must also be one that others cannot write to. |
| `JAINE_COPILOT_STATE` | Absolute path to an existing private directory (see [private storage](storage.md#private-storage-on-each-system)): macOS owned by the agent user, mode at most `0700`, no extended ACL, no symlinks in the path, parents owned by root or the agent user without group/world write; Windows owned by the agent user with a DACL that allows only the user, `SYSTEM` and `Administrators`, and no symbolic link or junction in the path. |
| `JAINE_COPILOT_MODEL` | Default model name the account may use. |
| `JAINE_COPILOT_TOKEN` | GitHub token with Copilot access for the *server token* option. Can be left out if every user enters their own PAT. Set it in the process environment, not in source. |
| `JAINE_COPILOT_TIMEOUT_MS` | 1000–300000, default 120000. |

A personal access token (PAT) entered in the advanced web UI is sent to the
agent only from `127.0.0.1` with matching `Host` and `Origin`, in the
`X-JAIne-Copilot-PAT` header, at session creation and on every turn. The agent
keeps only a process-local checksum between turns; neither PAT nor checksum is
saved in session snapshots. A PAT session can never fall back to the server
token, and a server-token session cannot use a PAT. The Copilot CLI documents a
fine-grained PAT with the *Copilot Requests* permission.

### Codex

Codex is off and hidden by default. Enable it explicitly in the tray settings,
then sign in with a ChatGPT account. The choice is stored privately and takes
effect for subsequent requests. Disabling while a Codex request or sign-in is
running is refused; stop it or wait for it to finish first. `JAINE_CODEX_ENABLED=false` additionally
disables it; an environment variable cannot enable it without the saved choice.
`JAINE_CODEX_CLI` optionally selects an absolute executable path; only the
pinned Codex CLI 0.169.0 for macOS arm64 or Windows x64 is accepted. Otherwise
the bundled `codex/bin/codex` (`codex.exe` on Windows) is used. The binary and
its parent directories are checked before every start. Login state, HOME,
working directory and cache are isolated under the agent's private data folder.

Codex runs with read-only sandbox, approval policy `never`, web search and the
shell feature disabled. These settings do not prove that every built-in tool is
disabled. JAIne aborts a turn when it detects an own-tool event, but detection
can happen after a side effect. Codex is consequently not stable for IMS and
must be activated only after accepting this limitation. In particular the pinned
App Server's read-only policy does not restrict filesystem reads to the private
working directory; isolation of `HOME` is not a filesystem sandbox.
On Windows JAIne requires the Codex Windows sandbox to report `ready` before a
model turn. If it is not configured or needs updating, use *Förbered
Windows-sandlådan* in the tray and confirm the local setup. JAIne requests the
unelevated setup; if it fails, the model turn remains blocked.

## modelM8 transports

- **`http`** (default): the agent opens a new MCP connection per tool call to
  `MODELM8_URL` and uses its static tool list.
- **`stdio`**: the agent starts `MODELM8_COMMAND`, performs the MCP handshake and
  takes tools and schemas from the server, filtered by its read policy. All
  sessions share the process. The working directory is the launcher's directory.
- **`bundled`**: like `stdio`, but uses the modelM8 shipped in the distribution,
  found relative to the agent executable. Before starting, the agent checks the
  manifest's platform, STDIO support and exact JAIne version requirement; a
  missing launcher or incompatible manifest stops the start. The bundled modelM8
  does not read a `.env` itself.

The modelM8 process gets a restricted environment. On macOS that is
`PATH=/usr/bin:/bin` and `NODE_ENV=production`; on Windows `NODE_ENV=production`
and only the system variables Node and Winsock need (`SystemRoot`, `windir`,
`SystemDrive`, `ComSpec`, `PATHEXT`, `NUMBER_OF_PROCESSORS`,
`PROCESSOR_ARCHITECTURE`, and a `PATH` of the Windows system folders). From the
agent's environment only `TWO_C8_BASE_URL`, `TWO_C8_API_KEY`, `KNOWLEDGE_DIR` and
modelM8's `TWO_C8_ALLOW_*` and `TWO_C8_WRITE_*` settings are passed on. Its stderr
is discarded.

The bundled modelM8 is started without a shell: on Unix its `modelm8/bin/modelm8`
script, on Windows the bundled `modelm8\runtime\node.exe` with
`modelm8\app\dist\index.js` (unless the package's `manifest.json` declares a
`launch` command, which must stay inside the modelM8 folder). A `MODELM8_COMMAND`
for the `stdio` transport may be an `.exe`; a `.cmd` or `.bat` file is started
without arguments. On Windows each modelM8 process runs in its own job object, so
that stopping it ends its child processes too.

If the process or connection dies, the agent tries to restart it at most three
times with 1, 2 and 4 seconds' delay. After 60 seconds of stable operation a new
series of attempts is allowed. When the limit is reached the agent must be
restarted. An interrupted tool call is reported as failed and never repeated
automatically. `/health` reports the state under `modelm8Process`: `state`
(`awaiting_key`, `starting`, `running`, `disconnected`, `restarting`,
`stopping`, `failed` or `stopped`), `restartAttempts` and `lastError`.

## 2c8 key entered in the web UI

An opt-in for local single-user installations:

```dotenv
MODELM8_TRANSPORT=bundled
JAINE_WEB_MODELM8_KEY=true
JAINE_PERSIST_SESSIONS=false
TWO_C8_BASE_URL=https://example.com/mt-backend
# Fill this in with a freshly generated private value
AGENT_TOKEN=
```

The backend must be HTTPS without credentials, query or fragment; plain HTTP is
allowed to a numeric loopback address. The agent starts without modelM8 and
rejects chats that need 2c8 until a user enters the key through
`POST /v1/modelm8/api-key` (the advanced web UI's *Starta med 2c8-nyckel*).
`202` means the start was requested, not that 2c8 authentication succeeded.

The key is held in memory and in the modelM8 process environment only, never
logged or written to disk by this flow. Only one start is accepted per agent
process; to change the key, restart the agent. `POST /v1/modelm8/stop` stops the
locally managed modelM8 for all sessions; reconnecting needs an agent restart.

## Web mode

`jaine-agent web` ignores `.env` and builds its configuration itself:

- random port and token; the link printed in the terminal (and opened in the
  default browser, with `open` on macOS and `ShellExecute` on Windows) is
  `http://127.0.0.1:<port>/simple/#<token>`;
- bundled modelM8, started with the [saved 2c8 settings](storage.md#2c8-settings)
  if there are any, otherwise when the user connects in the web UI's settings;
- Ollama at `http://127.0.0.1:11434` unless `OLLAMA_BASE_URL` is set, model from
  `OLLAMA_MODEL`, `MAX_TOOL_ROUNDS` 12;
- Copilot through the bundled CLI with interactive GitHub login and the private
  state directory `<data>/copilot-web`;
- the operator's `TWO_C8_WRITE_*` variables still apply if set;
- no session persistence; the user can save chats instead;
- the address and token are written to [`agent.json`](storage.md#agentjson) so
  that the plugin can find the agent.

It needs the distribution layout (bundled modelM8 and Copilot CLI next to
`bin/`).

Two options are for programs that supervise the agent, such as the
[tray app](../../tray/README.md):

- `jaine-agent web --no-browser`, or the environment variable
  `JAINE_NO_BROWSER=1` (any non-empty value), does not open the browser. The
  link is still printed.
- `jaine-agent web --stop-on-stdin-close` ends the agent cleanly (removing
  `agent.json` and stopping modelM8 and Copilot) when its standard input reaches
  end of file. A supervising app that has no console (the tray app on Windows)
  stops the agent by closing its stdin, and if that app dies the operating system
  closes the pipe and the agent ends itself instead of being left behind.

Each flag may be given at most once, in either order.

The agent also stops on Ctrl+C. On macOS it stops on `SIGTERM` and, in web mode,
`SIGHUP`, so closing the terminal window stops it. On Windows it stops on Ctrl+C,
Ctrl+Break, closing the console window, logging off and shutting down.

## Directories

Configuration and user data are kept apart from the installation.

| OS | Configuration | Data |
|---|---|---|
| macOS | `~/Library/Application Support/JAIne/Config/.env` | `~/Library/Application Support/JAIne/Data/` |
| Windows | `%APPDATA%\JAIne\.env` | `%LOCALAPPDATA%\JAIne\Data\` |
| Linux (CI only) | `${XDG_CONFIG_HOME:-~/.config}/jaine/.env` | `${XDG_DATA_HOME:-~/.local/share}/jaine/` |

On Windows the configuration is under `%APPDATA%` (roaming) and the data under
`%LOCALAPPDATA%` (machine-local), in a `Data` subfolder so that it does not mix
with the files of the tray app's installer, which uses `%LOCALAPPDATA%\JAIne`.

Only absolute paths are used; relative or empty XDG values (and relative `HOME`, `APPDATA` or `LOCALAPPDATA`) are ignored. Without
an opt-in that needs it, the agent creates no user directories at start. See
[storage](storage.md) for what is kept in the data directory.

## CORS

Browsers cannot read agent responses from other origins by default, and requests
needing a CORS preflight are refused. Plain HTTP clients such as the plugin are
not affected. For a trusted separate web client, set `JAINE_CORS_ORIGIN` to its
exact canonical origin. Only one origin is supported; `*`, `null`, paths,
credentials and non-canonical values are rejected at start.

CORS is a browser protection, not authentication. A trusted origin gets the same
permissions as the token. The `Host` check applies only to the web UI assets and
is not a general DNS-rebinding protection for API clients.


### IMS inference deadlines

Set `JAINE_IMS_INFERENCE` in the agent process environment. Each model inherits its provider defaults and may override individual fields.

```json
{
  "ollama": {
    "defaults": { "totalMs": 900000 },
    "models": {
      "inkling-2-mini:26b-a5b-nvfp4": { "contextLimit": 65536 }
    }
  }
}
```

- `totalMs` bounds model waiting and the optional retry together for one IMS iteration. The default comes from `OLLAMA_TIMEOUT_MS` for Ollama. Other providers have a 15-minute IMS cap in addition to their own transport or planner limits. Ollama connections also have a 30-second connection deadline.
- `firstResponseMs` limits waiting for response body data. In adapters that deliver only a complete reply, this limits waiting for the reply. `idleMs` applies after body data has been observed and measures the time between observed data chunks. Both are opt-in. A buffered reply can be silent while inference is progressing.
- `contextLimit` is the operator's statement of the context window. It does not configure the model; the [context budget](diagnostics.md#context-budget) uses it when the provider reports no limit of its own. Missing measurements appear as null. What the provider itself reports is described in [diagnostics](diagnostics.md#context-limits).
- IMS retries a temporary unavailable or rate-limit error once when the iteration has time left. A deadline or persistent provider error leaves the run blocked at its saved state. Fortsätt starts reconciliation before new work. Stopping cancels the local provider wait. An already dispatched write remains subject to write-outcome tracking and read-back.

## Ollama response limits

The client counts incoming bytes even without Content-Length. A response may
contain at most 32 MiB, an individual stream line 4 MiB and a chat HTTP error
body 64 KiB. An oversized response ends that request. Check the configured
endpoint and reduce output or tool-result sizes before retrying.
