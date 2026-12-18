# JAIne agent distribution

This directory contains the JAIne agent, the locked modelM8 release with its
Node.js runtime and the GitHub Copilot CLI. The same layout is used on macOS
(Apple silicon) and Windows (x64). Ollama is not included.

| Path | Contents |
|---|---|
| `Starta JAIne.command` | Starts the web mode by double-click (macOS only). |
| `Starta JAIne.cmd` | Starts the web mode by double-click (Windows only). |
| `bin/jaine-agent` (`bin\jaine-agent.exe` on Windows) | The agent. |
| `bin/.env.example` | Example configuration. |
| `modelm8/bin/modelm8` (`modelm8\bin\modelm8.cmd` on Windows) | modelM8 launcher. |
| `modelm8.lock.json` | modelM8 release and verified archive checksum. |
| `copilot/bin/copilot` (`copilot\bin\copilot.exe`), `copilot/LICENSE.md` | Unmodified GitHub Copilot CLI 1.0.117 and its licence. Only that exact release is accepted, checked by SHA-256. |
| `plugin/jaine.jar`, `plugin/jaine.jar.sha256` | The Modeling Tool plugin. Optional when a package is built by hand without `--plugin-jar`. |

Supported: macOS on Apple silicon and Windows on x64. Linux is only a CI check
and has no package. macOS Intel and Windows on Arm are not supported yet.

Prefer the [tray app](../tray/README.md) if you do not want a terminal window:
it holds the same package inside the app, starts the agent for you and updates
itself. This directory-based package is for people who want to unpack and run it
by hand, and for the Modeling Tool plugin.

## Where the data is kept

Configuration and user data are kept apart from the installation, so updating or
deleting the package folder never touches them.

| | macOS | Windows |
|---|---|---|
| Configuration (`.env` from `jaine-agent setup`) | `~/Library/Application Support/JAIne/Config` | `%APPDATA%\JAIne` |
| Data (settings, saved chats, `agent.json`, approval journal, Copilot login data) | `~/Library/Application Support/JAIne/Data` | `%LOCALAPPDATA%\JAIne\Data` |
| Recommended place for the unpacked package | `~/Applications` | `%LOCALAPPDATA%\Programs\JAIne` |

All of it is private to your user account (on Windows only you, `SYSTEM` and
administrators can read it). See [storage](docs/storage.md).

## Install on macOS

The package needs a Mac with Apple Silicon. Node.js and modelM8 are included.
Install Ollama separately if you want local models.

1. Download `jaine-agent-<version>-macos-arm64.tar.gz` and its `.sha256` file
   from a release, or `jaine-macos-arm64.tar.gz` from a **successful** CI run for
   the exact commit you want
   (`gh run download RUN_ID -R janolss/jaine -n jaine-macos-arm64 -D NEW_DIR`).
2. Check the archive: `shasum -a 256 -c <archive>.sha256` (the `.sha256` file
   must sit next to the archive and name it).
3. Unpack into a folder only you can write to, for example
   `mkdir -p ~/Applications && tar -xzf <archive> -C ~/Applications`.
   `/Applications` and `/tmp` do not work: JAIne refuses to use the Copilot CLI
   from a folder others can write to.
4. Double-click **Starta JAIne.command** in the unpacked folder. A terminal opens,
   then the browser. Stop JAIne with `Ctrl+C` or by closing the terminal window.

