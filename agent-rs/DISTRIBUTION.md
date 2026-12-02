# JAIne agent distribution

This directory contains the JAIne agent, the locked modelM8 release with its
Node.js runtime and, on macOS, the GitHub Copilot CLI. Ollama is not included.

| Path | Contents |
|---|---|
| `Starta JAIne.command` | Starts the web mode by double-click (macOS only). |
| `bin/jaine-agent` | The agent. |
| `bin/.env.example` | Example configuration. |
| `modelm8/bin/modelm8` | modelM8 launcher. |
| `modelm8.lock.json` | modelM8 release and verified archive checksum. |
| `copilot/bin/copilot`, `copilot/LICENSE.md` | Unmodified GitHub Copilot CLI 1.0.117 and its licence (macOS ARM64 only). |
| `plugin/jaine.jar`, `plugin/jaine.jar.sha256` | The Modeling Tool plugin. Optional when a package is built by hand without `--plugin-jar`. |

## Install on macOS

The package needs a Mac with Apple Silicon. Node.js and modelM8 are included.
Install Ollama separately if you want local models.

1. Download `jaine-macos-arm64.tar.gz` and its `.sha256` file from a release, or
   from a **successful** CI run for the exact commit you want
   (`gh run download RUN_ID -R janolss/jaine -n jaine-macos-arm64 -D NEW_DIR`).
2. Check the archive: `shasum -a 256 -c jaine-macos-arm64.tar.gz.sha256`.
3. Unpack into a folder only you can write to, for example
   `mkdir -p ~/Applications && tar -xzf jaine-macos-arm64.tar.gz -C ~/Applications`.
   `/Applications` and `/tmp` do not work: JAIne refuses to use the Copilot CLI
   from a folder others can write to.
4. Double-click **Starta JAIne.command** in the unpacked folder. A terminal opens,
   then the browser. Stop JAIne with `Ctrl+C` or by closing the terminal window.

