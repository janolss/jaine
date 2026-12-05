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

- **Agent-driven IMS preview:** add `?ims=run` before the `#<token>` in the
  project-library URL to open projects directly in the new run view. This is
  off by default; the legacy IMS routes remain available until the server-side
  transition. The preview does not itself enforce the single-write-path policy.
  The agent proposes the target repository for approval; the decision card
  shows its identity and whether it already contains models. Unknown repository
  status blocks approval, and existing models require an extra confirmation.
  Completed runs show any remaining review findings as a list.
  A blocked run shows its latest recorded reason and unresolved writes beside
  **Fortsätt**; resuming attempts reconciliation and does not guarantee success.
- **IMS projects (`/simple/`):** the landing view lists projects separately
  from chats. Create/open a project without starting a chat; cards show the
  latest run's phase, state, next action, baseline digest, target repository
  and start time. The workspace guides plan/source import, G0/G1 decisions,
  handoff, G2, pilot/G3 and the later delivery stages. G0 records an agreed
  target-repository name separately in `STATE.md`; the repository ID and
  access are verified in G2. Handoff records the contract before G2's scoped
  repository and smoke checks. Pilot shows the run-linked G1 design revision,
  the target repository and the saved pilot area; new G1 decisions are bound
  to the reviewed design revision. Pilot/G3 records model IDs and consultant
  attestations for reviews, breakdowns, translations, documents and handoffs.
  Submission pauses model writes until the business specialist accepts or
  rejects; rejection stores correction notes and requires an explicit resume.
  Expansion records each planned area as completed or out of scope, with
  model IDs and four observed checks for completed areas. L0 records its model
  ID and breakdown/navigation results. Q4 captures six validation types, with
  a separate translation check for each configured language, and
  the backend denies model writes in Q4/Q5; Q5 requires a source map containing
  every plan and source ID in the locked baseline. Each phase has a revisioned
  artifact and explicit consultant decision. Server-captured model creation,
  readback and phase-scoped check events support these gates, but not every
  aspect of their scope or meaning is automatically verified. The final
  `IMS-DELIVERY.json` references the gate revisions, and the delivery view shows
  recorded check results, exceptions and Pilot creation/readback results from
  the originating run. Missing results block the delivery preview and can be
  retried. A business specialist can reject it
  for correction and resubmission; model writes remain blocked in Acceptance. A
  stale checkpoint response reloads the current run without marking the gate
  approved.
- **Project chat and history:** open the workspace's chat for the current step;
  the session is bound to the project and may include one selected source in a
  question. Run history is read-only. A new run can be forked from a selected
  prior run after reviewing plan/source changes, the expected 2c8 changes and
  the observed current state. Changed baselines can restart only at G0; earlier
  tool calls are never replayed. The UI does not claim that a manual checklist
  or current-state entry is a captured modelM8 result.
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
