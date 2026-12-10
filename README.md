# JAIne

JAIne is an AI assistant for 2c8 Modeling Tool. A user asks questions about, or
asks for changes to, the process models in a 2c8 repository; a local agent
answers by reading and writing the models through
[modelM8](https://github.com/janolss/modelM8), an MCP server for the 2c8 Open API.

```
Modeling Tool plugin ─┐
                      ├─HTTP─▶ jaine-agent ──MCP──▶ modelM8 ──REST──▶ 2c8 backend
agent web UI ─────────┘             │
                                    └──▶ Ollama or GitHub Copilot
```

| Component | Directory | Description |
|---|---|---|
| Agent | [`agent-rs/`](agent-rs/README.md) | Rust HTTP service with the chat API, the model providers, the tool loop, [IMS runs](agent-rs/docs/ims-run.md), local storage and its built-in web UI. |
| Plugin | [`plugin/`](plugin/README.md) | Extension Framework (OSGi) bundle that adds a **JAIne** chat sidebar to Modeling Tool. |
| Tray app | [`tray/`](tray/README.md) | Menu-bar (macOS) and notification-area (Windows) app that starts the agent, holds the 2c8 and Copilot settings and updates itself. |
| Background | [`docs/`](docs/) | Original architecture sketch, PoC plan and tool notes. |

## Supported platforms

JAIne supports **macOS on Apple silicon (arm64)** and **Windows on x64**.
Both are built, tested and released. macOS Intel and Windows on Arm are not
supported yet. Linux is only a CI check that catches regressions in the code
shared with macOS; there is no Linux release. See the
[distribution guide](agent-rs/DISTRIBUTION.md#known-limitations) for what has
not been tried yet.

## Getting started

**Try it (macOS or Windows):** download the distribution for your system from a
release, unpack it and start *Starta JAIne.command* (macOS) or
*Starta JAIne.cmd* (Windows). It opens the agent's simple web UI, where you
choose a model provider, connect to 2c8 with an API key and chat. See
[the distribution guide](agent-rs/DISTRIBUTION.md).

**Tray app (macOS or Windows):** install the tray app from a release (`.dmg`
on macOS, `-setup.exe` on Windows). It starts the agent without a terminal and
updates itself. See the [tray app](tray/README.md).

**Develop:** start modelM8 (for example as an HTTP server on
`http://127.0.0.1:3028/mcp`) and Ollama, then run the agent from source:

```bash
cd agent-rs
cp .env.example .env   # set AGENT_TOKEN and the modelM8/Ollama settings
cargo run --release
```

On Windows use `Copy-Item .env.example .env` in PowerShell. Building and testing
on each system is described in the
[development guide](agent-rs/docs/development.md).

Build the plugin and install it in Modeling Tool as described in the
[plugin README](plugin/README.md). Give the plugin the same token as the agent.

## Plugin and web UIs compared

The agent's simple web UI has moved ahead of the plugin. Most importantly, the
plugin cannot show write approvals, so through the plugin JAIne can only read
from 2c8. See the [plugin README](plugin/README.md#not-supported-yet) for the
full list.

## Repository conventions

- All code, comments, commit messages, pull requests and documentation are in
  English.
- Text that users see in the plugin and the web UIs, and error messages the UIs
  show as they are, are in Swedish.
