# Web UIs

The agent serves two browser UIs from the same binary. Both are in Swedish, talk
only to the agent on `127.0.0.1`, and keep the agent token and conversation in
page memory only (nothing in browser storage). They refuse the default token
`dev-change-me` and only answer requests with `Host: 127.0.0.1:<port>`.

| | Simple view `/simple/` | Advanced view `/ui/` |
|---|---|---|
| Available | Only in `jaine-agent web` | Always |
| Token and repository | From the start link; repository chosen from a list | Entered by hand (token and repository UUID) |
| Connecting to 2c8 | URL and API key entered in the settings dialog and saved encrypted; optional write permission | Uses the agent's configuration; optional *Starta med 2c8-nyckel* in web-key mode |
| Providers | Ollama and Copilot with interactive GitHub login | Ollama, legacy Copilot text chat, experimental Copilot 2c8 mode (server token or own PAT) |
| Write approvals | Yes | Yes |
| Cancel, progress, streamed drafts | Yes | Yes |
| Reasoning level | Yes | No (model default) |
| Saved chats | Yes | No |
| Projects, sources, artifacts | Via *Öppna projekt och källor*, which opens `/ui/` with the same session | Yes, including artifact editing |
| Session history | No | Yes |
| Model review button | No | Yes |

## Simple view (`/simple/`)

Started by `jaine-agent web` (or *Starta JAIne.command* in the macOS package).
The terminal prints the link `http://127.0.0.1:<port>/simple/#<token>` and opens
it. The page is laid out as a chat application:

- **Sidebar:** *+ Ny chatt* (new chat), the list of saved chats for the selected
  repository, GitHub login status with *Logga in*, and the settings button (⚙).
- **Top bar:** repository, provider and model, and *Starta chatt*. The last model
  used per provider is preselected, also after a restart. Model metadata from the
  provider (for Copilot including billing information) can be expanded below.
- **Chat:** the conversation, approvals, progress, the streamed draft, a
  reasoning level selector for models that offer levels, and *Avbryt svaret*
  (cancel). An Ollama model is warmed up when a chat starts and when the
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
session-wide approval, unless the session is being handed over to `/ui/`. The
handover passes token and session in the URL fragment, which `/ui/` removes from
the address at once; `/ui/` then checks the session's provider and repository
binding with the agent before using it.

The endpoints that only exist in this mode are listed in the
[API reference](api.md#web-mode-endpoints).

## Advanced view (`/ui/`)

Open `http://127.0.0.1:8787/ui/` (adjust the port) and enter the agent token and
a repository UUID. The view offers:

- **Chat** with *Ny session* (new session), model listing and selection, approvals,
  cancel and progress.
- **Local modelM8**: *Starta med 2c8-nyckel* in web-key mode and *Stoppa lokal
  modelM8*. See [configuration](configuration.md#2c8-key-entered-in-the-web-ui).
- **Copilot**: check the configuration, start a *Ny Copilot-chatt (opt-in)* in
  text-only mode or the experimental 2c8 mode, with the server token or an own
  PAT (kept only in that tab), and *Avsluta Copilot-session*.
- **Projects**: create (idempotent, with resume after an unknown outcome), list
  and link to the session.
- **Artifacts**: list, read revisions, page through history, and edit. Editing
  always starts from the current head; saving sends one `PUT` with that revision
  after confirmation. On a conflict or unknown outcome the draft is kept and the
  user can read the current head, compare and confirm before saving again.
  Browsers may normalise CR/CRLF to LF in the text box; the page warns about it.
- **Sources**: list, read (also by ID), and import a local UTF-8 file of at most
  1 MiB, with resume after an unknown outcome. A source can be selected for the
  next message.
- **Session history**: list sessions for the repository and read their history
  page by page.
- **Granska en processmodell** (review a process model): enter a model UUID and
  run the [model-free review](api.md#process-model-review).

Changing token, repository or session clears the shown data and discards late
answers. A request already sent may still complete on the agent.
