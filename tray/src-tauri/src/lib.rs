mod agent_api;
mod os;
mod plugin;
mod runtime;
mod status;
mod supervisor;
mod tray_settings;
mod update_check;
mod update_logic;

use agent_api::{DesktopValues, Endpoint, Saved, Settings};
use serde::Serialize;
use status::Phase;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use supervisor::Supervisor;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager, RunEvent, WindowEvent};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;
use tray_settings::TraySettings;

const POLL: Duration = Duration::from_secs(3);
const COPILOT: &str = "copilot-2c8-grounded";

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct View {
    phase: Phase,
    label: String,
    /// Why the agent is not working, when it is not.
    problem: Option<String>,
    settings_warning: bool,
    settings: Option<Settings>,
    notify: bool,
    check_updates: bool,
    debug_log: bool,
    autostart: bool,
}

struct App {
    agent: Supervisor,
    view: Mutex<View>,
    /// A restart is under way; the agent being gone is then not a failure.
    restarting: Mutex<()>,
    root: Mutex<Option<PathBuf>>,
    settings: Mutex<TraySettings>,
    settings_warning: Mutex<bool>,
    /// Why the agent could not be started, until it has been.
    start_error: Mutex<Option<String>>,
}

fn data_dir(app: &AppHandle) -> PathBuf {
    app.path()
        .app_data_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
}

/// The agent's folder: the distribution inside the app, and on macOS a private copy of
/// it (see `runtime`).
fn resolve_agent_root(app: &AppHandle) -> Result<PathBuf, String> {
    let override_root = std::env::var_os("JAINE_AGENT_ROOT").map(PathBuf::from);
    let bundled = app
        .path()
        .resource_dir()
        .map_err(|error| error.to_string())?
        .join("jaine");
    #[cfg(target_os = "macos")]
    {
        let home = app.path().home_dir().map_err(|error| error.to_string())?;
        runtime::agent_root(
            override_root,
            &bundled,
            &os::runtime_parent(&home),
            &app.package_info().version.to_string(),
            runtime::ditto,
        )
    }
    #[cfg(not(target_os = "macos"))]
    {
        runtime::direct_root(override_root, &bundled)
    }
}

/// Finds (and on macOS, first use, copies) the agent, then starts it.
fn start_agent(app: &AppHandle, state: &App) -> Result<(), String> {
    let root = {
        let mut cached = state.root.lock().unwrap();
        if cached.is_none() {
            *cached = Some(resolve_agent_root(app)?);
        }
        cached.clone().unwrap()
    };
    let debug_log = state.settings.lock().unwrap().debug_log;
    state.agent.start(&root, debug_log)
}

/// Starts the agent and remembers why it could not be started.
fn start_and_note(app: &AppHandle, state: &App) {
    let result = start_agent(app, state);
    if let Err(error) = &result {
        eprintln!("jaine-tray: {error}");
    }
    *state.start_error.lock().unwrap() = result.err();
}

fn restart_agent(app: &AppHandle, state: &App) -> Result<(), String> {
    let _restarting = state.restarting.lock().unwrap();
    state.agent.stop(Duration::from_secs(10))?;
    let result = start_agent(app, state);
    *state.start_error.lock().unwrap() = result.clone().err();
    result
}

/// One look at the agent. Never blocks for long.
fn observe(state: &App) -> (Phase, Option<String>, Option<Settings>) {
    if let Some(reason) = state.agent.exit_reason() {
        let reason = state.start_error.lock().unwrap().clone().unwrap_or(reason);
        return (Phase::Failed, Some(reason), None);
    }
    let Some(endpoint) = state.agent.endpoint() else {
        return (Phase::Starting, None, None);
    };
    match endpoint.settings() {
        Ok(settings) => {
            let phase = status::phase_from_state(
                settings.two_c8.state.as_deref(),
                settings.two_c8.connected,
            );
            (phase, None, Some(settings))
        }
        Err(_) => (Phase::Starting, None, None),
    }
}

fn refresh(app: &AppHandle, state: &App, status_item: &MenuItem<tauri::Wry>) {
    let _guard = state.restarting.lock().unwrap();
    let (phase, problem, settings) = observe(state);
    let TraySettings {
        notify,
        check_updates,
        debug_log,
    } = *state.settings.lock().unwrap();
    let view_problem = problem.clone();
    let previous = {
        let mut view = state.view.lock().unwrap();
        let previous = view.phase;
        *view = View {
            phase,
            label: phase.label().to_string(),
            problem,
            settings_warning: *state.settings_warning.lock().unwrap(),
            settings,
            notify,
            check_updates,
            debug_log,
            autostart: app.autolaunch().is_enabled().unwrap_or(false),
        };
        previous
    };
    // The reason is in the menu too, not only in the settings window.
    let text = match &view_problem {
        Some(reason) => format!("{}: {}", phase.label(), shorten(reason, 70)),
        None => phase.label().to_string(),
    };
    let _ = status_item.set_text(text);
    if notify && let Some((title, body)) = status::notification(previous, phase) {
        let _ = app.notification().builder().title(title).body(body).show();
    }
}

