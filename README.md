# JAIne

JAIne is an AI assistant for 2c8 Modeling Tool. A user asks questions about, or
asks for changes to, the process models in a 2c8 repository. A local agent with
its own harness answers using a model of the user's choice, and reads and writes
the models through [modelM8](https://github.com/janolss/modelM8), an MCP server
for the 2c8 Open API that also holds the 2c8 knowledge. What makes JAIne JAIne is
the workflow on top, with the user approving every change.

```mermaid
flowchart LR
  Plugin["Modeling Tool plugin"] -->|HTTP| Flow
  Web["Agent web UI"] -->|HTTP| Flow
  Tray["Tray app"] -.->|starts| Agent

  subgraph Agent["jaine-agent"]
    direction TB
    Flow["Agent and workflow<br/>IMS run, gate, journal"]
    Harness["Harness<br/>tool loop, context, approvals"]
    Adapters["Model adapters"]
    Flow --> Harness --> Adapters
  end

  Adapters --> Model["Ollama, GitHub Copilot<br/>or Codex"]
  Harness ==>|MCP| M8["modelM8<br/>tools, write guard, knowledge"]
  M8 -->|REST| Backend["2c8 backend"]
```

Which modules belong to which layer is described in [layers](docs/layers.md).

| Component | Directory | Description |
|---|---|---|
| Agent | [`agent-rs/`](agent-rs/README.md) | Rust HTTP service with the chat API, the model providers, the tool loop, [IMS runs](agent-rs/docs/ims-run.md), local storage and its built-in web UI. |
| Plugin | [`plugin/`](plugin/README.md) | Extension Framework (OSGi) bundle that adds a **JAIne** chat sidebar to Modeling Tool. |
| Tray app | [`tray/`](tray/README.md) | Menu-bar (macOS) and notification-area (Windows) app that starts the agent, holds the 2c8 and Copilot settings and updates itself. |
| Background | [`docs/`](docs/) | Architecture, layers, PoC plan and tool notes. |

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
cp .env.example .env   # edit the modelM8/Ollama settings and fill in AGENT_TOKEN
python3 -c "import secrets; print(secrets.token_hex(32))"  # generate a private token
cargo run --release
```

On Windows use `Copy-Item .env.example .env` in PowerShell. Building and testing
on each system is described in the
[development guide](agent-rs/docs/development.md).

Build the plugin and install it in Modeling Tool as described in the
[plugin README](plugin/README.md). Give the plugin the same token as the agent.

## Repository conventions

- All code, comments, commit messages, pull requests and documentation are in
  English.
- Text that users see in the plugin and the web UIs, and error messages the UIs
  show as they are, are in Swedish.
