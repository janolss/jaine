# JAIne tray app

A macOS menu-bar app (Tauri 2, Apple silicon) that starts the JAIne agent for
the user, shows whether it works and holds the settings for 2c8 and GitHub
Copilot, so that no terminal is needed. The web view and the plugin are used as
before; the tray only replaces `jaine-agent web`.

## What it does

- Starts `jaine-agent web --no-browser` as a child process, reads the address
  and token from its start-up line, and polls `GET /v1/settings` every 3 s.
- Menu: status, *Öppna JAIne* (opens the web view signed in), *Inställningar…*,
  *Starta om*, *Avsluta* (stops the agent, which stops modelM8 and Copilot and
  removes `agent.json`, so the plugin finds the agent exactly as with `web`).
- Settings window: 2c8 address, API key and *tillåt ändringar* (sent with
  `PUT /v1/settings/2c8`; the agent stores the key encrypted, the tray never
  touches the files), Copilot status and sign-in, start at login, notifications.
  A saved change that needs a new start of modelM8 restarts the agent.
- *Aktivera plugin* copies the Modeling Tool plugin (`plugin/jaine.jar` in the
  package, checked against its checksum) to the `ext` folder of the newest
  Modeling Tool version under `~/.2conciliate/local/<version>/ext`, and says so in
  a notification. The app looks for both at start; if either is missing the item
  is grey. Modeling Tool loads the file within a few seconds if it is open. For a
  server repository it deletes JARs that the server does not list when a
  repository is opened (see the [plugin](../plugin/README.md#install-in-modeling-tool)),
  so the item may have to be used again after switching repository.
- Ctrl-C, `kill` or a closed terminal stops the agent too. If the app was killed
  without that and left its agent running (a second web agent is refused), the
  next start ends that agent, but only if it was started from the same program
  file; another JAIne is left alone. Why the agent is not running is shown in the
  menu, after the status.
- Notifies when a working agent stops or loses 2c8, and when it works again.

## Where the agent runs from

The agent refuses to start the Copilot CLI from a folder that others can write
to, and `/Applications` is writable by the admin group. The app therefore holds
the agent distribution as `Contents/Resources/jaine` and copies it once per app
version to `~/Library/Application Support/JAIne/runtime/<version>` (mode 0700)
and runs it from there. `JAINE_AGENT_ROOT=<folder with bin/jaine-agent>` runs an
unpacked distribution directly, for development.

## Build

Requires Rust, Node.js and Python 3 (as for the agent distribution):

```bash
./tray/scripts/build.sh   # agent distribution -> JAIne.app and .dmg in tray/src-tauri/target/release/bundle/
                          # also builds the plugin (needs Java 21 and Maven) against the pinned Extension
                          # Framework JAR; PLUGIN_JAR=<jar> uses a built one, SKIP_PLUGIN=1 leaves it out
```

Tests and checks: `cd tray && npm run lint && npm test`.

## Icons

`icon-src/make_icons.py` draws the app icon (a J with a spark) and the monochrome
tray template; after changing it run `npm run tauri -- icon icon-src/app.png --output <folder>`
and copy the app icon files (not the Android/iOS ones) to `src-tauri/icons/`.

## Limitations

- macOS Apple silicon only, like the agent's web mode and the bundled Copilot CLI.
- Not signed or notarized: after downloading, run
  `xattr -dr com.apple.quarantine JAIne.app` or allow it in System Settings.
- No update check yet.
- Not tried on a clean Mac.