/// The plugin of the package and the folder Modeling Tool loads extensions from.
fn find_plugin_files(app: &AppHandle) -> Option<(PathBuf, PathBuf)> {
    let root = std::env::var_os("JAINE_AGENT_ROOT")
        .map(PathBuf::from)
        .or_else(|| app.path().resource_dir().ok().map(|dir| dir.join("jaine")))?;
    let ext = plugin::find_ext_dir(&os::conciliate_dir(&app.path().home_dir().ok()?))?;
    Some((plugin::find_jar(&root)?, ext))
}

fn shorten(text: &str, max: usize) -> String {
    let text = text.lines().next().unwrap_or("");
    if text.chars().count() <= max {
        text.to_string()
    } else {
        format!("{}…", text.chars().take(max).collect::<String>())
    }
}

fn endpoint(state: &App) -> Result<Endpoint, String> {
    state
        .agent
        .endpoint()
        .ok_or_else(|| "JAIne startar.".to_string())
}

/// JAIne has an icon in the Dock or taskbar only while the settings window is open; otherwise it
/// lives in the tray alone. On macOS that is the app's activation policy.
fn show_settings(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("settings") {
        #[cfg(target_os = "macos")]
        let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
        #[cfg(not(target_os = "macos"))]
        let _ = window.set_skip_taskbar(false);
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// Closing or minimizing the settings window sends it back to the tray: no Dock or taskbar icon.
fn hide_settings(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("settings") {
        #[cfg(not(target_os = "macos"))]
        let _ = window.set_skip_taskbar(true);
        let _ = window.hide();
    }
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
}

fn open_jaine(app: &AppHandle, state: &App) {
    match endpoint(state) {
        Ok(endpoint) => {
            let _ = app.opener().open_url(endpoint.open_url(), None::<&str>);
        }
        Err(_) => show_settings(app),
    }
}

#[tauri::command]
fn get_view(state: tauri::State<'_, Arc<App>>) -> View {
    state.view.lock().unwrap().clone()
}

/// Saves the 2c8 settings in the agent; if the agent has to be restarted for
/// them to apply, that is done here.
#[tauri::command]
async fn save_2c8(
    app: AppHandle,
    state: tauri::State<'_, Arc<App>>,
    base_url: String,
    api_key: Option<String>,
    allow_writes: bool,
) -> Result<String, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let saved =
            endpoint(&state)?.save_2c8(base_url.trim(), api_key.as_deref(), allow_writes)?;
        if saved == Saved::AppliesAfterRestart {
            restart_agent(&app, &state)?;
        }
        Ok("Sparat".to_string())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn save_codex(state: tauri::State<'_, Arc<App>>, enabled: bool) -> Result<(), String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || endpoint(&state)?.save_codex(enabled))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn save_keep_awake(state: tauri::State<'_, Arc<App>>, enabled: bool) -> Result<(), String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || endpoint(&state)?.save_keep_awake(enabled))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn save_chat_saving(state: tauri::State<'_, Arc<App>>, saving: bool) -> Result<(), String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || endpoint(&state)?.save_chat_saving(saving))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn copilot_login(state: tauri::State<'_, Arc<App>>) -> Result<(), String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || endpoint(&state)?.start_login(COPILOT))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn setup_codex_sandbox(state: tauri::State<'_, Arc<App>>) -> Result<(), String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || endpoint(&state)?.setup_codex_sandbox())
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn codex_login(state: tauri::State<'_, Arc<App>>) -> Result<(), String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || endpoint(&state)?.start_login("codex"))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
fn set_options(
    app: AppHandle,
    state: tauri::State<'_, Arc<App>>,
    notify: bool,
    autostart: bool,
    check_updates: bool,
    debug_log: bool,
) -> Result<(), String> {
    let changed = apply_options(
        &app,
        &state,
        DesktopValues {
            autostart,
            notify,
            check_updates,
            debug_log,
        },
    )?;
    if changed {
        // The agent reads the option when it starts.
        restart_agent(&app, &state)?;
    }
    Ok(())
}

/// Takes over the tray's own settings. True when the agent has to be started again.
fn apply_options(app: &AppHandle, state: &App, values: DesktopValues) -> Result<bool, String> {
    // A debug build must not register itself as a login item.
    if values.autostart && !cfg!(debug_assertions) {
        app.autolaunch()
            .enable()
            .map_err(|error| error.to_string())?;
    } else if !values.autostart && app.autolaunch().is_enabled().unwrap_or(false) {
        app.autolaunch()
            .disable()
            .map_err(|error| error.to_string())?;
    }
    let settings = TraySettings {
        notify: values.notify,
        check_updates: values.check_updates,
        debug_log: values.debug_log,
    };
    tray_settings::save(&data_dir(app), &settings)?;
    *state.settings_warning.lock().unwrap() = false;
    let changed = state.settings.lock().unwrap().debug_log != values.debug_log;
    *state.settings.lock().unwrap() = settings;
    Ok(changed)
}

/// Keeps the web view's copy of the tray's settings equal to them: a change made there is
/// taken over here, and otherwise the agent is told what is set here.
fn sync_desktop(app: &AppHandle, state: &App) {
    let Some(settings) = state.view.lock().unwrap().settings.clone() else {
        return;
    };
    let Ok(agent) = endpoint(state) else {
        return;
    };
    let mine = {
        let held = *state.settings.lock().unwrap();
        DesktopValues {
            autostart: app.autolaunch().is_enabled().unwrap_or(false),
            notify: held.notify,
            check_updates: held.check_updates,
            debug_log: held.debug_log,
        }
    };
    match settings.desktop {
        Some(desktop) if desktop.pending => {
            let Ok(restart) = apply_options(app, state, desktop.values) else {
                return;
            };
            // Told what was asked for, so that the change is not waiting any more.
            let _ = agent.report_desktop(desktop.values);
            if restart {
                let _ = restart_agent(app, state);
            }
        }
        Some(desktop) if desktop.values == mine => {}
        _ => {
            let _ = agent.report_desktop(mine);
        }
    }
}

/// Opens the debug log in the program the system uses for text files.
#[tauri::command]
async fn open_log(app: AppHandle, state: tauri::State<'_, Arc<App>>) -> Result<(), String> {
    let state = state.inner().clone();
    let path = tauri::async_runtime::spawn_blocking(move || endpoint(&state)?.debug_log_path())
        .await
        .map_err(|error| error.to_string())??
        .ok_or("Ingen logg än. Slå på debugloggning.")?;
    if !std::path::Path::new(&path).is_file() {
        return Err("Loggen är tom.".into());
    }
    app.opener()
        .open_path(path, None::<&str>)
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn clear_log(state: tauri::State<'_, Arc<App>>) -> Result<(), String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || endpoint(&state)?.clear_debug_log())
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn restart(app: AppHandle, state: tauri::State<'_, Arc<App>>) -> Result<(), String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || restart_agent(&app, &state))
        .await
        .map_err(|error| error.to_string())?
}

pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            show_settings(app)
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            None,
        ))
        .invoke_handler(tauri::generate_handler![
            get_view,
            save_2c8,
            save_codex,
            save_keep_awake,
            save_chat_saving,
            copilot_login,
            codex_login,
            setup_codex_sandbox,
            set_options,
            open_log,
            clear_log,
            restart
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            let (options, warning) = tray_settings::load(&data_dir(&handle));
            let state = Arc::new(App {
                agent: Supervisor::default(),
                view: Mutex::new(View {
                    phase: Phase::Starting,
                    label: Phase::Starting.label().into(),
                    problem: None,
                    settings_warning: warning,
                    settings: None,
                    notify: true,
                    check_updates: true,
                    debug_log: false,
                    autostart: false,
                }),
                restarting: Mutex::new(()),
                root: Mutex::new(None),
                settings: Mutex::new(options),
                settings_warning: Mutex::new(warning),
                start_error: Mutex::new(None),
            });
            app.manage(state.clone());

            let status_item =
                MenuItem::with_id(app, "status", Phase::Starting.label(), false, None::<&str>)?;
            // Looked for once, at start: the menu item is grey if either is missing.
            let plugin_files = find_plugin_files(&handle);
            let plugin_item = MenuItem::with_id(
                app,
                "plugin",
                "Aktivera plugin",
                plugin_files.is_some(),
                None::<&str>,
            )?;
            let menu = Menu::with_items(
                app,
                &[
                    &status_item,
                    &PredefinedMenuItem::separator(app)?,
                    &MenuItem::with_id(app, "open", "Öppna JAIne", true, None::<&str>)?,
                    &MenuItem::with_id(app, "settings", "Inställningar…", true, None::<&str>)?,
                    &MenuItem::with_id(app, "restart", "Starta om", true, None::<&str>)?,
                    &plugin_item,
                    &PredefinedMenuItem::separator(app)?,
                    &MenuItem::with_id(app, "quit", "Avsluta", true, None::<&str>)?,
                ],
            )?;
            let menu_state = state.clone();
            app.manage(update_check::UpdateState::new(menu.clone()));
            let builder = TrayIconBuilder::with_id("jaine");
            // macOS: a black template image that the menu bar tints. Windows has no such
            // thing, and a black icon would vanish on a dark taskbar, so the colour icon
            // of the app is used.
            #[cfg(target_os = "macos")]
            let builder = builder.icon_templated(tauri::image::Image::from_bytes(include_bytes!(
                "../icons/tray.png"
            ))?);
            #[cfg(not(target_os = "macos"))]
            let builder = builder.icon(tauri::image::Image::from_bytes(include_bytes!(
                "../icons/32x32.png"
            ))?);
            builder
                .tooltip("JAIne")
                .menu(&menu)
                .on_menu_event(move |app, event| match event.id().as_ref() {
                    "open" => open_jaine(app, &menu_state),
                    "settings" => show_settings(app),
                    "restart" => {
                        let (app, state) = (app.clone(), menu_state.clone());
                        std::thread::spawn(move || {
                            let _ = restart_agent(&app, &state);
                        });
                    }
                    "plugin" => {
                        if let Some((jar, ext)) = plugin_files.clone() {
                            let app = app.clone();
                            std::thread::spawn(move || {
                                let text = match plugin::install(&jar, &ext) {
                                    Ok(target) => {
                                        format!("Pluginet kopierades till {}.", target.display())
                                    }
                                    Err(error) => error,
                                };
                                let _ = app
                                    .notification()
                                    .builder()
                                    .title("JAIne")
                                    .body(text)
                                    .show();
                            });
                        }
                    }
                    update_check::ITEM_ID => {
                        let (app, state) = (app.clone(), menu_state.clone());
                        std::thread::spawn(move || {
                            // Held while the agent is stopped and the update installed, so
                            // that the status poll does not report the stop as a failure.
                            let _restarting = state.restarting.lock().unwrap();
                            update_check::activate(
                                &app,
                                || state.agent.stop(Duration::from_secs(10)),
                                || {
                                    let _ = start_agent(&app, &state);
                                },
                            );
                        });
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .build(app)?;

            if let Some(window) = app.get_webview_window("settings") {
                let watched = window.clone();
                let handle = app.handle().clone();
                window.on_window_event(move |event| match event {
                    WindowEvent::CloseRequested { api, .. } => {
                        api.prevent_close();
                        hide_settings(&handle);
                    }
                    // Minimizing would leave an icon behind; it goes to the tray like closing does.
                    WindowEvent::Resized(_) if watched.is_minimized().unwrap_or(false) => {
                        hide_settings(&handle)
                    }
                    _ => {}
                });
                // Until the settings are opened, JAIne is in the tray only.
                #[cfg(target_os = "macos")]
                let _ = app
                    .handle()
                    .set_activation_policy(tauri::ActivationPolicy::Accessory);
            }

            // Ctrl-C, `kill` and a closed terminal end the agent too. Windows has no
            // signals to catch; there the agent ends itself when the tray is gone.
            #[cfg(unix)]
            {
                let mut signals = signal_hook::iterator::Signals::new([
                    signal_hook::consts::SIGINT,
                    signal_hook::consts::SIGTERM,
                    signal_hook::consts::SIGHUP,
                ])?;
                let (signal_state, signal_handle) = (state.clone(), handle.clone());
                std::thread::spawn(move || {
                    if signals.forever().next().is_some() {
                        let _ = signal_state.agent.stop(Duration::from_secs(10));
                        signal_handle.exit(0);
                    }
                });
            }

            let update_state = state.clone();
            update_check::spawn_checks(handle.clone(), move || {
                update_state.settings.lock().unwrap().check_updates
            });

            std::thread::spawn(move || {
                start_and_note(&handle, &state);
                loop {
                    refresh(&handle, &state, &status_item);
                    sync_desktop(&handle, &state);
                    std::thread::sleep(POLL);
                }
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building JAIne");
    app.run(|app, event| {
        if let RunEvent::Exit = event
            && let Some(state) = app.try_state::<Arc<App>>()
        {
            let _ = state.agent.stop(Duration::from_secs(10));
        }
    });
}
