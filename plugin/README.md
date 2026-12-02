# JAIne plugin for 2c8 Modeling Tool

A small Extension Framework (OSGi) bundle that adds a **JAIne** sidebar to 2c8
Modeling Tool (MT). The sidebar is a Swing chat client for the
[JAIne agent](../agent-rs/README.md); all model reading and writing goes through
the agent and modelM8, never through the Extension Framework `store`.

## How it works

| Part | File |
|---|---|
| OSGi bundle manifest; imports Swing and the Extension Framework `ui` and `store` packages | `src/main/resources/META-INF/MANIFEST.MF` |
| Declarative Services component: registers `JaineSidebar` as a `se.conciliate.extensions.ui.Sidebar` and injects the `MTStore` and, optionally, the `Shell` and `Binder` | `src/main/resources/OSGI-INF/service-declaration.xml` |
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

The panel is reduced to choosing a model, chatting and approving changes. All
text in the panel is Swedish.

- **Provider and model.** Two selects under the chat show a grey hint (*Välj
  provider*, *Välj modell*) until something is chosen. The providers are listed by the names the
  agent gives them, such as *GitHub Copilot*. The last provider and model are
  remembered per user (Java preferences) and filled in at the next start; the model is only filled in
  if the provider is already signed in, and a sign-in is never started by itself.
  Choosing a model when there is no chat starts one (`POST /v1/sessions`). In a
  running chat, choosing another model of the same provider changes the model
  (`POST /v1/session/model`) and keeps the chat, with a line in it; choosing
  another provider starts a new chat and clears the previous one. If a model is chosen but there is no chat (for example after a
  repository change), the chat is created when the first message is sent.
- **Send** posts the message to `POST /v1/chat` with the active repository and
  the active model (below).
- **Active model as context.** The model open in the active tab is sent as
  `context.modelId` and `context.modelTitle` (its UUID and title), so a question
  such as "review this model" can be answered directly. A grey line above the
  selects shows which model is sent, or that none is open.
- **Write approvals.** The plugin sends `interactiveApproval`. A change the
  agent wants to make appears below the chat as a card with the call's arguments
  and *Godkänn*, *Godkänn alla i sessionen* (only when the call allows it) and
  *Neka*; the decision is written as a line in the chat, and an unanswered
  question is denied after ten minutes. The checkbox *Tillåt ändringar* approves
  every change for the chat without asking, deletions and unlocks included (the
  same as *Godkänn alla i sessionen*). The checkbox is cleared, and the approval revoked in the agent,
  when the chat is left. Writes must also be allowed in the agent (the box when
  connecting to 2c8 in the web view).
- **Follow changes.** The checkbox *Följ ändringar* makes the plugin follow the
  changes made through the agent from any chat, also the JAIne web view
  (`GET /v1/changes`). Changes in the active repository are collected for a second;
  then the model that was changed last is shown: opened if it was not open,
  otherwise read again from the database (see below). A model with unsaved changes
  is not read again, and the chat says so. Unchecking the box ends it. Nothing is
  followed from before the box was checked.
- **Refresh after a change.** After a reply in which a change was approved, the
  active model tab is refreshed so that the change shows. The plugin presses the
  tab's own *Uppdatera från databasen* button (found by its tooltip), which keeps
  the zoom and position. If the button is not found, the model is closed and opened
  again and the zoom and scroll position are restored. A tab with unsaved changes
  is left alone. This uses Modeling Tool's internal classes (`DefaultModelingView`)
  through reflection, not the Extension Framework API, so it may stop working in a
  new version of Modeling Tool.

The status line shows whether the agent is reachable and, for an agent in web
mode, whether it is connected to 2c8 (`GET /v1/settings`, which never contains
the key). The plugin has no settings dialog of its own for 2c8 or Copilot: the
agent owns those settings, and the agent address and token are found through
`agent.json` (see below).

Removed from the panel in 0.5.0, while the code and the agent API remain:
the buttons for connecting an agent, session history, saved chats, projects,
artifacts, sources and the web view, and the rows for repository, model and
project. What projects, sources and artifacts are is described in
[local storage](../agent-rs/docs/storage.md).

### Not supported yet

Compared with the agent's web UIs the plugin lacks:

- Cancelling a running answer, progress display and streamed drafts.
- Reasoning level and model warm-up.
- Turning chat saving on or off (done in the web view). Chats held in the plugin
  are not saved.

