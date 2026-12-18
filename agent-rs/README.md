# jaine-agent

The JAIne agent is a local HTTP service written in Rust. It receives chat
messages from the Modeling Tool plugin or its own web UI, asks a language model
(Ollama or GitHub Copilot) what to do, and reads or changes 2c8 models through
[modelM8](https://github.com/janolss/modelM8) over MCP.

```
plugin / web UI ──HTTP──▶ jaine-agent ──MCP──▶ modelM8 ──REST──▶ 2c8 Open API
                              │
                              └──▶ Ollama or Copilot CLI
```

## Ways to run it

| Command | What it does |
|---|---|
| `jaine-agent` | Starts the agent API on `127.0.0.1:$PORT` (default 8787) using `.env` and environment variables. |
| `jaine-agent web [--no-browser] [--stop-on-stdin-close]` | Packaged mode: random port and token, opens the simple web UI at `/simple/`. Reads no `.env`. Requires a distribution (macOS or Windows), which bundles modelM8 and the Copilot CLI. `--no-browser` (or `JAINE_NO_BROWSER=1`) does not open the browser; `--stop-on-stdin-close` ends the agent cleanly when its standard input closes, for supervising apps such as the [tray app](../tray/README.md). |
| `jaine-agent setup` | Interactive first-time configuration; writes a private `.env` in the user configuration directory. |
| `jaine-agent doctor [--ollama \| --modelm8]` | Local configuration check. See [diagnostics](docs/diagnostics.md). |

End users of the macOS or Windows package should read
[DISTRIBUTION.md](DISTRIBUTION.md), which is shipped as the package's
`README.md`.

## Supported platforms

| Platform | Status |
|---|---|
| macOS arm64 | Supported; built, tested and released. |
| Windows x64 | Supported; built, tested and released. |
| macOS x64, Windows arm64 | Listed in the platform tables but not supported: no verified Copilot CLI hash and no modelM8 package yet. |
| Linux x64 | Only a CI check (`agent-linux-ci.yml`) that keeps the Unix code shared with macOS healthy. No release, no Copilot CLI, no start file. |

All operating-system specific code lives in `src/platform/`
(`private_fs`, `process`, `trust`, `shell`, `layout`); the rest of the agent
calls it through platform-neutral functions. A CI check enforces that
([development](docs/development.md#platform-layer)).

## Build and run from source

Rust 1.100.0 or later is required. On Windows, use the MSVC toolchain
(`x86_64-pc-windows-msvc`) and see
[development](docs/development.md#building-and-testing-on-each-system) for the
extra tools.

```bash
cd agent-rs
cp .env.example .env   # then edit AGENT_TOKEN and the modelM8/Ollama settings
cargo run --release
```

In PowerShell, copy the example with `Copy-Item .env.example .env`.

For a development setup with a separate modelM8 HTTP server, start modelM8 on
`http://127.0.0.1:3028/mcp` and Ollama on `http://localhost:11434` first.
Run only one agent per port.

Smoke test:

```bash
curl -s http://127.0.0.1:8787/health
curl -s -H "Authorization: Bearer $AGENT_TOKEN" -H "Content-Type: application/json" \
  -d '{"message":"list repositories","context":{"repositoryId":"<repository-uuid>"}}' \
  http://127.0.0.1:8787/v1/chat
```

## Documentation

| Document | Contents |
|---|---|
| [Configuration](docs/configuration.md) | `.env` lookup, environment variables, modelM8 transports, directories, CORS |
| [Chat behaviour](docs/chat.md) | Source-grounded mode, tool loop, providers, Copilot modes, write approvals, cancelling, progress |
| [Web UI](docs/web-ui.md) | The browser interface at `/simple/`: chat, project library, run page, notices |
| [IMS runs](docs/ims-run.md) | Building a management system from a folder of sources: phases, decisions, write mandate, delivery check |
| [Local storage](docs/storage.md) | Sessions, projects, sources, artifacts, IMS runs and source manifests, saved chats, approval journal, and the private-storage rules on macOS and Windows |
| [HTTP API](docs/api.md) | Endpoint reference |
| [Diagnostics](docs/diagnostics.md) | `doctor`, logging, how errors from modelM8 are handled |
| [Development](docs/development.md) | Building and testing on macOS and Windows, the platform layer, the locked modelM8 release, building a distribution, CI and releases |
| [Distribution guide](DISTRIBUTION.md) | Installing the macOS and Windows packages, directories, troubleshooting, known limitations |

## Security model in short

- Every API call except `/health` and the web UI assets requires
  `Authorization: Bearer <AGENT_TOKEN>`. Anyone with the token has full access to
  all sessions, projects and repositories the agent can reach; there is no
  per-user isolation. Manual startup requires a private token. Run `jaine-agent setup`
  to generate one. Web mode generates a fresh token on every start.
- The agent listens on `127.0.0.1` only. That is not a protection against other
  local processes or a stolen token.
- Calls that change 2c8 always need explicit user approval, and only clients that
  can show an approval dialog (the web UIs) can give it. See
  [write approvals](docs/chat.md#write-approvals).
- Chat text, tool results and selected project sources are sent to the chosen
  model provider. With Copilot that means they leave the computer.
