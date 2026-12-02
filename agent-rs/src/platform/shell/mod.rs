//! Starting the browser and shutting down.
//!
//! The agent stops on Ctrl+C and on the signals of each OS (macOS: SIGTERM, and SIGHUP in web
//! mode, so that closing the terminal window stops it; Windows: Ctrl+Break, closing the console,
//! logging off and shutting down). With `--stop-on-stdin-close` it also stops when its standard
//! input is closed, which is how a supervising app that has no console ends it, and how the
//! agent ends if that app is killed.

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub(crate) use unix::*;

#[cfg(not(unix))]
mod windows;
#[cfg(not(unix))]
pub(crate) use windows::*;

/// Completes when this process's standard input reaches end of file or fails.
pub(crate) async fn stdin_closed() {
    use std::io::Read;
    let (closed, wait) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        let mut buffer = [0u8; 256];
        while matches!(stdin.read(&mut buffer), Ok(n) if n > 0) {}
        let _ = closed.send(());
    });
    let _ = wait.await;
}

/// Completes when the agent should shut down.
pub(crate) async fn shutdown_signal(stop_on_hangup: bool, stop_on_stdin_close: bool) {
    let stdin = async {
        if stop_on_stdin_close {
            stdin_closed().await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    tokio::select! {
        _ = os_signal(stop_on_hangup) => {}
        _ = stdin => {}
    }
}
