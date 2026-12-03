//! Unix (macOS, and Linux for CI).

use tokio::signal::unix::{SignalKind, signal};

/// Opens the address in the user's browser. Does not wait for it.
pub(crate) fn open_browser(url: &str) -> Result<(), String> {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    use std::process::Stdio;
    let mut child = std::process::Command::new(program)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| error.to_string())?;
    // Reaped on a thread of its own so that it does not linger as a zombie.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Web mode runs in a terminal window, so closing it must also stop cleanly. Other modes
/// keep the default hangup handling, for example under `nohup`.
pub(super) async fn os_signal(stop_on_hangup: bool) {
    let mut terminate = signal(SignalKind::terminate()).expect("install SIGTERM handler");
    let mut hangup =
        stop_on_hangup.then(|| signal(SignalKind::hangup()).expect("install SIGHUP handler"));
    tokio::select! {
        result = tokio::signal::ctrl_c() => result.expect("install Ctrl-C handler"),
        _ = terminate.recv() => {}
        _ = async {
            match &mut hangup {
                Some(hangup) => { hangup.recv().await; }
                None => std::future::pending().await,
            }
        } => {}
    }
}
