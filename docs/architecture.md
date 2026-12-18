# Architecture

JAIne lets a user of 2c8 Modeling Tool (MT) ask an AI agent about the process
models in the open repository, and ask it to change them. The original sketch
from November 2026 aimed for a "light" track: a plain Swing chat in MT talking
HTTP to a separate agent, rather than an embedded web app. That is still the
shape of the system, with the agent's own web UIs added on top.

## Components

| Component | Responsibility |
|---|---|
| **JAIne plugin** (`plugin/`) | Sidebar in MT. Sends chat messages with the open repository as context and shows answers. |
| **JAIne agent** (`agent-rs/`) | HTTP API, sessions, model providers, tool loop and tool policy, write approvals, local storage, web UIs. |
| **Model provider** | Ollama (local) or GitHub Copilot (through the Copilot CLI). |
| **modelM8** | MCP server that wraps the 2c8 Open API: reading, method review, writes with write scope and locks. |
| **2c8 backend** | Source of truth for the models. |

The plugin never writes models through the Extension Framework `store`; all model
I/O goes through the agent and modelM8. The 2c8 API key belongs to modelM8's
process, never to the plugin.

```mermaid
flowchart LR
  subgraph MT["2c8 Modeling Tool"]
    Sidebar["JAIne sidebar<br/>Swing chat"]
  end
  Browser["Agent web UI<br/>/simple/"]

  subgraph Agent["jaine-agent (127.0.0.1)"]
    API["HTTP API"]
    Loop["Source-grounded flow<br/>or tool loop"]
    Store["Local storage"]
  end

  LLM["Ollama / Copilot"]
  M8["modelM8 (MCP)"]
  Backend["2c8 backend<br/>Open API"]

  Sidebar -->|"POST /v1/chat<br/>+ repository"| API
  Browser --> API
  API --> Loop
  Loop --> LLM
  Loop -->|"MCP tools"| M8
  M8 -->|"REST + API key"| Backend
  API --> Store
```

## One question

```mermaid
sequenceDiagram
  actor User
  participant UI as Plugin / web UI
  participant Agent as jaine-agent
  participant Model as Ollama / Copilot
  participant M8 as modelM8
  participant API as 2c8 Open API

  User->>UI: types a question
  UI->>Agent: POST /v1/chat {message, context.repositoryId, sessionId}
  Agent->>Model: question + tool catalogue
  Model-->>Agent: tool call
  opt the call can change 2c8
    Agent-->>UI: approval request
    UI-->>Agent: approve / deny
  end
  Agent->>M8: tools/call
  M8->>API: GET / POST / PATCH …
  API-->>M8: JSON
  M8-->>Agent: tool result
  Note over Agent,Model: repeated until the model answers
  Agent-->>UI: {reply, toolsUsed}
```

In the default source-grounded mode the model only chooses the question type and
the objects; the agent fetches the facts and writes the answer itself. See
[chat behaviour](../agent-rs/docs/chat.md).

## Policies

- The repository comes from the client's context, never guessed by the model. A
  session is bound to one repository, and tool calls for other repositories are
  rejected.
- Read-only ("consume") tools are preferred. Writes are only available in the
  agent's web mode, and every call that is not known to be read-only needs the
  user's explicit approval.
- modelM8's write scope, locks and deny lists apply in addition to JAIne's own
  checks.
- HTTP calls in the plugin run off the Swing event thread.

## Deployment

Everything runs on the user's computer: MT with the plugin, the agent on
`127.0.0.1`, and modelM8 either bundled with the agent (STDIO) or as a separate
HTTP server. Only the 2c8 backend and, with Copilot, GitHub are remote.

JAIne supports **macOS on Apple silicon** and **Windows on x64**; Linux only runs
as a CI check. The same agent code runs on both systems. What differs is kept in
one place, the agent's *platform layer* (`agent-rs/src/platform/`): private
storage (Unix permissions on macOS, a protected access list and no reparse points
on Windows), the process tree of modelM8 and the Copilot CLI (a process group on
macOS, a job object on Windows), the trusted-directory check and the pinned
Copilot CLI hash per platform, opening the browser and the shutdown signals. A CI
check (`scripts/check_platform_boundary.py`) keeps operating-system code out of the
rest of the agent. See the [agent development guide](../agent-rs/docs/development.md#platform-layer).

User data lives outside the installation:

| | macOS | Windows |
|---|---|---|
| Configuration | `~/Library/Application Support/JAIne/Config` | `%APPDATA%\JAIne` |
| Data (including `agent.json`, which the plugin reads) | `~/Library/Application Support/JAIne/Data` | `%LOCALAPPDATA%\JAIne\Data` |

There are three ways to run it: the directory-based package (*Starta
JAIne.command* or *Starta JAIne.cmd*), the **tray app** (`tray/`, a Tauri app in
the menu bar or notification area that starts `jaine-agent web --no-browser
--stop-on-stdin-close` and holds the settings), and from source. The tray app
carries the same package and updates itself from GitHub releases using JAIne's own
update signing key; the packages are not code-signed. See the
[distribution guide](../agent-rs/DISTRIBUTION.md) and
[releases and automatic updates](../agent-rs/docs/development.md#releases-and-automatic-updates).

The agent is authenticated with a shared bearer token. There is no per-user
isolation; one agent per user is the intended setup.

## Out of scope so far

- A web view or React UI embedded in MT.
- The plugin writing models through the Extension Framework next to modelM8.
- Publishing profiles and web publishing.
- A multi-user agent.

How the modules sort into model, harness, agent and domain layers is described
in [layers](layers.md).

The original PoC plan is kept in [history/poc-plan.md](history/poc-plan.md).
