//! Looks for a new version of the tray app (which carries the agent) and installs it.
//!
//! `updater().check()` reads `latest.json` of the newest GitHub release; it names both
//! platforms, so one check is enough on macOS and Windows. A newer version is downloaded
//! right away (the signature is verified against `plugins.updater.pubkey`), the user is
//! told, and the menu gets a row under the status row. The user chooses when to restart:
//! the agent is stopped first (otherwise the installer cannot replace the files that its
//! processes have open, and a new agent would be refused by an old one that still runs),
//! then the update is installed and the app starts again.
//!
//! If the version cannot be downloaded or installed, the row opens the release page, where
//! the installer can be downloaded by hand.

use crate::update_logic::{
    CHECK_INTERVAL, INITIAL_DELAY, RELEASES_LATEST_PAGE, check_is_due, fallback_label,
    is_allowed_release_url, is_newer, notification_text, pubkey_is_placeholder, ready_label,
};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::menu::{Menu, MenuItem};
use tauri::{AppHandle, Manager, Wry};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;
use tauri_plugin_updater::{Update, UpdaterExt};

pub const ITEM_ID: &str = "update";

struct Ready {
    update: Update,
    /// The installer, in memory until the user restarts (its signature has been verified).
    bytes: Vec<u8>,
}

pub struct UpdateState {
    menu: Menu<Wry>,
    item: Mutex<Option<MenuItem<Wry>>>,
    ready: Mutex<Option<Ready>>,
    /// The newest version that has been announced, so that it is announced once.
    offered: Mutex<Option<String>>,
}

impl UpdateState {
    pub fn new(menu: Menu<Wry>) -> Self {
        Self {
            menu,
            item: Mutex::new(None),
            ready: Mutex::new(None),
            offered: Mutex::new(None),
        }
    }

    /// Shows `label` in the row directly under the status row, adding the row if needed.
    fn show_row(&self, app: &AppHandle, label: &str) -> tauri::Result<()> {
        let mut item = self.item.lock().unwrap();
        match item.as_ref() {
            Some(existing) => existing.set_text(label),
            None => {
                let created = MenuItem::with_id(app, ITEM_ID, label, true, None::<&str>)?;
                self.menu.insert(&created, 1)?;
                *item = Some(created);
                Ok(())
            }
        }
    }
}

fn say(app: &AppHandle, text: String) {
    let _ = app
        .notification()
        .builder()
        .title("JAIne")
        .body(text)
        .show();
}

fn updater_is_configured(app: &AppHandle) -> bool {
    app.config()
        .plugins
        .0
        .get("updater")
        .and_then(|updater| updater.get("pubkey"))
        .and_then(|key| key.as_str())
        .is_some_and(|key| !pubkey_is_placeholder(key))
}

/// Checks after `INITIAL_DELAY` and then every `CHECK_INTERVAL`, as long as `enabled`
/// says so; while it says no, nothing is sent.
pub fn spawn_checks(app: AppHandle, enabled: impl Fn() -> bool + Send + 'static) {
    std::thread::spawn(move || {
        if !updater_is_configured(&app) {
            eprintln!("jaine-tray: no updater key in tauri.conf.json, updates are not checked");
            return;
        }
        let mut due = Instant::now() + INITIAL_DELAY;
        loop {
            std::thread::sleep(Duration::from_secs(10));
            let now = Instant::now();
            if check_is_due(enabled(), now, due) {
                due = now + CHECK_INTERVAL;
                if let Err(error) = check_once(&app) {
                    eprintln!("jaine-tray: update check failed: {error}");
                }
            }
        }
    });
}

fn check_once(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<UpdateState>();
    let updater = app.updater().map_err(|error| error.to_string())?;
    let found =
        tauri::async_runtime::block_on(updater.check()).map_err(|error| error.to_string())?;
    let Some(update) = found else {
        return Ok(());
    };
    let current = app.package_info().version.to_string();
    if !is_newer(&update.version, &current) {
        return Ok(());
    }
    let version = update.version.clone();
    if state.offered.lock().unwrap().as_deref() == Some(version.as_str()) {
        return Ok(());
    }
    let downloaded = tauri::async_runtime::block_on(update.download(|_, _| {}, || {}));
    *state.offered.lock().unwrap() = Some(version.clone());
    match downloaded {
        Ok(bytes) => {
            *state.ready.lock().unwrap() = Some(Ready { update, bytes });
            let _ = state.show_row(app, &ready_label(&version));
            say(app, notification_text(&version, true));
        }
        Err(error) => {
            eprintln!("jaine-tray: could not download {version}: {error}");
            let _ = state.show_row(app, &fallback_label(&version));
            say(app, notification_text(&version, false));
        }
    }
    Ok(())
}

/// The menu row was chosen. Blocks; call it from a thread of its own.
///
/// With a downloaded update: `stop` ends the agent (and must make sure the process is
/// gone), the update is installed and the app restarts. If the agent cannot be stopped
/// nothing is installed. If the installation fails, `resume` starts the agent again and the
/// row opens the release page. Without a downloaded update the release page is opened.
pub fn activate(app: &AppHandle, stop: impl FnOnce() -> Result<(), String>, resume: impl FnOnce()) {
    let state = app.state::<UpdateState>();
    let Some(ready) = state.ready.lock().unwrap().take() else {
        open_release_page(app);
        return;
    };
    if let Err(error) = stop() {
        *state.ready.lock().unwrap() = Some(ready);
        say(
            app,
            format!("Uppdateringen startades inte: {error} Försök igen om en stund."),
        );
        return;
    }
    let version = ready.update.version.clone();
    match ready.update.install(&ready.bytes) {
        // On Windows the installer usually ends this process before it gets here.
        Ok(()) => app.restart(),
        Err(error) => {
            eprintln!("jaine-tray: could not install {version}: {error}");
            resume();
            let _ = state.show_row(app, &fallback_label(&version));
            say(
                app,
                format!(
                    "Uppdateringen till v{version} kunde inte installeras ({error}). \
                     Öppna release-sidan i menyn och installera den för hand."
                ),
            );
        }
    }
}

pub fn open_release_page(app: &AppHandle) {
    if is_allowed_release_url(RELEASES_LATEST_PAGE) {
        let _ = app.opener().open_url(RELEASES_LATEST_PAGE, None::<&str>);
    }
}
