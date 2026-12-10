# Web UI

The agent's browser interface is available at `/simple/` when started with
`jaine-agent web`. It is in Swedish, talks only to the agent on `127.0.0.1`,
keeps the agent token and conversation in page memory (not browser storage),
refuses the default token `dev-change-me`, and only answers requests with
`Host: 127.0.0.1:<port>`.

The macOS package starts the same interface with *Starta JAIne.command* and the
Windows package with *Starta JAIne.cmd*. The tray app (macOS and Windows) can also
launch it; see the [tray app documentation](../../tray/README.md).
`jaine-agent web --no-browser` (or `JAINE_NO_BROWSER=1`) does not open the
browser; the address is still printed as `Öppna JAIne: …`.
`jaine-agent web --stop-on-stdin-close` ends the agent cleanly when its standard
input is closed, which is how the tray app stops it (the tray has no console on
Windows) and how the agent ends if the tray app dies; see
[web mode](configuration.md#web-mode). Only one web agent
can run per user: a second `jaine-agent web` refuses to start while the one in
`agent.json` is alive. The terminal prints the link
`http://127.0.0.1:<port>/simple/#<token>` and opens it. The page is laid out as
a chat application:

- **IMS projects (`/simple/`):** the landing view is the project library: one
  card per project with its name and description, *Öppna projekt* and a
  *Radera* button that needs a second click within a minute (deleting is
  permanent: the project, its sources, artifacts, runs and manifests; the user's own
  source folder is not touched, and a run that is working must be stopped first). *+ Nytt IMS-projekt* asks
  for a name and the user's own basic information (scope, language, name of the
  target repository), which the runs of the project use as part of their task.
  Opening a project leads to its [run page](#ims-projects-and-the-run-page).
- **Chat view:** the chat described below is reached from the
  sidebar and is separate from the projects. A chat session can be linked to a
  project (`/v1/session/project`); the link is metadata only.
- **Sidebar:** *+ Ny chatt* (new chat), the list of saved chats for the selected
  repository, and the settings button (⚙) at the bottom.
- **Empty state (no chat yet):** the providers are listed in the middle as a
  choice (by name, such as *GitHub Copilot*), with *Logga in* and the sign-in
  status under them, the model count, and the model metadata from the provider
  (for Copilot including billing information) to expand.
- **Under the message box:** the repository, the model and, for models that offer
  levels, the reasoning level, next to each other on the left. The last provider, repository and
  model per provider are chosen again when the page opens, also after a restart
  (the agent keeps them, since the port and the browser's own storage change). There is no start button:
  the chat starts with the first message, once a repository and a model are
  chosen. Another repository starts a new chat, and so does another provider
  (chosen with *+ Ny chatt*).
- **Chat:** the conversation, approvals, progress, the streamed draft and
  *Avbryt svaret* (cancel). The model can be changed in a running chat, within the
  provider (`POST /v1/session/model`); the chat shows a line about it and saved
  chats do not. An Ollama model is warmed up when a chat starts and when the
  reasoning level changes.
- **Settings dialog (⚙):**
  - *2c8-anslutning*: backend URL, API key and the checkbox that allows changes
    and deletion. The settings are saved encrypted and used to connect
    automatically at the next start (see [settings](storage.md#2c8-settings)).
    While modelM8 is still waiting for a key, saving connects at once; otherwise
    the change applies from the next start.
  - *Sparade chattar*: turns [saved chats](storage.md#saved-chats) on or off and
    deletes all of them.
  - *Debuggning*: reads or empties the debug log when it is on (`JAINE_DEBUG_LOG`,
    see [diagnostics](diagnostics.md#what-a-request-holds)).
  - *Plugin*: copy the agent's address and token for configuring the plugin by
    hand. Normally the plugin finds the agent by itself through
    [`agent.json`](storage.md#agentjson).

GitHub login runs through the bundled Copilot CLI; a login made before the start
is shown as ready.

Leaving the page cancels a running turn, denies an open approval and revokes
session-wide approval.

The endpoints that only exist in this mode are listed in the
[API reference](api.md#web-mode-endpoints).

## IMS projects and the run page

`/simple/ims-run?projectId=<uuid>` is where an IMS project is worked on; see
[IMS runs](ims-run.md) for what a run does. The page title is *Skapa
ledningssystem*. It is laid out like the rest of the UI:

- **Left panel** (same as on the start page): the link *← Alla projekt*, the
  name of the open project with its description, *Resonemangsnivå* (the level
  per kind of work, while a run exists) and the settings button (⚙) at the
  bottom. The settings button leads to the start page with the settings dialog
  open.
- **Start:** before a run exists the page asks for the source folder, the
  provider, the model and the reasoning levels (*Nivå per fas*), and lists the
  project's earlier runs.
- **Stepper:** the five steps *Inventera och förbered*, *Bygg pilotprocess*,
  *Granska pilotprocess*, *Bygg ledningssystem* and *Godkänn leverans*, with
  the time each was approved or started, followed by what the current step
  means, a list of the processes and the current activity. The source list
  (names only) shows in the first step only.
- **Decisions:** a decision card shows what is approved and its evidence.
  *Godkänn* is blocked while the target repository is unknown or unconfirmed
  and needs an extra confirmation when the repository already contains
  models. A new repository is created by the approval. *Begär ändring* sends
  a note instead. A blocked run shows its latest reason and its unresolved
  writes beside *Fortsätt*; resuming attempts reconciliation and does not
  guarantee success.
- **Controls:** *Avbryt*, *Fortsätt* and *Gör om från kontrollpunkt* (fork).
  *Fråga eller kommentera* sends a free message that is not an approval.
- **Finished runs** show remaining review findings as a list.
- **Felsökning: arbetsfiler:** the model's versioned work files, read-only,
  folded away. A decision's evidence opens a file there.

The page only shows what the server has confirmed. A snapshot that cannot be
confirmed is marked *(inaktuell)* and the buttons are disabled until it can.

## Notices

Feedback is the same on every page (`feedback.js`). Work in progress ("…")
shows beside the status line with a spinner. A notice appears at the bottom
for something that has just happened:

- an **error** is marked *⚠ Fel*, is announced to screen readers at once and
  stays until it is closed (×) or its cause is gone, for example when the
  connection returns;
- a **confirmation** (*✓ Klart*) or **information** (*ℹ Information*) closes by
  itself after a few seconds and stays open while the pointer or focus is on it.

Persistent faults and cautions in a page are shown as filled boxes with a word
and a symbol, with a contrast of at least 4.5:1 in light and dark mode.
