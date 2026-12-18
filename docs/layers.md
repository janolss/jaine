# Layers: model, harness, agent and domain

JAIne is an agent application with its own harness. The model is swapped through
adapters, the 2c8 knowledge lives in modelM8, and the workflow with approvals is
what makes JAIne JAIne. This page sorts the agent's modules into those layers.
The split between harness and agent is a way of reading the code: both live in
`agent-rs/`. For components, policies and deployment, see
[architecture](architecture.md).

```mermaid
flowchart LR
  subgraph UI["User interfaces"]
    Plugin["Modeling Tool plugin<br/>Java OSGi, chat in 2c8"]
    Web["Web UI<br/>chat, IMS run"]
    Tray["Tray app<br/>Tauri: start, settings"]
  end

  subgraph Agent["jaine-agent (Rust, agent-rs)"]
    direction TB
    Flow["Agent and workflow<br/>IMS run, gate, provision,<br/>journal, register, projects"]
    Harness["Harness<br/>tool loop, MCP client, catalogue,<br/>context budget, prompt cache,<br/>approvals, sessions"]
    Adapters["Model adapters<br/>ollama.rs, copilot.rs, codex.rs"]
    Flow --> Harness --> Adapters
  end

  subgraph Model["Model"]
    Ollama["Ollama<br/>local, MLX"]
    Copilot["GitHub Copilot"]
    Codex["Codex<br/>opt-in"]
  end

  subgraph Domain["Domain"]
    M8["modelM8 (MCP, TypeScript)<br/>tools, write guard,<br/>knowledge pack, API workarounds"]
    Backend["2c8 backend<br/>REST /api/v1"]
  end

  Plugin -->|HTTP| Flow
  Web -->|HTTP| Flow
  Tray -.->|starts| Agent
  Adapters -->|"prompt + tools"| Ollama
  Adapters --> Copilot
  Adapters -.-> Codex
  Harness ==>|"MCP (stdio or HTTP)"| M8
  M8 -->|"REST, x-api-key"| Backend
```

The bold arrow is the only path to 2c8: every read and write goes through the
harness's MCP client to modelM8.

## Which functions belong where

### Model

Predicts text and tool calls. Knows nothing about 2c8.

- Ollama locally.
- GitHub Copilot in the cloud.
- Codex through the App Server, only after it is turned on in the tray app.
- Adapters: `ollama.rs`, `copilot.rs`, `codex.rs`, and `provider.rs` for common
  events and error kinds.

### Harness

The generic loop around the model. The same whatever the domain.

| Function | Modules |
|---|---|
| Tool loop and MCP client | `chat.rs`, `mcp.rs`, `tools.rs` |
| Compact tool catalogue | `catalogue.rs` |
| Context budget and trimming | `ims_run/budget.rs` |
| Prompt cache and warmup | `warmup.rs` |
| Approval of tool calls that change 2c8 | `approvals.rs` |
| Sessions and saved chats | `sessions.rs`, `saved_chats.rs` |
| Change feed for clients | `changes.rs` |
| Measurement and debugging | `ims_run/inference.rs`, `fingerprint.rs`, `timing.rs`, `debuglog.rs` |

### Agent and workflow

What JAIne does with the harness: tasks, steps and decisions.

| Function | Modules |
|---|---|
| IMS run with phases and plan prompts | `ims_run/engine.rs`, `ims_run/agent.rs` |
| Gate, the single write path with a mandate | `ims_run/gate.rs` |
| Creating the target repository after approval | `ims_run/provision.rs` |
| Process register and inventory | `ims_run/register.rs`, `ims_run/inventory.rs` |
| Decision journal | `journal.rs` |
| Projects and source documents | `projects.rs`, `ims_sources/`, `folder_extract.rs` |
| Guided planning for known question types | `grounded.rs` |
| Storage in SQLite | `ims_run/store.rs` |

### Domain

Knowledge of 2c8 and the method. A standalone MCP server.

- modelM8: tools to read, write, propose, review quality and apply the method.
- Write guard: `TWO_C8_ALLOW_WRITES`, `TWO_C8_ALLOW_DELETES` and the write lock.
- Knowledge pack: rules, object types, model types, relations, default content.
- Workarounds for gaps in the 2c8 API, such as lists and matrices stored as
  plugin data.
- 2c8 backend: REST API, storage, versions.

## A writing question through the layers

| Layer | Step |
|---|---|
| UI | You type in the plugin in Modeling Tool. The question and the chosen symbol go to jaine-agent over HTTP. |
| Agent | The agent decides the task: plain chat, a known question type or a step in an IMS run. |
| Harness | The harness builds the prompt: system text, tool catalogue and history within the context budget. |
| Model | The model answers with a tool call, for example to create an object. |
| Harness | The call changes 2c8, so the harness pauses and asks you to approve it. |
| Agent | In an IMS run, gate checks the call against the mandate and stores the intent in the journal. |
| Domain | modelM8 checks the write guard and calls the 2c8 REST API. |
| Harness | The result goes back to the model, and the loop continues until it answers with text. |

## What can be swapped, and what is JAIne

**Swappable.** The model already switches between Ollama, Copilot and Codex
without anything above it changing. The harness is generic and could in principle
be replaced by another one, such as Claude Code or an agent SDK, with modelM8 kept
as the MCP server.

**JAIne.** The workflow is what is unique: the IMS run with phases and register,
gate with its mandate, the decision journal and the plugin in Modeling Tool. The
2c8 knowledge, on the other hand, lives in modelM8 and would follow along if the
harness were replaced.

Note that the agent is still tied to modelM8 by name. It has one MCP connection,
always called modelM8, and filters chat tools against a fixed list of modelM8
tool names (`tools.rs`). The IMS run also relies on modelM8's
`modelm8/baseFor` tool metadata and its write-scope tools.

## Packaging

The package bundles the tray app, jaine-agent, a pinned modelM8 release
(`agent-rs/modelm8.lock.json`) and the plugin. A compatibility manifest
(`compatibility.rs`) stops the agent from starting if the versions do not match,
and `doctor.rs` checks the installation.
