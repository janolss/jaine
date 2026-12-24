# JAIne tray app

A menu-bar (macOS, Apple silicon) and notification-area (Windows, x64) app (Tauri 2) that starts the JAIne agent for
the user, shows whether it works and holds the settings for 2c8 and GitHub
Copilot, so that no terminal is needed. The web view and the plugin are used as
before; the tray only replaces `jaine-agent web`.

## What it does

- Starts `jaine-agent web --no-browser --stop-on-stdin-close` as a child process
  (without a console window on Windows), reads the address and token from its
  start-up line, and polls `GET /v1/settings` every 3 s.
- Menu: status, *Öppna JAIne* (opens the web view signed in), *Inställningar…*,
  *Starta om*, *Avsluta* (stops the agent, which stops modelM8 and Copilot and
  removes `agent.json`, so the plugin finds the agent exactly as with `web`).
  When a new version is ready a row *Starta om och uppdatera till vX* appears
  directly under the status row (see Updates).
- Settings window: 2c8 address, API key and *tillåt ändringar* (sent with
  `PUT /v1/settings/2c8`; the agent stores the key encrypted, the tray never
  touches the files), Copilot status and sign-in, optional Codex activation and
  ChatGPT sign-in, start at login, notifications, update check and *Debugloggning*
  (sets `JAINE_DEBUG_LOG=1` and restarts the agent; *Öppna loggfil* and *Nollställ loggen*). Codex is hidden until activated;
  its own tools cannot be completely disabled, as the settings window explains.
  A saved change that needs a new start of modelM8 restarts the agent.
  Every setting is in both this window and the web view (⚙). Keeping the computer
  awake, saved chats and Codex are the agent's; start at login, notifications,
  update check and debug logging are the tray's, which reports them to the agent
  (`/v1/settings/desktop`) and takes over a change made in the web view.
