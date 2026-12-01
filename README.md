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
| Agent | [`agent-rs/`](agent-rs/README.md) | Rust HTTP service with the chat API, the model providers, the tool loop, local storage and two built-in web UIs. |
| Plugin | [`plugin/`](plugin/README.md) | Extension Framework (OSGi) bundle that adds a **JAIne** chat sidebar to Modeling Tool. |
| Background | [`docs/`](docs/) | Original architecture sketch, PoC plan and tool notes. |

## Getting started

**Try it on a Mac:** download the macOS distribution, unpack it and start
*Starta JAIne.command*. It opens the agent's simple web UI, where you choose a
model provider, connect to 2c8 with an API key and chat. See
[the distribution guide](agent-rs/DISTRIBUTION.md).

**Develop:** start modelM8 (for example as an HTTP server on
`http://127.0.0.1:3028/mcp`) and Ollama, then run the agent from source:

```bash
cd agent-rs
cp .env.example .env   # set AGENT_TOKEN and the modelM8/Ollama settings
cargo run --release
```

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
