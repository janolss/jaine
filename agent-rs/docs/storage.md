# Local storage

Everything the agent stores lives in the user data directory (see
[configuration](configuration.md#directories)), in plain text, readable by
anyone with the agent token through the API. File system permissions are not
encryption; protect the disk and any backups.

| What | Where (under the data directory) | Enabled |
|---|---|---|
| [Sessions](#sessions) | `sessions/sessions.json` and `sessions/record-*.json` | `JAINE_PERSIST_SESSIONS=true`, otherwise memory only |
| [Projects](#projects) | `projects/` | On first project API call |
| [IMS runs](#ims-runs) | `ims-runs/ims-runs.sqlite3` | On first run creation |
| [IMS source manifests](#ims-source-manifests) | `ims-sources/<project>/<manifest>/` | When a run is prepared |
| [Sources](#sources) | `workspace-sources/<project>/` | On first source upload |
| [Artifacts](#artifacts) | `workspace/<project>/` and `workspace-history/<project>/` | On first artifact write |
| [Saved chats](#saved-chats) | `web-chats/` | Opt-in in the simple web UI |
| Last model per provider | `web-model-choice.json` | Simple web UI |
| Last provider and repository | `web-last-choice.json` | Simple web UI |
| [2c8 settings](#2c8-settings) | `web-2c8.json`, `web-2c8.key` | Saved from the simple web UI's settings |
| [`agent.json`](#agentjson) | `agent.json` | While `jaine-agent web` runs |
| [Approval journal](#approval-journal) | `approvals.jsonl` | Whenever a write is approved or denied |
| Copilot login and logs | `copilot-web/` | `jaine-agent web` |

Common rules for all storage:

- Everything is **private to the user**, with the same guarantees on macOS and
  Windows; see [private storage on each system](#private-storage-on-each-system).
  Existing files and directories must already be private, or the agent fails
  instead of using them.
- Writes are atomic (temporary file, sync, rename, directory sync where the
  system supports it). The file system must support that.
- A lock file serialises access between agent processes sharing the same data
  directory (the same file lock on both systems).
- Corrupt, unsafe or unreadable data gives an error (`503` from the API, or a
  failed start) and is never silently reset or deleted. Stop the agent and
  inspect the files by hand.
- Nothing here is per-user isolated: anyone with the agent token can read all of
  it.

## Private storage on each system

"Private" means that only the current user (and, on Windows, `SYSTEM` and
administrators) can read and change the file or directory, and that it is not a
link to somewhere else. The code that decides this is the platform layer
(`src/platform/private_fs`).

| Rule | macOS | Windows |
|---|---|---|
| Owner | the user running the agent | the user's SID (the process token's user) |
| Access | directories `0700`, files `0600`; no group or other bits, and no extended ACL | a **protected DACL** (no inherited entries) with allow entries only for the user, `SYSTEM` and `Administrators`. Any other allow entry (Everyone, Users, Authenticated Users, …) makes the file not private; deny entries are accepted |
| Creation | with the mode in the creating call | with the protected DACL in the creating call (`CreateDirectoryW`, `CreateFileW`), so there is no moment when others can read the new file |
| Links | symbolic links are refused | symbolic links, junctions and every other **reparse point** are refused: files are opened without following them and checked |
| Hard links | a file must have link count 1 | a file must have link count 1 |
| Sharing while open | not applicable | files are opened with read, write and delete sharing, so a file can be replaced or removed while another handle is open |
| Atomic replace | temporary private file, sync, rename, directory sync | temporary private file, flush, rename over the old file; flushing the directory is skipped when Windows does not allow it (NTFS journals metadata) |
| Long paths | – | paths the agent creates use the `\\?\` form, so they may pass 260 characters (saved-chat history paths can) |
| Directories for the Copilot CLI | each directory on the path owned by the user or root and not writable by others (`/Applications` and `/tmp` fail) | each directory on the path is a real directory owned by the user, `Administrators`, `SYSTEM` or `TrustedInstaller`, with no allow entry that lets anyone else write, delete or change permissions. `%LOCALAPPDATA%\Programs\JAIne` and `C:\Program Files\JAIne` pass; a folder that inherits *Authenticated Users: Modify* (such as `C:\JAIne`) does not |

The agent also keeps its child processes (modelM8, the Copilot CLI) under control
on each system; see [development](development.md#platform-layer). On Windows the
agent runs inside a job object that ends all its child processes if the agent
itself dies.

The Windows rules have unit tests that run in the Windows CI job. That job has not
been run yet, and the behaviour has not been checked by hand on a real Windows
computer. `icacls <path>` shows the access list of a file.

## Sessions

By default sessions are kept in memory only. With `JAINE_PERSIST_SESSIONS=true`
a single writer stores each session in a private file. The version 2 manifest
`sessions.json` maps IDs to generated file names. On first startup the agent
imports a version 1 snapshot and atomically replaces it with the manifest.
**Before upgrading**, stop the agent and back up the entire `sessions` directory.
For rollback restore that backup with the agent stopped. Older binaries cannot
read version 2. Keep the directory permissions intact.

The writer syncs each new record before publishing the manifest. It acknowledges
the update after the manifest swap and directory sync. Readers see the previous
committed version during a write. Unreferenced record files are collected after
commit or at the next successful open. Saved are the
session text, bound repository, provider and model, linked project, selected
source and a pending follow-up question. Only one agent process may use the
storage at a time.

- Sessions expire after one hour of inactivity, not while a turn runs. Expired
  sessions are removed at the next start or session access, so they can remain
  on disk while the agent is stopped.
- Only the latest 16 messages are kept by default. With
  `JAINE_EXTENDED_SESSION_HISTORY=true` up to 256 messages per session are kept;
  the model still sees only the latest 16, and reading older ones needs the paged
  history API. Messages longer than 6 000 UTF-16 units are truncated. When there
  is no room for two more messages, a new chat is refused before any model or
  tool is called.
- The combined record size and the manifest each have a 64 MiB limit. A quota
  error leaves the previous data available. Clear unneeded sessions and retry.
  Uncertain publication or directory sync failures require restart. Missing,
  oversized or invalid referenced files stop startup.
- Storage marked as extended cannot be opened with extended history turned off,
  and older agent versions cannot read newer snapshots. Back up before upgrading
  and never downgrade against the same storage.

To delete sessions, stop the agent and delete the `sessions` directory (and any
backups).

## Projects

A project is a local container with a generated UUID, a name (at most 256 bytes)
and an optional description (at most 8192 bytes). It groups [sources](#sources)
and [artifacts](#artifacts). It has no link to 2c8 or modelM8, cannot be changed
or deleted yet.

A chat session can be linked to one project (`/v1/session/project`). The link is
metadata only: it does not change the chat, the tool policy or any permission,
and cannot be changed afterwards; start a new session for another project.

Creation can be made idempotent with an `Idempotency-Key` header (1–128
characters from `A–Z a–z 0–9 - . _ ~`). Repeating the same key with the same
definition returns the same project; the same key with another definition gives
`409`. Clients should check `projectCreation.idempotencyKey` in
`GET /v1/capabilities` before relying on it. Without a key, do not retry blindly
after an unknown outcome; check the project list first.

## IMS runs

An [IMS run](ims-run.md) is a project-bound record, separate from a chat
session. All runs are in one SQLite database, `ims-runs/ims-runs.sqlite3`
(write-ahead log, so copy it with `sqlite3 … ".backup"` while the agent runs).
For each run it holds the state and its revision, the event log, the model's
versioned artifacts, decisions and mandates, the plan items with their
evidence, the work list, the journal of every write to 2c8 (intent first,
then the outcome) and the latest model request's sizes and digests. Every state
change is one transaction together with its event. The database stores no
source documents; credentials never enter a run.

Events carry at most 2 KiB of message and 8 KiB of data, and no source text or
raw tool results. An artifact is at most 1 MiB. After a restart the agent
marks runs that were active as stopped, and writes whose outcome is unknown
keep the repository reserved until they are reconciled.
Deleting a project removes its runs from the database, with their events, artifacts, decisions, journal and everything else that belongs to them. A run that is still working (queued, running, stopping or reconciling) blocks the deletion.
At start the agent also removes what projects that no longer exist left behind: their runs, their source
manifests, the locks of their repositories and the folder `ims-workflows/` of the retired IMS workflow. If the project
list cannot be read, nothing is removed. Folders a user pointed at are never touched.

## IMS source manifests

Starting a run first saves a manifest: `ims-sources/<project>/<manifest>/`
holds `manifest.json` (the source folder, the task text and for each source its
name, status, length and SHA-256) and one text file per readable source. Files
are private and written once. A run refuses sources that have changed or are
missing since the manifest was made. Deleting a project removes its manifests; the folder a manifest was made from is never touched. The manifest is at most 2 MiB, the
extracted text at most 128 MiB and the task text at most 1 MB.

## Sources

A source is an **immutable** UTF-8 text snapshot of at most 4 MiB in a project,
for example a requirements document the user wants the model to read.

- The client generates the source UUID. `PUT` with the same UUID and the same
  bytes is idempotent; different bytes give `409`. A new version needs a new
  UUID; there is no version chain or "latest" pointer.
- A SHA-256 of the exact bytes is stored and checked on every read. It detects
  accidental corruption only; it is not a signature.
- Empty text and a UTF-8 BOM are kept as they are. File names are not stored.
- Sources and all artifact revisions share a 256 MiB per-project storage quota.
  A write that would exceed it fails with `507` before publishing. There is no
  automatic pruning or user-facing deletion, so the current API cannot reclaim
  that space. Run metadata has its own bounds and does not count toward this
  quota.
  Listing reads every source in the project under the lock, so time grows with
  the project.

**Using a source in chat.** A client can select a source for the next message
by sending `projectSource: {projectId, sourceId}` in `/v1/chat`. The agent checks
that the session is linked to that project and repository, reads the whole
source and adds at most 16 KiB of it to that single model request. That request
has no tools and its answer is not checked against modelM8, even in the
source-grounded mode. The source text itself is not saved in the session history,
but the assistant's answer may quote it and is saved there, and so can reach
later model context. With Copilot the text leaves the computer. Artifacts are
never sent to the model.

## Artifacts

An artifact is a **mutable**, named text document in a project, with revision
history. Example names are `CATALOG.md`, `SOURCE-MAP.md`, `STATE.md` and
`GAPS.md`. Today only clients read and write artifacts; the model does not use
them.

- Names are 1–64 ASCII characters, starting with a letter or digit, followed by
  letters, digits, `.`, `-` and `_`. Upper and lower case are distinct, also on
  case-insensitive file systems.
- Text is UTF-8, at most 512 KiB.
- New revisions store and verify a SHA-256 digest of the exact UTF-8 text.
  Legacy version-1 records remain readable; their digest is computed when read
  and their next write migrates them to the hashed format.
- Create with `{"revision": "new", "text": "..."}`; `new` fails if the artifact
  exists. Update by sending the revision last read; a stale revision gives
  `409`, and the client has to read again and merge. Every successful write
  creates a new revision, even with unchanged text.
- To restore an older revision, read its text and save it against the current
  head revision. This appends a new revision rather than rewriting history.
- History is kept until the project storage quota is reached; there is no
  pruning or deletion. Listing old revisions walks the chain from the current
  head, so a full walk of a long history takes quadratic time.
- Interrupted writes can leave private, unreachable revision records. They are
  never returned or reused, but also not cleaned up automatically.
- Artifact files from older agents (format version 1) can be read; their history
  starts at the next write. Older agents cannot read the current format.

## Saved chats

The web history list caches only summaries in memory. It checks private file
access and compares modification time and length on each listing. Removing or
expiring a session releases its automatic saving association. A saved file
survives session expiry until explicit deletion or history pruning.

The simple web UI can save chats when the user ticks *Spara chattar på den här
datorn* (save chats on this computer) in its settings. Saving is off by default.
The plugin lists and opens the same saved chats.

- One file per chat in `web-chats/`. Questions and answers are saved; tool
  results are not, but 2c8 data quoted in answers is. Known secrets are replaced
  with a marker.
- A chat is saved from when it starts, or from when the box is ticked during a
  chat (then at most the latest 16 messages backwards). Messages sent while the
  box is unticked are not added later.
- At most 50 chats with 256 messages each are kept; the oldest are removed first.
- The list shows chats for the selected repository on the same 2c8 address.
  *Öppna* (open) continues a chat in a new session with the provider it was
  started with and the currently selected model; the model gets the latest 16
  messages. Approvals for the session are not carried over.
- Unticking the box stops saving but keeps what was saved. *Ta bort* deletes a
  chat's file.

The API is only available in web mode, under `/v1/chats` and `/simple/chats`; see
the [API reference](api.md#web-mode-endpoints).

## 2c8 settings

The 2c8 backend address, API key and write setting entered in the simple web UI
are saved in `web-2c8.json` and used to connect automatically at the next start
of `jaine-agent web`. The API key is encrypted with ChaCha20-Poly1305 using a
random key kept in a separate private file, `web-2c8.key`. That
protects against the API key leaking through a backup, a log or a single copied
file, but not against a process running as the same user that can read both
files. If the key file is missing or decryption fails, the settings count as
not saved. `DELETE /v1/settings` forgets them.

## agent.json

While `jaine-agent web` runs it writes `agent.json` (`baseUrl`, `token`, `pid`;
a private file) to the data directory and deletes it on exit, but only if the file still points to that process (another web agent may have replaced it). Port and token are
random at every start, so the plugin reads them from this file instead of the
user typing them. The plugin only trusts the file if it is private, the address
is HTTPS or `http://127.0.0.1`, and the process is still alive. The file holds
the agent token: treat it as a secret.

## Approval journal

Every approval decision is appended to `approvals.jsonl`, one JSON object per
line.

- A decision record (`"event": "decision"`) has `time` (Unix seconds),
  `approvalId`, `sessionId`, `repositoryId`, `tool`, `decision`, `asked`,
  `argumentsSha256` and `targets`. `asked: false` means no question was shown,
  for example for a call already denied or approved for the session.
  `targets` lists, per argument name, the UUIDs found under `…Id`, `…Ids` and
  `reuseHints` (also nested, but not inside `body`). Other argument content is
  not stored. `argumentsSha256` is computed over the arguments as compact JSON
  with sorted keys.
- After an approved call a result record (`"event": "result"`) has `outcome`:
  `ok` (modelM8 reported success), `notExecuted` (stopped before anything could
  change, e.g. by the write lock or because modelM8 was not running) or
  `unknown` (failed in another way and may have changed something; check 2c8).
- Session approval is recorded as `sessionApproval: "granted"` on the decision
  that turned it on and `"used"` on each call that ran without asking. Revoking
  is recorded as `sessionApprovalRevoked`; a session approval that was cancelled
  before it took effect as `sessionApprovalCancelled`.

The approval is written to disk **before** the call. A missing result record
after an approval means the outcome is unknown. Calls denied because the client
cannot show approvals are not recorded. The file is not rotated, deleted or
signed.
