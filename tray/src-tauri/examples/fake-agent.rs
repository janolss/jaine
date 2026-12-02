//! A stand-in for `jaine-agent` that the supervisor tests start.
//!
//! It accepts exactly `web --no-browser --stop-on-stdin-close` (anything else exits with
//! 3), prints the start line, and then behaves as the file `mode` next to this program
//! says (default `run`):
//!
//! - `run`: ends with status 0 when its stdin is closed, like the real agent;
//! - `crash`: prints an error line on stderr and exits with status 1;
//! - `ignore-stdin`: keeps running when its stdin is closed (it has to be killed).

use std::io::Read;
use std::time::Duration;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args != ["web", "--no-browser", "--stop-on-stdin-close"] {
        eprintln!("fake-agent: unexpected arguments {args:?}");
        std::process::exit(3);
    }
    let mode = std::env::current_exe()
        .ok()
        .and_then(|exe| std::fs::read_to_string(exe.with_file_name("mode")).ok())
        .map(|text| text.trim().to_string())
        .unwrap_or_default();
    if mode == "crash" {
        eprintln!("boom: no modelM8");
        std::process::exit(1);
    }
    println!("Öppna JAIne: http://127.0.0.1:4321/simple/#tok");
    let mut sink = Vec::new();
    // Returns at end of file, that is when the supervisor closes the pipe (or is gone).
    let _ = std::io::stdin().read_to_end(&mut sink);
    if mode == "ignore-stdin" {
        loop {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