- *Aktivera plugin* copies the Modeling Tool plugin (`plugin/jaine.jar` in the
  package, checked against its checksum) to the `ext` folder of the newest
  Modeling Tool version under `~/.2conciliate/local/<version>/ext` (on Windows
  `%USERPROFILE%\.2conciliate\local\<version>\ext` is assumed; the real place is
  not known yet and the item stays grey if it is wrong), and says so in
  a notification. The app looks for both at start; if either is missing the item
  is grey. Modeling Tool loads the file within a few seconds if it is open. For a
  server repository it deletes JARs that the server does not list when a
  repository is opened (see the [plugin](../plugin/README.md#install-in-modeling-tool)),
  so the item may have to be used again after switching repository.
- The agent is told to stop by closing its standard input, on both systems (it
  then stops modelM8 and Copilot and removes `agent.json`); it is killed if it has
  not ended after 10 s. The same happens if the app dies in any way, including
  being ended in Task Manager or Activity Monitor: the operating system closes
  the pipe and the agent ends itself within a few seconds. On macOS Ctrl-C, `kill`
  and a closed terminal also stop the agent through the app. Why the agent is not
  running is shown in the menu, after the status.
- Notifies when a working agent stops or loses 2c8, and when it works again.

## Where the agent runs from

**macOS.** The agent refuses to start the Copilot CLI from a folder that others can
write to, and `/Applications` is writable by the admin group. The app therefore holds
the agent distribution as `Contents/Resources/jaine` and copies it once per app
version to `~/Library/Application Support/JAIne/runtime/<version>` (mode 0700)
and runs it from there.

**Windows.** The installer puts the app in `%LOCALAPPDATA%\JAIne` (per user, no
administrator rights); that folder is owned by the user, so nothing is copied: the
agent runs from `%LOCALAPPDATA%\JAIne\jaine\bin\jaine-agent.exe`.

The agent's data (`agent.json`, stored settings and chats) is in
`~/Library/Application Support/JAIne/Data` on macOS and `%LOCALAPPDATA%\JAIne\Data`
on Windows. Uninstalling the app leaves it. The tray's own settings (`tray.json`) are
in the app's data folder (`%APPDATA%\se.jaine.tray` on Windows).

`JAINE_AGENT_ROOT=<folder with bin/jaine-agent[.exe]>` runs an unpacked distribution
directly, for development.

## Windows

- **Install:** run `JAIne_<version>_x64-setup.exe` from the release page. It installs
  for the current user only. The installer is not signed, so Windows SmartScreen says
  "Windows protected your PC" the first time: choose *More info*, then *Run anyway*.
  The installer fetches the WebView2 runtime if the computer lacks it (Windows 10).
- **Start at login:** the setting *Starta JAIne vid inloggning* writes
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`. Notifications work in the
  installed app, not in `tauri dev` (they need the app's identity).
- **Activate the plugin:** *Aktivera plugin* needs the Modeling Tool `ext` folder. Its
  location on Windows has not been confirmed (see `src-tauri/src/os/windows.rs`).
- **Uninstall:** from *Settings, Apps*. The data folder above is kept.

## Updates

The app updates itself on macOS and Windows. 30 s after start, and then every 6 hours,
it fetches `https://github.com/janolss/jaine/releases/latest/download/latest.json`.
If a newer version is listed, the installer (`.app.tar.gz` on macOS, the NSIS installer
on Windows) is downloaded and its signature is checked against the public key in
`tauri.conf.json`; a notification and the menu row *Starta om och uppdatera till vX*
tell the user. Choosing it stops the agent (and checks that it has ended), installs the
update and starts the app again. The agent, modelM8 and Copilot CLI are in the same package, so they
are always updated together. Older versions are never offered.

If the download or installation fails (for example a standard macOS account cannot write
to `/Applications`), the row becomes *Ny version vX – öppna release-sidan* and opens
`https://github.com/janolss/jaine/releases/latest`. Only addresses under
`https://github.com/janolss/jaine/releases/` are ever opened.

**Traffic.** The update check is the only traffic of the tray app itself that leaves the
computer (it talks to the agent on `127.0.0.1`): one request for `latest.json` to
github.com every 6 hours, plus the download when a new version exists. The agent's own
traffic (2c8, Copilot) is separate. *Sök efter uppdateringar* in the settings window
turns it off; nothing is then sent.

### The signing key (a human must do this once)

`tauri.conf.json` holds the placeholder `REPLACE_WITH_JAINE_UPDATER_PUBLIC_KEY` as
`plugins.updater.pubkey`. With the placeholder the app does not check for updates at
all. Generate JAIne's own key, once:

```bash
cd tray && npm run tauri signer generate -- -w ~/jaine-updater.key
```

Put the **public** key (the printed string or the `.pub` file's content) in
`plugins.updater.pubkey`. Put the private key and its password in the GitHub environment
`release` as `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, and
keep an offline backup: if the key is lost, installed apps cannot update themselves and
users must install the next version by hand. Release builds are made with
`--config src-tauri/tauri.updater.conf.json` (adds the updater artifacts and signatures)
and must refuse the placeholder: `python3 tray/scripts/check_updater_key.py` fails on it,
and `JAINE_RELEASE_BUILD=1 cargo test` fails on it too. Ordinary builds and CI make no
updater artifacts.

## Build

Requires Rust, Node.js and Python 3 (as for the agent distribution). The Windows
build also needs the MSVC toolchain, as for the
[agent](../agent-rs/docs/development.md#building-and-testing-on-each-system):

```bash
./tray/scripts/build.sh   # agent distribution -> JAIne.app and .dmg in tray/src-tauri/target/release/bundle/
                          # also builds the plugin (needs Java 21 and Maven) against the pinned Extension
                          # Framework JAR; PLUGIN_JAR=<jar> uses a built one, SKIP_PLUGIN=1 leaves it out
```

On Windows: `tray\scripts\build.ps1` (same variables) builds the NSIS installer in
`tray\src-tauri\target\release\bundle\nsis\`.

Tests and checks: `cd tray && npm run lint && npm test` (the supervisor tests start
`src-tauri/examples/fake-agent.rs`, a stand-in agent that cargo builds for the tests).
`tray-ci.yml` runs them on macOS and Windows, with a trial bundle on each.

Releases are built by `.github/workflows/agent-release.yml` from the tested agent
distributions, signed with the updater key from the GitHub environment `release`
(`TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`) and published with
`latest.json`; see [releases and automatic updates](../agent-rs/docs/development.md#releases-and-automatic-updates).
The release asset names are `JAIne_<version>_aarch64.dmg`,
`JAIne_<version>_aarch64.app.tar.gz` and `JAIne_<version>_x64-setup.exe`.

## Icons

`icon-src/make_icons.py` draws the app icon (a J with a spark) and the monochrome
tray template; after changing it run `npm run tauri -- icon icon-src/app.png --output <folder>`
and copy the app icon files (not the Android/iOS ones) to `src-tauri/icons/`.

## Limitations

- macOS Apple silicon and Windows x64 only, like the agent's web mode and the bundled Copilot CLI.
- Not signed or notarized (the macOS bundle is only ad-hoc signed). After downloading the
  `.dmg`, run `xattr -dr com.apple.quarantine JAIne.app` or allow it in System Settings;
  on Windows see SmartScreen above. Updates the app fetches itself carry no such mark.
- Not tried on a clean Mac or a clean Windows machine; the Windows CI job and the
  manual test matrix have not been run yet.

## Recovering settings

The tray syncs a temporary file before replacing `tray.json`. If the file is
unreadable or invalid, a warning appears in settings and automatic update
checks stay off. Review the options and change a setting to save a fresh file.
A missing file uses first-run defaults. The tray starts the agent with metadata
logging only when selected. See [diagnostics](../agent-rs/docs/diagnostics.md)
for temporary content logging and log retention.
