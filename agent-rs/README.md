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
| `jaine-agent web` | Packaged test mode: random port and token, opens the simple web UI at `/simple/`. Reads no `.env`. Requires the macOS distribution, which bundles modelM8 and the Copilot CLI. |
| `jaine-agent setup` | Interactive first-time configuration; writes a private `.env` in the user configuration directory. |
| `jaine-agent doctor [--ollama \| --modelm8]` | Local configuration check. See [diagnostics](docs/diagnostics.md). |

End users of the macOS package should read [DISTRIBUTION.md](DISTRIBUTION.md),
which is shipped as the package's `README.md`.

## Build and run from source

Rust 1.98.1 or later is required.

```bash
cd agent-rs
cp .env.example .env   # then edit AGENT_TOKEN and the modelM8/Ollama settings
cargo run --release
```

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
| [Web UIs](docs/web-ui.md) | The simple view `/simple/` and the advanced view `/ui/` |
| [Local storage](docs/storage.md) | Sessions, projects, sources, artifacts, saved chats, approval journal |
| [HTTP API](docs/api.md) | Endpoint reference |
| [Diagnostics](docs/diagnostics.md) | `doctor`, logging, how errors from modelM8 are handled |
| [Development](docs/development.md) | Tests, the locked modelM8 release, building a distribution, CI and releases |

## Security model in short

- Every API call except `/health` and the web UI assets requires
  `Authorization: Bearer <AGENT_TOKEN>`. Anyone with the token has full access to
  all sessions, projects and repositories the agent can reach; there is no
  per-user isolation. Use a unique secret token, never the default
  `dev-change-me` (the web UIs refuse to work with it).
- The agent listens on `127.0.0.1` only. That is not a protection against other
  local processes or a stolen token.
- Calls that change 2c8 always need explicit user approval, and only clients that
  can show an approval dialog (the web UIs) can give it. See
  [write approvals](docs/chat.md#write-approvals).
- Chat text, tool results and selected project sources are sent to the chosen
  model provider. With Copilot that means they leave the computer.