See [chat behaviour](../agent-rs/docs/chat.md) for what these features do.

## Configuration

The agent address and token come from, in order:

1. what was entered with **Anslut agent** in this MT process,
2. the Java system properties `jaine.agent.baseUrl` and `jaine.agent.token`,
3. [`agent.json`](../agent-rs/docs/storage.md#agentjson), written by a running
   `jaine-agent web` in the user's data directory (macOS
   `~/Library/Application Support/JAIne/Data`, Windows
   `%LOCALAPPDATA%\JAIne\Data`) and read on every call, since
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

On Windows use the PowerShell twins of the scripts (there is no PowerShell version
of `install-ef-deps.sh`; use `fetch-ef.ps1` or `-EfJar` instead):

```powershell
$ef = .\plugin\scripts\fetch-ef.ps1 "$env:LOCALAPPDATA\jaine\cache\extension-framework"
.\plugin\scripts\build.ps1 -EfJar $ef    # runs the tests and packages the JAR
```

`build.ps1` takes `-JavaHome` (default `JAVA_HOME`) and `-EfJar` (default the
`EF_JAR` environment variable), and passes any further arguments on to Maven.

Without a local Modeling Tool, `plugin/scripts/fetch-ef.sh <folder>` (`fetch-ef.ps1`
on Windows) downloads the
Extension Framework 2025.2-SNAPSHOT JAR from the open dependency folder of
extension.2c8.com (checked against a pinned SHA-256) and prints its path, for
`EF_JAR` below. The plugin compiles to the same classes as against 2026.1.1, and
both export the packages the manifest requires (store 12.0, ui 5.0). CI builds the
plugin this way on macOS and on Windows.

Alternatively point the build at an existing file without installing it:
`EF_JAR=/path/to/ExtensionFrameworkMaven-2026.1.1.jar ./plugin/scripts/build.sh`
(on Windows `build.ps1 -EfJar C:\path\to\ExtensionFrameworkMaven-2026.1.1.jar`).
The scripts use `JAVA_HOME` or look for a local JDK.

Maven shades and relocates Jackson 2.18.4 to `se.jaine.internal.jackson`; its
licence and notices are included under `META-INF/`. The Extension Framework is
`provided` and not included. The result is
`plugin/target/jaine-0.1.0-SNAPSHOT.jar`.

The tests run headless against a synthetic local agent:

```bash
mvn -f plugin/pom.xml test
```

The tests also run on Windows. There the plugin decides whether `agent.json` is
private from the file's owner and access list (only the owner, `SYSTEM` and
`Administrators` may have allow entries) instead of POSIX permissions.

## Install in Modeling Tool

For a server repository, MT synchronises `ext/` with the server's active plugins
and **deletes** JAR files that are not in that list when a repository is opened.
So, for testing:

1. Start MT and open the repository you want to work in.
2. While the repository is open, copy the JAR, for example:
   ```bash
   cp plugin/target/jaine-0.1.0-SNAPSHOT.jar ~/.2conciliate/local/2026.1.12/ext/
   ```
   On Windows copy the JAR to the matching `ext\` folder of your Modeling Tool
   version (the tray app assumes `%USERPROFILE%\.2conciliate\local\<version>\ext`;
   that location has not been confirmed on Windows, so look for the `ext` folder
   under `.2conciliate`).
3. Wait 2–4 seconds for Felix fileinstall.
4. Open the **JAIne** sidebar (on the same row as the tree and list panels).

After switching repository or restarting MT the JAR is gone and steps 2–4 have to
be repeated. For a permanent installation the plugin has to be registered as an
active plugin on the MT server. For a local file repository the JAR can be placed
in `ext-local/`, which is copied in at start.

## Limitations

- The provider and model selects, chatting, approving a change, the active model
  as context and the refresh after a change were tried by hand in Modeling Tool
  5.0 BETA 6. Signing in to Copilot from the plugin were not. The other features are only
  tested against a synthetic agent.
- The token is shared: anyone with it can read all sessions, projects and sources
  on the agent. The same address and token do not prove that it is the same agent
  or storage after a restart.
- Context checks and network calls are not atomic: a request already sent may
  complete on the agent after the user switched repository.
- While a dialog is open, address, token and silent repository switches are
  checked every 100 ms on the Swing thread; workspace switches need events from
  MT. Follow-up: [issue #40](https://github.com/janolss/jaine/issues/40).