The package is not signed or notarised by Apple, so macOS may block a file
downloaded with a browser. Check the checksum and that you trust the source, then
allow the file under **System Settings → Privacy & Security**, or remove the
quarantine flag with `xattr -dr com.apple.quarantine ~/Applications/jaine-macos-arm64`
(this turns off macOS's check for the folder).

**Update:** stop JAIne, delete the old folder and unpack the new one. Settings and
data stay in `~/Library/Application Support/JAIne`.
**Uninstall:** delete the folder and, if you do not want to keep data, the
directory above. Copilot login data in the keychain is removed separately in the
Keychain Access app.

## Using the web mode

**Starta JAIne.command** runs `bin/jaine-agent web`. If the browser does not
open, use the link printed in the terminal. No agent token or repository UUID
needs to be typed.

1. Open the settings (⚙ at the bottom of the sidebar) and enter the 2c8 backend
   address and API key. Changes and deletion are off by default; tick the box
   before connecting to allow them. The settings are saved encrypted on this
   computer and JAIne connects with them automatically at the next start. A
   changed connection applies from the next start. Leave the key empty to keep the saved
   one; that works only for the same address. **Glöm sparade inställningar** removes the saved
   settings and the key.
2. To use Copilot, choose **Logga in** in the sidebar and complete the GitHub
   login.
3. Choose repository, provider and model at the top and start the chat with
   **Starta chatt**.

When changes are allowed, every call that can change something is shown in the
chat with its arguments and only runs after you approve it. **Godkänn** (approve)
applies to the call shown. **Godkänn alla ändringar i sessionen** (approve all
changes in the session) lets ordinary changes run without asking until you
choose **Fråga om varje ändring igen** (ask about every change again), leave the
session or restart JAIne. Deletions, unlocks, changing a symbol or moving objects
on the canvas, swimlane settings, model versions, accepting drafts, custom
relation scripts and new repositories are always asked. An unanswered call is
denied after ten minutes. Use a test environment: an approved call cannot be
undone in JAIne, and some tools make several changes in one call. Decisions are
logged in `~/Library/Application Support/JAIne/Data/approvals.jsonl`.

Other features:

- **Resonemangsnivå** (reasoning level) appears for models that offer levels; a
  lower level usually answers faster but thinks less.
- While an answer is produced, the chat shows the current step, how long it has
  taken and which tools have run. With Ollama the answer text appears while the
  model writes it.
- The model a chat was started with is preselected next time for the same
  provider, also after a restart.
- **Spara chattar på den här datorn** (save chats on this computer) in the
  settings keeps chats after a restart, in plain text, at most 50 chats. Saved
  chats are listed in the sidebar; **Öppna** continues one in a new session and
  **Ta bort** deletes it.
- **Öppna projekt och källor** opens the advanced view with the same session.

Ollama is reached at `http://127.0.0.1:11434`. The web mode reads no `.env`, but
the environment variables `OLLAMA_BASE_URL`, `OLLAMA_MODEL` and the operator's
`TWO_C8_WRITE_*` settings apply if they are set at start. A changed Ollama
address receives questions and tool results.

GitHub login is handled by the bundled Copilot CLI. It uses the logged-in macOS
user's keychain, or a plain-text file in JAIne's private Copilot directory if no
credential store is available. The directory is
`~/Library/Application Support/JAIne/Data/copilot-web` and may contain login data
and logs; stop JAIne and delete it to remove them. Test builds before this
version created `~/.jaine-copilot-<uuid>` directories, which are no longer used
and not deleted automatically.

## Troubleshooting

| Symptom | What to do |
|---|---|
| "Medföljande Copilot CLI kunde inte verifieras" | Move the folder to e.g. `~/Applications`. Unpack again if the file has changed. |
| "Kunde inte förbereda Copilot-katalogen" | The directory in the message must be owned by you, have mode `700` and not be a symbolic link. |
| "modelM8 kunde inte starta" | Restart JAIne and check the 2c8 address. It must use HTTPS, or `http://127.0.0.1` locally. |
| "Inga repon hittades" or repositories cannot be fetched | Open the settings (⚙), change the address or key and choose **Spara för nästa start**, then restart JAIne. The connection cannot be changed while JAIne runs. **Glöm sparade inställningar** removes the saved settings. |
| Changes are not made | The write box in the settings must be ticked when connecting. modelM8's lock requirements and deny lists apply even then. |
| "Ollama HTTP-fel: tidsgränsen överskreds" | The model did not answer within 120 seconds. Try again when it is loaded, or choose a smaller model. |
| No Ollama models are listed | Check that Ollama runs and that `ollama list` shows at least one model. |
| The chat is rejected after a pause or restart | The session expired. Start a new chat, or open it under **Sparade chattar** if it was saved. |

## Running with your own configuration

Instead of the web mode, the agent can run as a service for the Modeling Tool
plugin:

1. Run `bin/jaine-agent setup` in a terminal. Choose the bundled modelM8, enter
   the 2c8 backend URL and API key and an Ollama model. A new agent token is
   generated and the configuration is written to
   `~/Library/Application Support/JAIne/Config/.env`.
2. Start `bin/jaine-agent`. It listens on `http://127.0.0.1:8787`.
3. Run `bin/jaine-agent doctor` to check the configuration.

The advanced web view is at `http://127.0.0.1:8787/ui/`; enter the agent token
and a repository UUID. Copilot, persistent sessions and the other options are
described in the [agent documentation](https://github.com/janolss/jaine/tree/main/agent-rs/docs).
Never share a filled-in `.env` or credentials together with the package.

## The plugin

If `plugin/jaine.jar` is present, check it with
`(cd plugin && shasum -a 256 -c jaine.jar.sha256)`. The checksum is not a
signature and does not prove origin. Install the JAR by hand:

- For a server repository, Modeling Tool removes unknown JAR files when a
  repository is opened. Open the repository first, then copy the JAR into the
  `ext/` folder of the matching Modeling Tool version while the repository is
  open. Repeat after a restart or repository switch. A permanent installation
  needs the plugin to be registered on the server.
- For a local file repository, `ext-local/` can be used.

While JAIne runs in web mode, the plugin finds the agent by itself through
`agent.json` in `~/Library/Application Support/JAIne/Data` and uses the same 2c8
connection and saved chats. For an agent started otherwise, use **Anslut agent**
(connect agent) in the plugin, or set the system property `jaine.agent.token` to
the agent's `AGENT_TOKEN`; the JAR itself only contains the development token
`dev-change-me`.

## Limitations

This is a preliminary directory-based package, not a signed macOS `.app`. It has
not been tried on a fresh Mac. Real GitHub authentication and Copilot model
access are not covered by the automated tests. The Linux build exists only as a
CI check; releases publish macOS only.