The package is not signed or notarised by Apple, so macOS may block a file
downloaded with a browser (Gatekeeper). Check the checksum and that you trust the
source, then allow the file under **System Settings → Privacy & Security**
(*Open Anyway*), or remove the quarantine flag with
`xattr -dr com.apple.quarantine ~/Applications/jaine-macos-arm64`
(this turns off macOS's check for the folder).

**Update:** stop JAIne, delete the old folder and unpack the new one. Settings and
data stay in `~/Library/Application Support/JAIne`.
**Uninstall:** delete the folder and, if you do not want to keep data, the
directory above. Copilot login data in the keychain is removed separately in the
Keychain Access app.

## Install on Windows

The package needs Windows on x64. Node.js and modelM8 are included, and no Visual
C++ redistributable has to be installed. Install Ollama separately if you want
local models.

1. Download `jaine-agent-<version>-windows-x64.zip` and its `.sha256` file from a
   release, or `jaine-windows-x64.zip` from a **successful** CI run
   (`gh run download RUN_ID -R janolss/jaine -n jaine-windows-x64 -D NEW_DIR`).
2. Check the archive in PowerShell. The command prints `True` if the checksum
   matches:
   ```powershell
   (Get-FileHash -Algorithm SHA256 <archive>.zip).Hash.ToLower() -eq (Get-Content <archive>.zip.sha256).Split(' ')[0]
   ```
3. Unpack into a folder only you can write to, for example
   `Expand-Archive <archive>.zip -DestinationPath "$env:LOCALAPPDATA\Programs\JAIne"`.
   Do not use a folder that other users can change, such as `C:\JAIne`
   (it usually inherits write access for *Authenticated Users*): JAIne refuses to
   use the Copilot CLI from such a folder. Keep the path short: paths inside the
   package are at most 200 characters long, and the folder you choose adds to that.
4. Double-click **Starta JAIne.cmd** in the unpacked folder. A console window
   opens, then the browser. Stop JAIne with `Ctrl+C` or by closing the console
   window; either ends the agent, modelM8 and the Copilot CLI.

The package is not signed (no Authenticode). A file downloaded with a browser
carries a Mark-of-the-Web and Windows SmartScreen may warn: *Windows protected
your PC*. Check the checksum and that you trust the source, then choose
*More info → Run anyway*, or remove the mark from the unpacked folder with
`Get-ChildItem -Recurse <folder> | Unblock-File`.

**Update:** stop JAIne, delete the old folder and unpack the new one. Settings and
data stay in `%LOCALAPPDATA%\JAIne\Data` and `%APPDATA%\JAIne`. Do not go back to
an older version against the same data: newer versions may write files that older
ones cannot read ([storage](docs/storage.md#sessions)).
**Uninstall:** delete the folder and, if you do not want to keep data, the two
directories above. Copilot login data is removed separately (see below).

## Using the web mode

**Starta JAIne.command** (macOS) and **Starta JAIne.cmd** (Windows) run
`bin/jaine-agent web` (`bin\jaine-agent.exe web`). If the browser does not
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
changes in the session) lets every change run without asking until you
choose **Fråga om varje ändring igen** (ask about every change again), leave the
session or restart JAIne. Nothing is excepted, deletions and scripts included. An unanswered call is
denied after ten minutes. Use a test environment: an approved call cannot be
undone in JAIne, and some tools make several changes in one call. Decisions are
logged in `approvals.jsonl` in the data directory (see the table above).

Other features:

- **Resonemangsnivå** (reasoning level) appears for models that offer levels; a
  lower level usually answers faster but thinks less.
- While an answer is produced, the chat shows the current step, how long it has
  taken and which tools have run. With Ollama the answer text appears while the
  model writes it.
- Each message shows its local time in 24-hour format. Hover over the time
  for the date. **Kopiera svar** copies the answer including Markdown.
- Hover over, focus or tap the **i** beside an answer for its provider, model,
  calls, token counts, timing and other available measurements. Press Escape
  to close. Totals cover the model calls behind that answer. JAIne measures
  model time separately from tools and time spent waiting for approval.
  Ollama speeds use its reported prefill and generation times. Copilot cost
  uses the provider's units. Missing measurements are omitted.
- The ring beside the send button shows context use for the latest model
  request. An **≈** marks an estimate from input and output tokens. A grey
  empty ring means usage or capacity is unknown. A new session or model
  resets the ring. It does not show your subscription quota.
- The model a chat was started with is preselected next time for the same
  provider, also after a restart.
- **Spara chattar på den här datorn** (save chats on this computer) in the
  settings keeps chats after a restart, in plain text, at most 50 chats. Saved
  chats are listed in the sidebar; **Öppna** continues one in a new session and
  **Ta bort** deletes it. New messages retain timestamps and available
  response statistics. Older messages may lack these details.

Ollama is reached at `http://127.0.0.1:11434`. The web mode reads no `.env`, but
the environment variables `OLLAMA_BASE_URL`, `OLLAMA_MODEL` and the operator's
`TWO_C8_WRITE_*` settings apply if they are set at start. A changed Ollama
address receives questions and tool results.

GitHub login is handled by the bundled Copilot CLI. It uses the operating
system's credential store (the macOS keychain; on Windows the Windows Credential
Manager), or a plain-text file in JAIne's private Copilot directory if no
credential store is available. The directory is `copilot-web` in the data
directory (see the table above) and may contain login data and logs; stop JAIne
and delete it to remove them, and remove a stored credential in Keychain Access
or *Credential Manager*. The Windows login storage has not been checked on a real
machine yet. Test builds before this version created `~/.jaine-copilot-<uuid>`
directories on macOS, which are no longer used and not deleted automatically.

## Troubleshooting

| Symptom | What to do |
|---|---|
| "Medföljande Copilot CLI kunde inte verifieras" | The folder is writable by others, or the CLI file has changed. Move the package to a folder only you can write to (macOS `~/Applications`, Windows `%LOCALAPPDATA%\Programs\JAIne`, not `/Applications`, `/tmp` or `C:\JAIne`) and unpack it again. |
| "Kunde inte förbereda Copilot-katalogen" | The directory in the message must be private to you: on macOS owned by you, mode `700` and not a symbolic link; on Windows owned by you with access only for you, `SYSTEM` and administrators, and not a symbolic link or junction. |
| Windows: SmartScreen blocks `Starta JAIne.cmd` or the agent | See the Windows install steps: *More info → Run anyway*, or `Unblock-File` on the unpacked folder. |
| macOS: "cannot be opened because the developer cannot be verified" | See the macOS install steps: *Open Anyway* in System Settings, or `xattr -dr com.apple.quarantine`. |
| The window closes at once or says "JAIne kunde inte starta" | The start file prints the error code and waits for a key. The text above it says what failed. |
| "JAIne körs redan på …" | Another JAIne web agent of the same user is running (its address is in `agent.json`). Stop it first, or use it. |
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
   generated and the configuration is written to a private `.env` in the
   configuration directory (macOS `~/Library/Application Support/JAIne/Config`,
   Windows `%APPDATA%\JAIne`).
2. Start `bin/jaine-agent`. It listens on `http://127.0.0.1:8787`.
3. Run `bin/jaine-agent doctor` to check the configuration.

The browser UI is available through `bin/jaine-agent web`. Copilot, persistent
sessions and the other options are described in the
[agent documentation](https://github.com/janolss/jaine/tree/main/agent-rs/docs).
Never share a filled-in `.env` or credentials together with the package.

## The plugin

If `plugin/jaine.jar` is present, check it with
`(cd plugin && shasum -a 256 -c jaine.jar.sha256)` on macOS, or on Windows by
comparing `(Get-FileHash -Algorithm SHA256 plugin\jaine.jar).Hash` with the
contents of `plugin\jaine.jar.sha256` (case does not matter). The checksum is not a
signature and does not prove origin. Install the JAR by hand:

- For a server repository, Modeling Tool removes unknown JAR files when a
  repository is opened. Open the repository first, then copy the JAR into the
  `ext/` folder of the matching Modeling Tool version while the repository is
  open. Repeat after a restart or repository switch. The tray app's
  *Aktivera plugin* does this copy for you (on Windows it assumes the folder
  `%USERPROFILE%\.2conciliate\local\<version>\ext`, which has not been
  confirmed; see the [tray app](../tray/README.md)). A permanent installation
  needs the plugin to be registered on the server.
- For a local file repository, `ext-local/` can be used.

While JAIne runs in web mode, the plugin finds the agent by itself through
`agent.json` in the data directory (see the table above) and uses the same 2c8
connection and saved chats. For an agent started otherwise, use **Anslut agent**
(connect agent) in the plugin, or set the system property `jaine.agent.token` to
the agent's `AGENT_TOKEN`. The JAR contains no token. Replace any previous
development token by running setup or generating a private value.

## Known limitations

- The packages are not signed: no Apple Developer ID or notarisation, no Windows
  Authenticode. macOS Gatekeeper and Windows SmartScreen may warn the first time;
  see the install steps. The directory-based package is not a `.app` or an
  installer; the [tray app](../tray/README.md) is.
- The Windows CI job (`agent-windows-ci.yml`) and the manual test matrix of the
  plan (clean macOS and Windows machines: install, start, close the window,
  Copilot login, plugin, update) have not been run yet. Neither platform has been
  tried on a fresh computer.
- Real GitHub authentication and Copilot model access are not covered by the
  automated tests.
- The Linux build exists only as a CI check; releases publish macOS and Windows
  only.
