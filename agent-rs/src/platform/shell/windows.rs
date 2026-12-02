//! Windows.

use tokio::signal::windows::{ctrl_break, ctrl_c, ctrl_close, ctrl_logoff, ctrl_shutdown};

/// Opens the address in the user's default browser. Does not wait for it.
pub(crate) fn open_browser(url: &str) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide = |text: &str| text.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (verb, target) = (wide("open"), wide(url));
    // SAFETY: both strings are NUL-terminated and outlive the call.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // Values above 32 mean success.
    if result as isize > 32 {
        Ok(())
    } else {
        Err(format!("ShellExecute failed ({})", result as isize))
    }
}

/// Ctrl+C and Ctrl+Break, closing the console window, logging off and shutting down all stop
/// the agent. `stop_on_hangup` has no meaning here; closing the console is always a stop.
pub(super) async fn os_signal(_: bool) {
    let mut c = ctrl_c().expect("install Ctrl-C handler");
    let mut break_ = ctrl_break().expect("install Ctrl-Break handler");
    let mut close = ctrl_close().expect("install console close handler");
    let mut logoff = ctrl_logoff().expect("install logoff handler");
    let mut shutdown = ctrl_shutdown().expect("install shutdown handler");
    tokio::select! {
        _ = c.recv() => {}
        _ = break_.recv() => {}
        _ = close.recv() => {}
        _ = logoff.recv() => {}
        _ = shutdown.recv() => {}
    }
}
