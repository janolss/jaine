# Consume tools per question

JAIne reaches 2c8 only through modelM8's MCP tools. Outside the agent's web mode
only read-only "consume" tools are exposed (`CONSUME_TOOL_NAMES` in
`agent-rs/src/tools.rs`).

In the default source-grounded mode the agent decides which tools to call itself;
see [chat behaviour](../agent-rs/docs/chat.md#source-grounded-mode). The table
below describes the tools the model is pointed to in the tool loop
(`SOURCE_GROUNDED=false` or web mode). Document questions currently need the tool
loop, which does not guarantee source-grounded answers.

| User question | Primary tools |
|---|---|
| List repositories | `list_repositories` |
| List processes / models | `find_models` |
| List roles / activities / applications / business objects | `search_symbols` (`objectType`: `role`, `activity`, `application`, `businessObject`, …) |
| Documents in the repository | `search_documents` (broad list: `query: "-"`), `list_document_roots`, `list_document_types`, `list_document_sources` |
| Document links on an object | `get_object_documents` |
| What is role X responsible for? | `describe_role` (`titleQuery`) or `find_symbol_usage` |
| RACI in a specific process | `get_roles_and_responsibilities` with a `modelId` from `find_models` |
| Describe process Y | `find_models` → `describe_process` |
| What is in a model that is not a process, or how its things connect | `find_models` → `describe_model` (needs a modelM8 that has it) |
| Review a process model | `review_process_model` with `modelId`; if needed `describe_process` or `search_symbols` for the model's content |

When a review finds method errors, the model is told to say exactly
"Den ser ut sôm ett åkkôrspök" (dialect: "it looks like a scarecrow") and then
explain the errors. If the model has few symbols or missing information but no
confirmed method errors, it says "Den ä att uschlig men den dôger" ("it's rather
poor but it will do") and explains the limitations. Method errors always come
first.

## Write scope

modelM8 is often write-locked to one repository. Some read tools (for example
`search_documents`) are sent to 2c8 as HTTP POST and are then blocked for
**other** repository UUIDs.

- Ask about documents and symbols in the same repository as the write scope and
  the active repository in MT.
- Across repositories, `list_repositories` and some GET-based tools work;
  POST-based document searches need the right lock (or an unlock in modelM8).

Check with `get_write_scope`.
