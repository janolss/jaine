# JAIne plugin for 2c8 Modeling Tool

A small Extension Framework (OSGi) bundle that adds a **JAIne** sidebar to 2c8
Modeling Tool (MT). The sidebar is a Swing chat client for the
[JAIne agent](../agent-rs/README.md); all model reading and writing goes through
the agent and modelM8, never through the Extension Framework `store`.

## How it works

| Part | File |
|---|---|
| OSGi bundle manifest; imports Swing and the Extension Framework `ui` and `store` packages | `src/main/resources/META-INF/MANIFEST.MF` |
| Declarative Services component: registers `JaineSidebar` as a `se.conciliate.extensions.ui.Sidebar` and injects the `MTStore` | `src/main/resources/OSGI-INF/service-declaration.xml` |
| Sidebar entry point; creates the chat panel lazily and disposes it when the store goes away | `JaineSidebar.java` |
| The Swing UI and all user flows | `JaineChatPanel.java` |
| HTTP client for the agent API (`java.net.http` and a relocated Jackson) | `AgentClient.java` |
| Agent address and token (including reading `agent.json`) | `JaineConfig.java`, `src/main/resources/jaine.properties` |

The panel reads the active repository's UUID and name from
`MTStore.getCurrentRepository()` and sends them as `context` with every chat
message. It listens for repository and workspace events: when the context changes,
it starts a new chat session, clears the shown chat and the unsent draft, closes
open dialogs, and discards late answers that belong to the old context. All HTTP
calls run off the Swing event thread.

## Features

All button labels are in Swedish.

| Button | What it does |
|---|---|
| **Skicka** (send) | Sends the message to `POST /v1/chat` with the active repository. |
| **Ny session** (new session) | Starts a new session in the same context; keeps the draft. |
| **Anslut agent** (connect agent) | Sets the agent address and token for this MT process (memory only). Only HTTPS or `http://127.0.0.1` is accepted. |
| **Välj provider och modell** | Creates a new session through `POST /v1/sessions`, with login if the provider needs it. |
| **Välj modell** (choose model) | Changes the model within the session's provider. |
| **Välj projekt** (choose project) | Links the session to a local JAIne project. The link cannot be changed later. |
| **Skapa projekt** / **Överge försök** | Creates a project idempotently; after an unknown outcome the same attempt can be resumed, or abandoned. |
| **Artefakter** (artifacts) | Lists the linked project's artifacts and reads any revision. Read-only. |
| **Källor** (sources) | Lists and reads the project's sources. |
| **Välj källa för nästa meddelande** | Sends one source with the next message. See [sources](../agent-rs/docs/storage.md#sources). |
| **Importera källa** / **Överge import** | Imports a local UTF-8 file (at most 1 MiB) as a new immutable source; an unknown outcome can be resumed with the same ID and bytes. |
| **Sessionshistorik** (session history) | Lists the repository's sessions and reads their history page by page. Does not reopen a session. |
| **Sparade chattar** (saved chats) | Lists the chats the agent saved for the active repository on the connected 2c8 address, and continues one in a new session with the same provider and model. Needs an agent in web mode. |
| **Inställningar (webb)** (settings, web) | Points to the agent's web view, where the 2c8 address, API key, Copilot login and chat saving are set. |

The status line shows whether the agent is reachable and, for an agent in web
mode, whether it is connected to 2c8 (`GET /v1/settings`, which never contains
the key). The plugin has no settings dialog of its own for 2c8 or Copilot: the
agent owns those settings.

What projects, sources and artifacts are is described in
[local storage](../agent-rs/docs/storage.md).

### Not supported yet

Compared with the agent's web UIs the plugin lacks:

- **Write approvals.** The plugin does not send `interactiveApproval`, so the
  agent denies every call that would change 2c8. The plugin can only read.
- Cancelling a running answer, progress display and streamed drafts.
- Reasoning level, model warm-up and remembering the last model.
- Turning chat saving on or off (done in the web view) and the model review
  button.

See [chat behaviour](../agent-rs/docs/chat.md) for what these features do.

## Configuration

The agent address and token come from, in order:

1. what was entered with **Anslut agent** in this MT process,
2. the Java system properties `jaine.agent.baseUrl` and `jaine.agent.token`,
3. [`agent.json`](../agent-rs/docs/storage.md#agentjson), written by a running
   `jaine-agent web` in the user's data directory and read on every call, since
   port and token change at every start. It is only trusted if the file is
   private, the address is HTTPS or `http://127.0.0.1` and the agent process is
   still alive,
4. `jaine.properties` in the JAR (`http://127.0.0.1:8787` and `dev-change-me`).

With the web mode on the same computer nothing has to be entered. **Anslut
agent** is only needed for an agent on another computer or when `agent.json`
cannot be read; the web view's settings can copy the address and token. For an
agent started without web mode, set its `AGENT_TOKEN` to a secret and give the
plugin the same value. The default token is public; do not build personal
settings into the JAR.

The plugin does not choose the repository from configuration; it always uses the
repository open in MT. modelM8 must be connected to a server that has the same
repository. Unsaved changes in the workspace are not necessarily visible to
modelM8.

## Build

Requirements: Java 21+, Maven, and a licensed Extension Framework 2026.1.1
(`se.conciliate:ExtensionFrameworkMaven`), which is not part of this repository.

```bash
./plugin/scripts/install-ef-deps.sh   # copy the Extension Framework from a local MT installation into ~/.m2
./plugin/scripts/build.sh             # runs the tests and packages the JAR
```

Alternatively point the build at an existing file without installing it:
`EF_JAR=/path/to/ExtensionFrameworkMaven-2026.1.1.jar ./plugin/scripts/build.sh`.
The script uses `JAVA_HOME` or looks for a local JDK.

Maven shades and relocates Jackson 2.18.4 to `se.jaine.internal.jackson`; its
licence and notices are included under `META-INF/`. The Extension Framework is
`provided` and not included. The result is
`plugin/target/jaine-0.1.0-SNAPSHOT.jar`.

The tests run headless against a synthetic local agent:

```bash
mvn -f plugin/pom.xml test
```

## Install in Modeling Tool

For a server repository, MT synchronises `ext/` with the server's active plugins
and **deletes** JAR files that are not in that list when a repository is opened.
So, for testing:

1. Start MT and open the repository you want to work in.
2. While the repository is open, copy the JAR, for example:
   ```bash
   cp plugin/target/jaine-0.1.0-SNAPSHOT.jar ~/.2conciliate/local/2026.1.12/ext/
   ```
3. Wait 2–4 seconds for Felix fileinstall.
4. Open the **JAIne** sidebar (on the same row as the tree and list panels).

After switching repository or restarting MT the JAR is gone and steps 2–4 have to
be repeated. For a permanent installation the plugin has to be registered as an
active plugin on the MT server. For a local file repository the JAR can be placed
in `ext-local/`, which is copied in at start.

## Limitations

- Only tested against a synthetic agent, not in a real Modeling Tool installation
  for all features.
- The token is shared: anyone with it can read all sessions, projects and sources
  on the agent. The same address and token do not prove that it is the same agent
  or storage after a restart.
- Context checks and network calls are not atomic: a request already sent may
  complete on the agent after the user switched repository.
- While a dialog is open, address, token and silent repository switches are
  checked every 100 ms on the Swing thread; workspace switches need events from
  MT. Follow-up: [issue #40](https://github.com/janolss/jaine/issues/40).
