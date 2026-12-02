# Web UI

The agent's browser interface is available at `/simple/` when started with
`jaine-agent web`. It is in Swedish, talks only to the agent on `127.0.0.1`,
keeps the agent token and conversation in page memory (not browser storage),
refuses the default token `dev-change-me`, and only answers requests with
`Host: 127.0.0.1:<port>`.

The macOS package starts the same interface with *Starta JAIne.command*. The
tray app can also launch it; see the [tray app documentation](../../tray/README.md).
`jaine-agent web --no-browser` (or `JAINE_NO_BROWSER=1`) does not open the
browser; the address is still printed as `Öppna JAIne: …`. Only one web agent
can run per user: a second `jaine-agent web` refuses to start while the one in
`agent.json` is alive. The terminal prints the link
`http://127.0.0.1:<port>/simple/#<token>` and opens it. The page is laid out as
a chat application:

- **Sidebar:** *+ Ny chatt* (new chat), the list of saved chats for the selected
  repository, and the settings button (⚙).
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
  - *Plugin*: copy the agent's address and token for configuring the plugin by
    hand. Normally the plugin finds the agent by itself through
    [`agent.json`](storage.md#agentjson).

GitHub login runs through the bundled Copilot CLI; a login made before the start
is shown as ready.

Leaving the page cancels a running turn, denies an open approval and revokes
session-wide approval.

The endpoints that only exist in this mode are listed in the
[API reference](api.md#web-mode-endpoints).
